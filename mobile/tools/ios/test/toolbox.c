/*
 * PrismTools as a program for this computer (run.sh) or as a small app for the simulator (app.sh),
 * to try what Prism does with it.
 *
 *   toolbox [options] ffmpeg|ffprobe|yt-dlp arguments...    like the real program
 *   toolbox suite ffmpeg|yt-dlp FOLDER                      the tests
 *
 * Options: --times N (one after another), --parallel N, --cancel MS, --stats, --quiet
 */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#ifdef __APPLE__
#include <mach-o/dyld.h>
#ifndef ISIM
#include <mach/mach.h>
#include <malloc/malloc.h>
#endif
#else
#include <malloc.h>
#endif

#include "prism_tools.h"

typedef struct Text {
    char *bytes;
    size_t len;
} Text;

typedef struct Result {
    Text out, err;
    int code, echo;
    double seconds;
    atomic_int open;        /* the callback may run */
    atomic_int inside, bad; /* two calls at once, or one after the end */
} Result;

static double now(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static void on_write(void *ctx, int stream, const char *bytes, size_t len)
{
    Result *r = ctx;
    if (!atomic_load(&r->open) || atomic_fetch_add(&r->inside, 1) || stream < 1 || stream > 2)
        atomic_store(&r->bad, 1);
    Text *t = stream == 1 ? &r->out : &r->err;
    t->bytes = realloc(t->bytes, t->len + len + 1);
    memcpy(t->bytes + t->len, bytes, len);
    t->len += len;
    t->bytes[t->len] = 0;
    if (r->echo)
        fwrite(bytes, 1, len, stream == 1 ? stdout : stderr);
    atomic_fetch_sub(&r->inside, 1);
}

static void clear(Result *r)
{
    free(r->out.bytes);
    free(r->err.bytes);
    memset(r, 0, sizeof(*r));
}

static void run(Result *r, const char *tool, int argc, const char *const *argv,
                const volatile int *cancel)
{
    double start = now();
    atomic_store(&r->open, 1);
    r->code = prism_tool_run(tool, argc, argv, on_write, r, cancel);
    atomic_store(&r->open, 0);
    r->seconds = now() - start;
}

/* ---- what the process uses ---------------------------------------------------------------- */

#ifdef ISIM /* doesn't tell */
static long threads_now(void) { return 0; }
static long resident_kb(void) { return 0; }
static long held_kb(void) { return 0; }
static size_t heap(void) { return 0; }
#elif defined(__APPLE__)
static long threads_now(void)
{
    thread_act_array_t list;
    mach_msg_type_number_t n = 0;
    if (task_threads(mach_task_self(), &list, &n))
        return -1;
    for (mach_msg_type_number_t i = 0; i < n; i++)
        mach_port_deallocate(mach_task_self(), list[i]);
    vm_deallocate(mach_task_self(), (vm_address_t)list, n * sizeof(*list));
    return n;
}

static long resident_kb(void)
{
    task_vm_info_data_t info;
    mach_msg_type_number_t n = TASK_VM_INFO_COUNT;
    return task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&info, &n) ? -1
                                                                             : (long)(info.phys_footprint / 1024);
}

static long held_kb(void)
{
    return resident_kb();
}

static size_t heap(void)
{
    malloc_statistics_t all;
    malloc_zone_pressure_relief(NULL, 0);
    malloc_zone_statistics(NULL, &all);
    return all.size_in_use;
}
#else
static long status(const char *key)
{
    char line[256];
    long value = -1;
    FILE *f = fopen("/proc/self/status", "r");
    while (f && fgets(line, sizeof(line), f))
        if (!strncmp(line, key, strlen(key)))
            value = strtol(line + strlen(key) + 1, NULL, 10);
    if (f)
        fclose(f);
    return value;
}

static long threads_now(void)
{
    return status("Threads");
}

static long resident_kb(void)
{
    return status("VmRSS");
}

/* Without the pages of files, which cost nothing: this is what iOS ends an app for. */
static long held_kb(void)
{
    return status("RssAnon");
}

static size_t heap(void)
{
    malloc_trim(0);
    struct mallinfo2 m = mallinfo2();
    return m.uordblks + m.hblkhd;
}
#endif

static int files_open(void)
{
    int n = 0;
    for (int fd = 0; fd < 1024; fd++)
        n += fcntl(fd, F_GETFD) >= 0;
    return n;
}

static void print_use(const char *when)
{
    printf("%-34s memory %6ld KB, in use %6zu KB, threads %ld, files %d\n", when, resident_kb(),
           heap() / 1024, threads_now(), files_open());
}

/* The most memory the process holds between the two calls. */
typedef struct Watch {
    atomic_int on;
    long before, most;
    pthread_t thread;
} Watch;

static void *watching(void *arg)
{
    Watch *w = arg;
    while (atomic_load(&w->on)) {
        long now = held_kb();
        if (now > w->most)
            w->most = now;
        usleep(10000);
    }
    return NULL;
}

static void watch(Watch *w)
{
    heap(); /* gives back what is free */
    w->before = w->most = held_kb();
    atomic_store(&w->on, 1);
    pthread_create(&w->thread, NULL, watching, w);
}

static long watched_mb(Watch *w)
{
    atomic_store(&w->on, 0);
    pthread_join(w->thread, NULL);
    return (w->most - w->before) / 1024;
}

/* ---- the suite ------------------------------------------------------------------------------- */

static int failures, checks;
static const char *dir;

static void check(int ok, const char *what)
{
    checks++;
    if (!ok)
        failures++;
    printf("%s  %s\n", ok ? "ok  " : "FAIL", what);
    fflush(stdout);
}

/* Splits a line at spaces, with {} for the test folder, and runs it. */
static void command(Result *r, const char *line, const volatile int *cancel)
{
    char *words[128], *copy = malloc(strlen(line) + 1), *save;
    int n = 0;
    strcpy(copy, line);
    for (char *w = strtok_r(copy, " ", &save); w; w = strtok_r(NULL, " ", &save)) {
        char *at = strstr(w, "{}"), *full = malloc(strlen(w) + strlen(dir) + 1);
        if (at)
            sprintf(full, "%.*s%s%s", (int)(at - w), w, dir, at + 2);
        else
            strcpy(full, w);
        words[n++] = full;
    }
    run(r, words[0], n - 1, (const char *const *)words + 1, cancel);
    for (int i = 0; i < n; i++)
        free(words[i]);
    free(copy);
}

static int ok(const char *line)
{
    Result r = { 0 };
    command(&r, line, NULL);
    int good = r.code == 0 && !r.bad;
    if (!good)
        printf("      %s -> %d\n%s\n", line, r.code, r.err.bytes ? r.err.bytes : "");
    clear(&r);
    return good;
}

static void le(FILE *f, unsigned value, int bytes)
{
    while (bytes--) {
        fputc(value & 255, f);
        value >>= 8;
    }
}

static void make_samples(void)
{
    char path[4096];
    FILE *f;
    /* 20 seconds of two tones, 16 bit, stereo */
    snprintf(path, sizeof(path), "%s/tone.wav", dir);
    f = fopen(path, "wb");
    unsigned samples = 44100 * 20;
    fputs("RIFF", f); le(f, 36 + samples * 4, 4); fputs("WAVEfmt ", f); le(f, 16, 4); le(f, 1, 2);
    le(f, 2, 2); le(f, 44100, 4); le(f, 44100 * 4, 4); le(f, 4, 2); le(f, 16, 2);
    fputs("data", f); le(f, samples * 4, 4);
    for (unsigned i = 0; i < samples; i++) {
        le(f, (unsigned short)((int)(i % 100) * 200 - 10000), 2);
        le(f, (unsigned short)((int)(i % 73) * 250 - 9000), 2);
    }
    fclose(f);
    /* 100 pictures with something that moves */
    for (int n = 0; n < 100; n++) {
        int w = 320, h = 180;
        snprintf(path, sizeof(path), "%s/p%03d.bmp", dir, n);
        f = fopen(path, "wb");
        fputs("BM", f); le(f, 54 + w * h * 3, 4); le(f, 0, 4); le(f, 54, 4); le(f, 40, 4);
        le(f, w, 4); le(f, h, 4); le(f, 1, 2); le(f, 24, 2); le(f, 0, 4); le(f, w * h * 3, 4);
        le(f, 2835, 4); le(f, 2835, 4); le(f, 0, 4); le(f, 0, 4);
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++) {
                int box = x > n * 2 && x < n * 2 + 60 && y > 40 && y < 100;
                fputc(box ? 255 : x, f); fputc(box ? 40 : y, f); fputc(box ? 40 : (x + y + n) & 255, f);
            }
        fclose(f);
    }
    /* a small PNG that says it is a picture of 12000 x 12000; nobody looks at the checksums */
    static const unsigned char giant[] =
        "\x89PNG\r\n\x1a\n" "\0\0\0\x0dIHDR" "\0\0\x2e\xe0" "\0\0\x2e\xe0" "\x08\2\0\0\0" "crc."
        "\0\0\0\x0aIDAT" "\x78\x9c\x63\0\0\0\1\0\1\0" "crc." "\0\0\0\0IEND" "crc.";
    snprintf(path, sizeof(path), "%s/giant.png", dir);
    f = fopen(path, "wb");
    fwrite(giant, 1, sizeof(giant) - 1, f);
    fclose(f);
}

typedef struct Job {
    const char *line;
    const char *out; /* what the output must be, or NULL */
    int code, times, good;
    pthread_t thread;
    const volatile int *cancel;
} Job;

static void *repeat(void *arg)
{
    Job *job = arg;
    for (int i = 0; i < job->times; i++) {
        Result r = { 0 };
        command(&r, job->line, NULL);
        int same = !job->out || !strcmp(job->out, r.out.bytes ? r.out.bytes : "");
        if (r.code == job->code && same && !r.bad)
            job->good++;
        else
            printf("      %s -> %d%s%s\n%s\n", job->line, r.code, same ? "" : ", other output",
                   r.bad ? ", bad callback" : "", r.err.bytes ? r.err.bytes : "");
        clear(&r);
    }
    return NULL;
}

typedef struct Alarm {
    int ms;
    volatile int flag;
    double at;
} Alarm;

static void *ring(void *arg)
{
    Alarm *a = arg;
    usleep(a->ms * 1000);
    a->at = now();
    a->flag = 1;
    return NULL;
}

/* Runs, cancels after ms and says how long the end took. */
static double cancelled(const char *line, int ms, int *code, Text *err)
{
    Alarm a = { .ms = ms };
    pthread_t thread;
    Result r = { 0 };
    pthread_create(&thread, NULL, ring, &a);
    command(&r, line, &a.flag);
    double end = now();
    int early = !a.flag;
    pthread_join(thread, NULL);
    *code = early ? -1 : r.code;
    if (err)
        *err = r.err, r.err.bytes = NULL;
    clear(&r);
    return end - a.at;
}

static void cancel_check(const char *name, const char *line, int ms)
{
    int code;
    char text[256];
    double took = cancelled(line, ms, &code, NULL);
    snprintf(text, sizeof(text), "cancel after %d ms: %s ends in %.0f ms with %d", ms, name,
             took * 1000, code);
    check(code == 255 && took < 0.5, text);
}

/* Waits until the threads of finished and left runs are gone. */
static int settled(long threads)
{
    for (int i = 0; i < 100; i++) {
        if (threads_now() <= threads)
            return 1;
        usleep(100000);
    }
    return 0;
}

static const char *const PROBE =
    "ffprobe -v error -print_format json -show_format -show_streams -i {}/av.webm";

static void suite_ffmpeg(void)
{
    char text[256];
    int code;
    make_samples();
    print_use("start");

    check(ok("ffmpeg -hide_banner -nostdin -y -loglevel error -framerate 25 -i {}/p%03d.bmp "
             "-i {}/tone.wav -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 300k -c:a libopus "
             "-shortest {}/av.webm"), "pictures and sound to WebM (VP9, Opus)");
    check(ok("ffmpeg -hide_banner -y -loglevel error -i {}/tone.wav -c:a aac -movflags +faststart "
             "{}/tone.m4a"), "WAV to M4A (AAC)");
    check(ok("ffmpeg -hide_banner -y -loglevel error -i {}/tone.wav -c:a libmp3lame -b:a 128k "
             "{}/tone.mp3"), "WAV to MP3");
    check(ok("ffmpeg -hide_banner -y -loglevel error -i {}/av.webm -i {}/tone.m4a -map 0:v -map 1:a "
             "-c copy {}/merged.mp4"), "merge without encoding to MP4");
    check(ok("ffmpeg -hide_banner -y -loglevel error -i {}/av.webm -vf fps=10,scale=160:-2,split[a][b];"
             "[a]palettegen[p];[b][p]paletteuse {}/small.gif"), "video to GIF with two filter chains");
    check(ok("ffmpeg -hide_banner -y -loglevel error -i {}/p000.bmp {}/one.jpg"), "BMP to JPEG");
    check(ok("ffmpeg -hide_banner -y -loglevel error -i {}/p000.bmp {}/one.webp"), "BMP to WebP");
    check(ok("ffmpeg -hide_banner -y -loglevel error -i {}/p000.bmp -vf negate {}/negative.png"),
          "a filter that is a kind of another one");

    /* what a run leaves behind must not reach the next one */
    Result a = { 0 }, b = { 0 };
    command(&a, PROBE, NULL);
    ok("ffprobe -v quiet -sexagesimal -unit -show_packets -of csv -i {}/tone.mp3");
    ok("ffmpeg -y -v quiet -copyts -max_error_rate 1 -i {}/tone.mp3 -f null -");
    command(&b, PROBE, NULL);
    check(a.code == 0 && a.out.len > 500 && strstr(a.out.bytes, "\"vp9\"") && !a.err.len,
          "ffprobe gives JSON and no errors");
    check(b.out.len == a.out.len && !memcmp(a.out.bytes, b.out.bytes, a.out.len),
          "the same ffprobe after runs with other options gives the same");
    clear(&b);
    command(&b, "ffmpeg -hide_banner -nostdin -y -loglevel error -nostats -progress pipe:1 -i {}/tone.wav "
                "-c:a libopus {}/p.opus", NULL);
    check(b.code == 0 && strstr(b.out.bytes, "progress=end") && !b.err.len, "-progress pipe:1");
    clear(&b);
    command(&b, "ffmpeg -v error -i {}/tone.wav -c copy -f wav pipe:1", NULL);
    check(b.code == 0 && b.out.len > 3528000 && !memcmp(b.out.bytes, "RIFF", 4),
          "a whole file through pipe:1");
    clear(&b);
    command(&b, "ffmpeg -hide_banner -i {}/missing.mp4 {}/x.mp4", NULL);
    snprintf(text, sizeof(text), "a missing file: code %d and a message", b.code);
    check(b.code == 254 && strstr(b.err.bytes, "No such file or directory"), text);
    clear(&b);
    command(&b, "ffmpeg -hide_banner -y -i {}/tone.wav -nonsense 1 {}/x.mp4", NULL);
    check(b.code == 8 && strstr(b.err.bytes, "Unrecognized option"), "an unknown option");
    clear(&b);
    command(&b, "ffprobe -v error -i {}/p000.bmp.no", NULL);
    check(b.code == 1 && strstr(b.err.bytes, "No such file"), "ffprobe with a missing file");
    clear(&b);
    command(&b, "ffmpeg -i {}/tone.wav {}/tone.mp3", NULL);
    check(b.code && strstr(b.err.bytes, "already exists"), "an existing file is not overwritten");
    clear(&b);
    command(&b, "ffmpeg -version", NULL);
    check(b.code == 0 && !strncmp(b.out.bytes, "ffmpeg version", 14) && !strstr(b.out.bytes, "gpl"),
          "-version, no GPL parts");
    clear(&b);
    command(&b, "ffmpeg -y -report -timelimit 1 -cpuflags 0 -max_alloc 10 -i {}/p000.bmp {}/r.png", NULL);
    check(b.code == 0 && strstr(b.err.bytes, "no effect inside an app"), "options for the whole process do nothing");
    clear(&b);
    command(&b, "ffmpeg -y -v error -i {}/giant.png {}/giant.jpg", NULL);
    check(b.code && strstr(b.err.bytes, "exceeds specified max pixel count"), "a picture too big for an app");
    clear(&b);
    check(ok("ffmpeg -y -v error -i {}/merged.mp4 -i {}/giant.png -map 0 -map 1 -c copy "
             "-disposition:v:1 attached_pic {}/covered.mp4"), "a video with such a cover is saved anyway");

    /* many, one after another */
    static const char *const mix[] = {
        "ffmpeg -hide_banner -y -loglevel error -i {}/av.webm -c copy {}/m.mkv",
        "ffprobe -v error -print_format json -show_format -show_streams -show_stream_groups -i {}/merged.mp4",
        "ffmpeg -hide_banner -y -loglevel error -i {}/one.jpg -vf scale=64:-2 {}/m.png",
        "ffmpeg -hide_banner -encoders",
        "ffmpeg -hide_banner -h muxer=mp4",
        "ffprobe -v error -show_packets -of csv -i {}/tone.m4a",
        "ffmpeg -hide_banner -y -loglevel error -ss 1 -t 1 -i {}/tone.wav -c:a libmp3lame {}/m.mp3",
        "ffmpeg -hide_banner -y -loglevel error -i {}/av.webm -t 0.4 -an {}/m.gif",
    };
    const int kinds = sizeof(mix) / sizeof(*mix);
    int good = 0, total = 0;
    size_t first = 0;
    long rss = 0;
    double start = now();
    for (int round = 0; round < 100; round++) {
        for (int i = 0; i < kinds; i++, total++)
            good += ok(mix[i]);
        /* runs that fail take other ways out */
        Result r = { 0 };
        command(&r, "ffmpeg -hide_banner -y -i {}/tone.wav -c:a nonsense {}/x.mp4", NULL);
        good += r.code != 0;
        clear(&r);
        command(&r, "ffprobe -v error -show_streams -i {}/samples.txt", NULL);
        good += r.code != 0;
        clear(&r);
        total += 2;
        if (round == 9) {
            first = heap();
            rss = resident_kb();
        }
        if (round % 30 == 9) {
            snprintf(text, sizeof(text), "after %d runs", total);
            print_use(text);
        }
    }
    snprintf(text, sizeof(text), "%d of %d runs one after another, %.1f ms each", good, total,
             (now() - start) * 1000 / total);
    check(good == total, text);
    long grown = ((long)heap() - (long)first) / 1024, rss_grown = resident_kb() - rss;
    snprintf(text, sizeof(text), "memory after 1000 runs against 100: in use %+ld KB, resident %+ld KB",
             grown, rss_grown);
    check(grown < 200 && rss_grown < 8000, text);

    /* side by side, each must see only its own */
    Result c = { 0 };
    command(&c, "ffprobe -v error -show_packets -of csv -i {}/tone.m4a", NULL);
    Job side[10] = {
        { PROBE, a.out.bytes, 0, 60, 0, 0, 0 },
        { "ffprobe -v error -show_packets -of csv -i {}/tone.m4a", c.out.bytes, 0, 60, 0, 0, 0 },
        { "ffmpeg -v quiet -y -i {}/av.webm -c copy {}/s1.mkv", "", 0, 60, 0, 0, 0 },
        { "ffmpeg -v debug -y -i {}/tone.wav -t 2 -c:a libmp3lame {}/s2.mp3", "", 0, 60, 0, 0, 0 },
        { "ffmpeg -v error -y -i {}/av.webm -t 0.4 -an {}/s3.gif", "", 0, 30, 0, 0, 0 },
        { "ffmpeg -v error -y -i {}/av.webm -t 1 -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -an {}/s4.webm", "", 0, 20, 0, 0, 0 },
        { "ffmpeg -i {}/none.mp4 {}/s5.mp4", "", 254, 60, 0, 0, 0 },
        { PROBE, a.out.bytes, 0, 60, 0, 0, 0 },
        { "ffmpeg -v error -y -i {}/tone.wav -c:a aac {}/s6.m4a", "", 0, 20, 0, 0, 0 },
        { "ffprobe -v error -unit -prefix -show_entries format=size -of default=nk=1:nw=1 -i {}/tone.wav", "3.528044 Mbyte\n", 0, 60, 0, 0, 0 },
    };
    good = total = 0;
    for (int i = 0; i < 10; i++)
        pthread_create(&side[i].thread, NULL, repeat, &side[i]);
    for (int i = 0; i < 10; i++) {
        pthread_join(side[i].thread, NULL);
        good += side[i].good;
        total += side[i].times;
    }
    snprintf(text, sizeof(text), "%d of %d runs in ten threads at once, outputs not mixed", good, total);
    check(good == total, text);
    clear(&a);
    clear(&c);
    print_use("after the parallel runs");

    /* stopping */
    long threads = 1;
    cancel_check("a slow encode", "ffmpeg -y -v error -stream_loop -1 -framerate 25 -i {}/p%03d.bmp "
                 "-vf scale=1920:1080 -c:v libvpx-vp9 -deadline best {}/c.webm", 700);
    cancel_check("a slow encode, at once", "ffmpeg -y -v error -stream_loop -1 -framerate 25 -i {}/p%03d.bmp "
                 "-vf scale=1920:1080 -c:v libvpx-vp9 -deadline best {}/c2.webm", 30);
    cancel_check("endless sound", "ffmpeg -y -v error -stream_loop -1 -i {}/tone.wav -c:a aac {}/c.m4a", 500);
    cancel_check("endless output to a pipe", "ffmpeg -v error -stream_loop -1 -i {}/tone.wav -f wav pipe:1", 300);
    cancel_check("a read at its own speed", "ffmpeg -v error -re -i {}/tone.wav -f null -", 300);
    cancel_check("a cut with faststart", "ffmpeg -y -v error -stream_loop -1 -i {}/tone.m4a -c copy -movflags +faststart {}/c3.m4a", 600);
    good = 1;
    for (int i = 0; i < 40; i++) {
        double took = cancelled("ffmpeg -y -v error -stream_loop -1 -i {}/tone.wav -c:a libmp3lame {}/c4.mp3",
                                5 + i * 7, &code, NULL);
        if (code != 255 || took >= 0.5) {
            printf("      after %d ms: %.0f ms, code %d\n", 5 + i * 7, took * 1000, code);
            good = 0;
        }
    }
    check(good, "40 runs cancelled at different moments");
    volatile int already = 1;
    command(&b, "ffmpeg -y -v error -i {}/tone.wav {}/never.mp3", &already);
    check(b.code == 255, "cancelled before the start");
    clear(&b);
    check(settled(threads), "all threads of the runs are gone");
    check(ok(PROBE), "a normal run after the cancelled ones");
    print_use("end");
}

/* ---- yt-dlp with test/site.py ----------------------------------------------------------------- */

static const char *site;

/* Like command(), with @ at the start of an address for the site. */
static void visit(Result *r, const char *line, const volatile int *cancel)
{
    char full[4096], *to = full;
    for (const char *c = line; *c; c++) {
        if (*c == '@' && c[1] == '/')
            to += sprintf(to, "%s", site);
        else if (*c == '@' && c[1] == 's' && c++)
            to += sprintf(to, "%s", getenv("PRISM_TEST_TLS"));
        else
            *to++ = *c;
    }
    *to = 0;
    command(r, full, cancel);
}

static int has(const Result *r, const char *text)
{
    return (r->out.bytes && strstr(r->out.bytes, text)) || (r->err.bytes && strstr(r->err.bytes, text));
}

static void expect(const char *line, int code, const char *text, const char *what)
{
    Result r = { 0 };
    char name[512];
    visit(&r, line, NULL);
    snprintf(name, sizeof(name), "%s (%.0f ms)", what, r.seconds * 1000);
    int good = r.code == code && !r.bad && (!text || has(&r, text));
    check(good, name);
    if (!good)
        printf("      %s -> %d\n%s\n%s\n", line, r.code, r.out.bytes ? r.out.bytes : "",
               r.err.bytes ? r.err.bytes : "");
    clear(&r);
}

static void *repeat_visit(void *arg)
{
    Job *job = arg;
    for (int i = 0; i < job->times; i++) {
        Result r = { 0 };
        visit(&r, job->line, job->cancel);
        if (r.code == job->code && !r.bad && (!job->out || has(&r, job->out)))
            job->good++;
        else
            printf("      %s -> %d\n%s\n%s\n", job->line, r.code, r.out.bytes ? r.out.bytes : "",
                   r.err.bytes ? r.err.bytes : "");
        clear(&r);
    }
    return NULL;
}

static void cancel_visit(const char *line, int ms, const char *what)
{
    Alarm a = { .ms = ms };
    pthread_t thread;
    Result r = { 0 };
    char text[512];
    pthread_create(&thread, NULL, ring, &a);
    visit(&r, line, &a.flag);
    double took = now() - a.at;
    int early = !a.flag;
    pthread_join(thread, NULL);
    snprintf(text, sizeof(text), "cancel %s: ends in %.0f ms with %d", what, took * 1000, r.code);
    check(!early && r.code == 255 && took < 0.5, text);
    if (early)
        printf("%s\n", r.err.bytes ? r.err.bytes : "");
    clear(&r);
}

#define GET "yt-dlp --ignore-config --ffmpeg-location prism-in-app --no-mtime -q "

static void suite_ytdlp(void)
{
    char text[512];
    Result r = { 0 };

    print_use("start");
    expect("yt-dlp --version", 0, "2026.", "the first --version");
    expect("yt-dlp --version", 0, "2026.", "the next one");
    print_use("Python runs");
    long threads = threads_now();
    expect("yt-dlp", 2, "You must provide at least one URL", "no arguments");
    expect("yt-dlp --nonsense", 2, "no such option", "an unknown option");
    expect(GET "-j @/missing", 1, "HTTP Error 404", "a missing page");
    expect("yt-dlp -v @/missing", 1, "exe versions: ffmpeg 9.1 (setts), ffprobe 9.1", "it finds ffmpeg and ffprobe");
    expect("yt-dlp -v @/missing", 1, "libraries: Cryptodome-", "it has the fast decryption");
    expect(GET "-j @/page", 0, "A test page", "a page with a video");
    expect(GET "-j @/gzip", 0, "A test page", "a compressed page");
    expect(GET "-o {}/y1.%(ext)s @/file/merged.mp4", 0, NULL, "download a file");
    check(ok("ffprobe -v error {}/y1.mp4"), "the file is a video");
    expect(GET "--downloader native -o {}/y2.%(ext)s @/file/list.m3u8", 0, NULL, "download HLS in pieces");
    check(ok("ffprobe -v error {}/y2.mp4"), "the pieces are a video");
    expect(GET "--downloader native -o {}/y8.%(ext)s @/file/secret.m3u8", 0, NULL, "download encrypted HLS");
    check(ok("ffprobe -v error {}/y8.mp4"), "it was decrypted");
    expect(GET "-x --audio-format mp3 --embed-metadata -o {}/y3.%(ext)s @/file/merged.mp4", 0, NULL, "only the sound, as MP3, with tags");
    check(ok("ffprobe -v error {}/y3.mp3"), "the MP3 is right");
    expect(GET "--merge-output-format mkv --remux-video mkv -o {}/y4.%(ext)s @/file/merged.mp4", 0, NULL, "another container");
    check(ok("ffprobe -v error {}/y4.mkv"), "the MKV is right");
    expect(GET "--embed-thumbnail --convert-thumbnails jpg -o {}/y5.%(ext)s @/page", 0, NULL, "with a thumbnail inside");
    expect(GET "--download-sections *1-2 -o {}/y6.%(ext)s @/file/merged.mp4", 1, "ffmpeg without a network", "a part that would need ffmpeg's network is refused");
    expect("yt-dlp --exec {}/nothing -o {}/y7.%(ext)s @/file/merged.mp4", 1, "cannot start other programs", "other programs don't start");

    int good = 0;
    size_t first = 0;
    for (int i = 0; i < 300; i++) {
        visit(&r, i % 3 ? GET "-j @/page" : GET "-j @/missing", NULL);
        good += r.code == !(i % 3) && !r.bad;
        clear(&r);
        if (i == 49)
            first = heap();
        if (i % 100 == 49) {
            snprintf(text, sizeof(text), "after %d runs", i + 1);
            print_use(text);
        }
    }
    check(good == 300, "300 runs one after another");
    long grown = ((long)heap() - (long)first) / 1024;
    snprintf(text, sizeof(text), "memory from run 50 to 300: %+ld KB", grown);
    check(grown < 1000, text);

    Job side[8] = {
        { "yt-dlp --version", "2026.", 0, 30, 0, 0, 0 },
        { "yt-dlp --nonsense", "no such option", 2, 30, 0, 0, 0 },
        { GET "-J @/missing", "404", 1, 30, 0, 0, 0 },
        { GET "-j @/page", "A test page", 0, 30, 0, 0, 0 },
        { "yt-dlp --help", "Usage", 0, 10, 0, 0, 0 },
        { "ffmpeg -version", "ffmpeg version", 0, 30, 0, 0, 0 },
        { GET "--force-overwrites -x --audio-format m4a -o {}/z1.%(ext)s @/file/merged.mp4", NULL, 0, 10, 0, 0, 0 },
        { GET "--force-overwrites --downloader native -o {}/z2.%(ext)s @/file/list.m3u8", NULL, 0, 10, 0, 0, 0 },
    };
    /* sites that want to break the app */
    static const struct { const char *line, *text; int code, mb; } bad[] = {
        { GET "-j @/endless", "too big", 1, 200 },
        { GET "-j @/bomb", "too big", 1, 200 },
        { GET "-j @/away", "A test page", 0, 100 },
        { GET "--downloader native -o {}/huge.ts @/huge.m3u8", NULL, 0, 100 },
    };
    for (size_t i = 0; i < sizeof(bad) / sizeof(*bad); i++) {
        Watch w = { 0 };
        watch(&w);
        visit(&r, bad[i].line, NULL);
        long mb = watched_mb(&w);
        snprintf(text, sizeof(text), "%s: code %d, %.1f s, %ld MB of memory", strchr(bad[i].line, '@') + 1,
                 r.code, r.seconds, mb);
        check(r.code == bad[i].code && (!bad[i].text || has(&r, bad[i].text)) && mb < bad[i].mb, text);
        if (r.code != bad[i].code)
            printf("%s\n", r.err.bytes ? r.err.bytes : "");
        clear(&r);
    }
    snprintf(text, sizeof(text), "%s/huge.ts", dir);
    struct stat st = { 0 };
    check(!stat(text, &st) && st.st_size == 400 << 20, "the huge piece is complete");
    unlink(text);
    /* A search that takes hours must not keep the others waiting, and has to end when it's told to. */
    Alarm late = { 0 };
    Job greedy = { GET "-j @/greedy", NULL, 255, 1, 0, 0, &late.flag };
    pthread_create(&greedy.thread, NULL, repeat_visit, &greedy);
    sleep(3);
    double slowest = 0;
    for (int i = 0; i < 5; i++) {
        double begin = now();
        visit(&r, GET "-j @/page", NULL);
        if (r.code || now() - begin > slowest)
            slowest = r.code ? 1000 : now() - begin;
        clear(&r);
    }
    snprintf(text, sizeof(text), "beside a page that keeps a search busy, others take %.1f s at most", slowest);
    check(slowest < 5, text);
    late.flag = 1;
    pthread_join(greedy.thread, NULL);
    check(greedy.good == 1 && settled(threads), "that search ends when it's cancelled");

    int total = 0;
    good = 0;
    for (int i = 0; i < 8; i++)
        pthread_create(&side[i].thread, NULL, repeat_visit, &side[i]);
    for (int i = 0; i < 8; i++) {
        pthread_join(side[i].thread, NULL);
        good += side[i].good;
        total += side[i].times;
    }
    snprintf(text, sizeof(text), "%d of %d runs side by side", good, total);
    check(good == total, text);
    cancel_visit(GET "-j @/silent", 600, "while a server doesn't answer");
    cancel_visit(GET "-o {}/c.%(ext)s @/slow", 900, "a slow download");
    cancel_visit(GET "-N 4 -o {}/c.%(ext)s @/slow", 900, "a slow download with threads");
    good = 1;
    for (int i = 0; i < 30; i++) {
        Alarm a = { .ms = 100 + i * 20 };
        pthread_t thread;
        pthread_create(&thread, NULL, ring, &a);
        visit(&r, GET "--no-check-certificates -N 2 -o {}/c1.%(ext)s @s/slow", &a.flag);
        double end = now();
        pthread_join(thread, NULL);
        if (r.code != 255 || end - a.at > 0.5) {
            printf("      after %d ms: %.0f ms, code %d %s\n", a.ms, (end - a.at) * 1000, r.code, r.err.bytes ? r.err.bytes : "");
            good = 0;
        }
        clear(&r);
    }
    check(good, "30 slow downloads over TLS cancelled at different moments");
    /* 192.0.2.1 never answers (RFC 5737) */
    cancel_visit("yt-dlp --socket-timeout 60 http://192.0.2.1/x.mp4", 600, "a connection that doesn't open");
    cancel_visit("yt-dlp --retries 9 --retry-sleep 30 -o {}/c4.%(ext)s @/busy?1", 1500, "while yt-dlp waits");
    cancel_visit("yt-dlp @/page --sleep-interval 30 -o {}/c5.%(ext)s", 900, "before a download");
    good = 1;
    for (int i = 0; i < 25; i++) {
        int code;
        Alarm a = { .ms = 1 + i * 6 };
        pthread_t thread;
        pthread_create(&thread, NULL, ring, &a);
        visit(&r, GET "--force-overwrites -x --audio-format mp3 -o {}/c6.%(ext)s @/file/merged.mp4", &a.flag);
        double end = now();
        code = r.code;
        pthread_join(thread, NULL);
        if (code && (code != 255 || end - a.at > 0.5)) {
            printf("      after %d ms: %.0f ms, code %d %s\n", a.ms, (end - a.at) * 1000, code, r.err.bytes ? r.err.bytes : "");
            good = 0;
        }
        clear(&r);
    }
    check(good, "25 runs cancelled at different moments");
    check(settled(threads), "all threads of the runs are gone");
    expect(GET "-j @/page", 0, "A test page", "a normal run after the cancelled ones");
    print_use("end");
}

/* ---- like the program ------------------------------------------------------------------------ */

typedef struct Shared {
    const char *tool;
    int argc;
    const char *const *argv;
    int quiet, code;
    const volatile int *cancel;
    pthread_t thread;
} Shared;

static void *one(void *arg)
{
    Shared *s = arg;
    Result r = { .echo = !s->quiet };
    run(&r, s->tool, s->argc, s->argv, s->cancel);
    s->code = r.code;
    fflush(stdout);
    if (s->quiet)
        printf("code %d, %.2f s, output %zu, errors %zu bytes\n", r.code, r.seconds, r.out.len, r.err.len);
    clear(&r);
    return NULL;
}

int main(int argc, char **argv)
{
    int times = 1, parallel = 1, stats = 0, i = 1;
    Shared s = { 0 };
    Alarm alarm = { 0 };
    pthread_t thread;
    const char *files = getenv("PRISM_RESOURCES"), *cache = getenv("PRISM_CACHE");
#ifdef __APPLE__
    char here[4096];
    uint32_t size = sizeof(here);
    if (!files && !_NSGetExecutablePath(here, &size)) {
        *strrchr(here, '/') = 0; /* the app's folder has the folder "python" */
        files = here;
    }
#endif
    if (!cache)
        cache = getenv("TMPDIR");

    if (files && prism_tools_init(files, cache ? cache : "/tmp/prism-cache"))
        fprintf(stderr, "no Python files in %s\n", files);
    for (; i < argc && argv[i][0] == '-'; i++) {
        if (!strcmp(argv[i], "--times"))
            times = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--parallel"))
            parallel = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--cancel"))
            alarm.ms = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--stats"))
            stats = 1;
        else if (!strcmp(argv[i], "--quiet"))
            s.quiet = 1;
        else if (!strcmp(argv[i], "--warm")) {
            prism_tools_warm();
            sleep(4);
        }
    }
    if (i + 2 < argc && !strcmp(argv[i], "suite")) {
        dir = argv[i + 2];
        if (!strcmp(argv[i + 1], "ffmpeg"))
            suite_ffmpeg();
        else if (!(site = getenv("PRISM_TEST_SITE")))
            return 2;
        else
            suite_ytdlp();
        printf("%d checks, %d failed\n", checks, failures);
        return failures != 0;
    }
    if (i >= argc)
        return 2;
    s.tool = argv[i];
    s.argc = argc - i - 1;
    s.argv = (const char *const *)argv + i + 1;
    if (alarm.ms) {
        s.cancel = &alarm.flag;
        pthread_create(&thread, NULL, ring, &alarm);
    }
    for (int n = 0; n < times; n++) {
        Shared all[64];
        Watch w = { 0 };
        if (stats)
            watch(&w);
        for (int p = 0; p < parallel && p < 64; p++) {
            all[p] = s;
            pthread_create(&all[p].thread, NULL, one, &all[p]);
        }
        for (int p = 0; p < parallel && p < 64; p++) {
            pthread_join(all[p].thread, NULL);
            s.code = all[p].code;
        }
        if (alarm.ms && alarm.flag)
            printf("ended %.0f ms after the cancel\n", (now() - alarm.at) * 1000);
        if (stats) {
            printf("at most %ld MB of memory more\n", watched_mb(&w));
            print_use("");
        }
    }
    return s.code;
}
