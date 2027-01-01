/*
 * Runs of ffmpeg, ffprobe and yt-dlp inside the app.
 *
 * Every run has a thread of its own and a PrismRun with all its state. Threads that FFmpeg
 * starts for a run inherit it. The caller only waits, so a cancelled run can be left behind
 * when a library does not return in time: it then finishes alone and nobody hears of it.
 */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif

#define FFTOOLS_INPROCESS_HOST /* the types and functions, without the names for the programs */
#include "fftools/inprocess.h"
#include "runs.h"

#include <errno.h>
#include <string.h>

#define TOOL_STACK   (8u << 20)
/* An iPhone gives new threads 512 KB, less than FFmpeg expects. */
#define WORKER_STACK (2u << 20)
#define POLL_MS      20
#define GRACE_MS     350

enum Tool { FFMPEG, FFPROBE, YT_DLP };

struct PrismRun {
    PrismProgram program;
    enum Tool tool;
    int argc;
    char **argv; /* argv[0] is the name of the tool */

    /* the log of ffmpeg and ffprobe */
    pthread_mutex_t log_lock;
    _Atomic(void (*)(void *, int, const char *, va_list)) log_callback;
    atomic_int log_level, log_flags;
    int log_prefix, log_repeats;
    char log_last[1024];

    volatile int stop;
    atomic_int users;

    pthread_mutex_t lock;
    pthread_cond_t changed;
    int finished, code;

    pthread_mutex_t write_lock;
    prism_write_fn write;
    void *ctx;
};

static _Thread_local PrismRun *current;

/* ---- the life of a run ------------------------------------------------------------------ */

/* For a library thread that belongs to no run: log lines and output of nobody. */
static pthread_mutex_t only_lock = PTHREAD_MUTEX_INITIALIZER;
static PrismRun *runs[64];

void prism_run_release(PrismRun *run)
{
    if (atomic_fetch_sub(&run->users, 1) != 1)
        return;
    if (run->program.out)
        fclose(run->program.out);
    if (run->program.err)
        fclose(run->program.err);
    for (int i = 0; i < run->argc; i++)
        free(run->argv[i]);
    free(run->argv);
    pthread_mutex_destroy(&run->log_lock);
    pthread_mutex_destroy(&run->lock);
    pthread_mutex_destroy(&run->write_lock);
    pthread_cond_destroy(&run->changed);
    free(run);
}

void prism_run_keep(PrismRun *run)
{
    atomic_fetch_add(&run->users, 1);
}

static void run_finish(PrismRun *run, int code)
{
    pthread_mutex_lock(&run->lock);
    if (!run->finished) {
        run->finished = 1;
        run->code = code;
        pthread_cond_broadcast(&run->changed);
    }
    pthread_mutex_unlock(&run->lock);
}

void prism_run_write(PrismRun *run, int stream, const char *bytes, size_t len)
{
    if (!len)
        return;
    pthread_mutex_lock(&run->write_lock);
    if (run->write)
        run->write(run->ctx, stream, bytes, len);
    pthread_mutex_unlock(&run->write_lock);
}

int prism_run_stopped(PrismRun *run)
{
    return is_set(&run->stop);
}

const volatile int *prism_run_stop_flag(PrismRun *run)
{
    return &run->stop;
}

int prism_run_argc(PrismRun *run)
{
    return run->argc - 1;
}

const char *const *prism_run_argv(PrismRun *run)
{
    return (const char *const *)run->argv + 1;
}

/* ---- the streams of a run --------------------------------------------------------------- */

#ifdef __APPLE__
static int write_out(void *run, const char *bytes, int len)
{
    prism_run_write(run, 1, bytes, len);
    return len;
}

static int write_err(void *run, const char *bytes, int len)
{
    prism_run_write(run, 2, bytes, len);
    return len;
}

static FILE *open_stream(PrismRun *run, int stream)
{
    return funopen(run, NULL, stream == 1 ? write_out : write_err, NULL, NULL);
}
#else
static ssize_t write_out(void *run, const char *bytes, size_t len)
{
    prism_run_write(run, 1, bytes, len);
    return len;
}

static ssize_t write_err(void *run, const char *bytes, size_t len)
{
    prism_run_write(run, 2, bytes, len);
    return len;
}

static FILE *open_stream(PrismRun *run, int stream)
{
    return fopencookie(run, "w", (cookie_io_functions_t){
        .write = stream == 1 ? write_out : write_err });
}
#endif

/* ---- what the programs ask -------------------------------------------------------------- */

const PrismVars prism_vars_template = {
    /* ffmpeg */
    .copy_ts_first_pts       = AV_NOPTS_VALUE,
    .report_last_time        = -1,
    .report_first            = 1,
    .dts_delta_threshold     = 10,
    .dts_error_threshold     = 3600 * 30,
    .copy_tb                 = -1,
    .print_stats             = -1,
    .max_error_rate          = 2.0 / 3,
    .vstats_version          = 2,
    .auto_conversion_filters = 1,
    .stats_period            = 500000,
    /* ffprobe */
    .show_private_data       = 1,
    .show_optional_fields    = -1,
    .find_stream_info        = 1,
    .log_print_prefix        = 1,
};

PrismProgram *prism_program(void)
{
    static PrismProgram nobody;
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    if (current)
        return &current->program;
    /* No code gets here today: only threads of a run call this. */
    pthread_mutex_lock(&lock);
    if (!nobody.out) {
        nobody.program_name = "ffmpeg";
        nobody.vars = prism_vars_template;
        nobody.err = fopen("/dev/null", "w");
        nobody.out = fopen("/dev/null", "w");
    }
    pthread_mutex_unlock(&lock);
    return &nobody;
}

void *prism_option_target(void *in_template)
{
    const char *base = (const char *)&prism_vars_template, *at = in_template;
    if (at < base || at >= base + sizeof(prism_vars_template))
        return in_template;
    return (char *)&prism_program()->vars + (at - base);
}

int prism_stopped(void)
{
    return current && is_set(&current->stop);
}

/* ---- the log ------------------------------------------------------------------------------ */

int prism_log_get(int *level, int *flags)
{
    PrismRun *run = current;
    if (!run)
        return 0;
    if (level)
        *level = atomic_load(&run->log_level);
    if (flags)
        *flags = atomic_load(&run->log_flags);
    return 1;
}

int prism_log_put(const int *level, const int *flags)
{
    PrismRun *run = current;
    if (!run)
        return 0;
    if (level)
        atomic_store(&run->log_level, *level);
    if (flags)
        atomic_store(&run->log_flags, *flags);
    return 1;
}

void prism_log_set_callback(void (*callback)(void *, int, const char *, va_list))
{
    if (current)
        atomic_store(&current->log_callback, callback ? callback : prism_log_default);
}

/* As av_log_default_callback(), without colours and for one run. */
void prism_log_default(void *ptr, int level, const char *fmt, va_list vl)
{
    PrismRun *run = current;
    char line[1024];

    if (level >= 0)
        level &= 0xff; /* the rest is a colour */
    if (!run || level > atomic_load(&run->log_level))
        return;
    pthread_mutex_lock(&run->log_lock);
    av_log_format_line(ptr, level, fmt, vl, line, sizeof(line), &run->log_prefix);
    size_t len = strlen(line);
    if (run->log_prefix && (atomic_load(&run->log_flags) & AV_LOG_SKIP_REPEATED) && len &&
        line[len - 1] != '\r' && !strcmp(line, run->log_last)) {
        run->log_repeats++;
        pthread_mutex_unlock(&run->log_lock);
        return;
    }
    if (run->log_repeats > 0) {
        char note[64];
        int n = snprintf(note, sizeof(note), "    Last message repeated %d times\n",
                         run->log_repeats);
        prism_run_write(run, 2, note, n);
        run->log_repeats = 0;
    }
    memcpy(run->log_last, line, len + 1);
    for (unsigned char *c = (unsigned char *)line; *c; c++)
        if (*c < 0x08 || (*c > 0x0d && *c < 0x20))
            *c = '?';
    prism_run_write(run, 2, line, len);
    pthread_mutex_unlock(&run->log_lock);
}

/* The one callback libavutil knows. A thread that a system library started (VideoToolbox) has
 * no run of its own; what it says goes to the run that is alone, or nowhere. */
static void log_line(void *ptr, int level, const char *fmt, va_list vl)
{
    PrismRun *run = current, *borrowed = NULL;
    if (!run) {
        int found = 0;
        pthread_mutex_lock(&only_lock);
        for (size_t i = 0; i < sizeof(runs) / sizeof(*runs); i++)
            if (runs[i]) {
                borrowed = runs[i];
                found++;
            }
        if (found == 1)
            prism_run_keep(borrowed);
        else
            borrowed = NULL;
        pthread_mutex_unlock(&only_lock);
        if (!borrowed)
            return;
        current = run = borrowed;
    }
    atomic_load(&run->log_callback)(ptr, level, fmt, vl);
    if (borrowed) {
        current = NULL;
        prism_run_release(borrowed);
    }
}

/* ---- pipe:0, pipe:1 and pipe:2 -------------------------------------------------------------- */

int prism_std_write(int fd, const void *buf, int size)
{
    PrismRun *run = current;
    if (!run || fd < 1)
        return AVERROR(EBADF);
    if (is_set(&run->stop))
        return AVERROR_EXIT;
    fflush(fd == 1 ? run->program.out : run->program.err);
    prism_run_write(run, fd, buf, size);
    return size;
}

int prism_std_read(void *buf, int size)
{
    return AVERROR_EOF; /* nobody types into an app's ffmpeg */
}

/* ---- threads and broken promises --------------------------------------------------------------- */

typedef struct Start {
    void *(*work)(void *);
    void *arg;
    PrismRun *run;
} Start;

static void *start(void *arg)
{
    Start s = *(Start *)arg;
    free(arg);
    current = s.run;
    void *result = s.work(s.arg);
    current = NULL;
    if (s.run)
        prism_run_release(s.run);
    return result;
}

/* The libraries are built with this in place of pthread_create(). */
int prism_pthread_create(pthread_t *thread, const pthread_attr_t *attr, void *(*work)(void *),
                         void *arg)
{
    pthread_attr_t own;
    size_t stack = 0;
    int detached = PTHREAD_CREATE_JOINABLE, ret;
    Start *s = malloc(sizeof(*s));
    if (!s)
        return EAGAIN;
    *s = (Start){ work, arg, current };
    if (attr) {
        pthread_attr_getstacksize(attr, &stack);
        pthread_attr_getdetachstate(attr, &detached);
    }
    pthread_attr_init(&own);
    pthread_attr_setstacksize(&own, stack > WORKER_STACK ? stack : WORKER_STACK);
    pthread_attr_setdetachstate(&own, detached);
    if (s->run)
        prism_run_keep(s->run);
    ret = pthread_create(thread, &own, start, s);
    pthread_attr_destroy(&own);
    if (ret) {
        if (s->run)
            prism_run_release(s->run);
        free(s);
    }
    return ret;
}

/* The libraries are built with this in place of abort(), exit() and assert(): their internal
 * errors end the run, not the app. The thread stays where it is, because nothing after the
 * assertion may happen. */
_Noreturn void prism_abort(void)
{
    static const char text[] = "Internal error, the run was stopped\n";
    PrismRun *run = current;
    if (!run)
        abort();
    prism_run_write(run, 2, text, sizeof(text) - 1);
    __atomic_store_n(&run->stop, 1, __ATOMIC_RELAXED);
    run_finish(run, 134);
    for (;;)
        pause();
}

_Noreturn void prism_exit(int code)
{
    prism_abort();
}

/* assert() of Apple's and of Linux' C library */
_Noreturn void prism_assert_rtn(const char *function, const char *file, int line, const char *text)
{
    prism_abort();
}

_Noreturn void prism_assert_fail(const char *text, const char *file, unsigned line,
                                 const char *function)
{
    prism_abort();
}

/* ---- running --------------------------------------------------------------------------------- */

static void enlist(PrismRun *run, int in)
{
    pthread_mutex_lock(&only_lock);
    for (size_t i = 0; i < sizeof(runs) / sizeof(*runs); i++)
        if (runs[i] == (in ? NULL : run)) {
            runs[i] = in ? run : NULL;
            break;
        }
    pthread_mutex_unlock(&only_lock);
}

static void *run_tool(void *arg)
{
    PrismRun *run = arg;
    int code;

    if (run->tool == YT_DLP) {
        code = prism_python_run(run);
    } else {
        enlist(run, 1);
        code = run->tool == FFMPEG ? ffmpeg_main(run->argc, run->argv)
                                   : ffprobe_main(run->argc, run->argv);
        enlist(run, 0);
        if (run->log_repeats > 0)
            fprintf(run->program.err, "    Last message repeated %d times\n", run->log_repeats);
        fflush(run->program.out);
        fflush(run->program.err);
        /* A real program ends with the low byte of what main() returns. */
        if (code)
            code = code & 0xff ? code & 0xff : 1;
        if (is_set(&run->stop))
            code = PRISM_CANCELLED;
    }
    run_finish(run, code);
    return NULL;
}

/* Writing to a connection that the other side, or a cancelled run, has closed gives an error. It
 * would also end the whole app, unless the app decided something else about this signal. */
static void ignore_sigpipe(void)
{
    struct sigaction now;
    if (!sigaction(SIGPIPE, NULL, &now) && !(now.sa_flags & SA_SIGINFO) && now.sa_handler == SIG_DFL)
        signal(SIGPIPE, SIG_IGN);
}

static void set_up_once(void)
{
    ignore_sigpipe();
    av_log_set_callback(log_line);
}

static PrismRun *run_new(enum Tool tool, int argc, const char *const *argv, prism_write_fn write,
                         void *ctx)
{
    static const char *const names[] = { "ffmpeg", "ffprobe", "yt-dlp" };
    PrismRun *run = calloc(1, sizeof(*run));
    if (!run)
        return NULL;
    pthread_mutex_init(&run->log_lock, NULL);
    pthread_mutex_init(&run->lock, NULL);
    pthread_mutex_init(&run->write_lock, NULL);
    prism_cond_init(&run->changed);
    atomic_store(&run->users, 1);
    run->tool = tool;
    run->write = write;
    run->ctx = ctx;
    run->argv = calloc(argc + 2, sizeof(char *));
    if (!run->argv)
        goto fail;
    for (int i = 0; i <= argc; i++) {
        run->argv[i] = strdup(i ? argv[i - 1] : names[tool]);
        if (!run->argv[i])
            goto fail;
        run->argc = i + 1;
    }
    if (tool != YT_DLP) {
        run->program.vars = prism_vars_template;
        run->program.program_name = names[tool];
        run->program.program_birth_year = tool == FFMPEG ? 2000 : 2007;
        run->program.show_help_default =
            tool == FFMPEG ? ffmpeg_show_help_default : ffprobe_show_help_default;
        run->program.out = open_stream(run, 1);
        run->program.err = open_stream(run, 2);
        if (!run->program.out || !run->program.err)
            goto fail;
        setvbuf(run->program.err, NULL, _IONBF, 0);
        atomic_store(&run->log_level, AV_LOG_INFO);
        atomic_store(&run->log_callback, prism_log_default);
        run->log_prefix = 1;
    }
    return run;
fail:
    prism_run_release(run);
    return NULL;
}

static int64_t now_ms(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000LL + t.tv_nsec / 1000000;
}

int prism_cond_init(pthread_cond_t *cond)
{
#ifdef __APPLE__
    return pthread_cond_init(cond, NULL);
#else
    pthread_condattr_t attr;
    pthread_condattr_init(&attr);
    pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    int ret = pthread_cond_init(cond, &attr);
    pthread_condattr_destroy(&attr);
    return ret;
#endif
}

void prism_cond_wait(pthread_cond_t *cond, pthread_mutex_t *mutex, int64_t us)
{
#ifdef __APPLE__
    struct timespec t = { us / 1000000, us % 1000000 * 1000 };
    pthread_cond_timedwait_relative_np(cond, mutex, &t);
#else
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    us += t.tv_nsec / 1000;
    t.tv_sec += us / 1000000;
    t.tv_nsec = us % 1000000 * 1000;
    pthread_cond_timedwait(cond, mutex, &t);
#endif
}

/* Waits up to ms for the end of the run. */
static int wait_finished(PrismRun *run, int ms)
{
    int finished;
    pthread_mutex_lock(&run->lock);
    if (!run->finished)
        prism_cond_wait(&run->changed, &run->lock, ms * 1000LL);
    finished = run->finished;
    pthread_mutex_unlock(&run->lock);
    return finished;
}

int prism_run_nested(const char *tool, int argc, const char *const *argv, prism_write_fn write,
                     void *ctx, const volatile int *cancel, const volatile int *parent)
{
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    static const char failed[] = "The tool could not start: out of memory\n";
    enum Tool which;
    pthread_t thread;
    pthread_attr_t attr;
    PrismRun *run;
    int code, ret;

    if (!strcmp(tool, "ffmpeg"))
        which = FFMPEG;
    else if (!strcmp(tool, "ffprobe"))
        which = FFPROBE;
    else if (!strcmp(tool, "yt-dlp"))
        which = YT_DLP;
    else
        return 127;

    pthread_once(&once, set_up_once);
    run = run_new(which, argc, argv, write, ctx);
    if (!run) {
        if (write)
            write(ctx, 2, failed, sizeof(failed) - 1);
        return 1;
    }

    Start *s = malloc(sizeof(*s));
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, TOOL_STACK);
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    ret = ENOMEM;
    if (s) {
        *s = (Start){ run_tool, run, run };
        prism_run_keep(run);
        ret = pthread_create(&thread, &attr, start, s);
    }
    pthread_attr_destroy(&attr);
    if (ret) {
        if (s)
            prism_run_release(run);
        free(s);
        prism_run_write(run, 2, failed, sizeof(failed) - 1);
        prism_run_release(run);
        return 1;
    }

    while (!wait_finished(run, cancel || parent ? POLL_MS : 1000)) {
        if (!is_set(cancel) && !is_set(parent))
            continue;
        __atomic_store_n(&run->stop, 1, __ATOMIC_RELAXED);
        if (which == YT_DLP)
            prism_python_stop(run);
        int64_t until = now_ms() + GRACE_MS;
        while (!wait_finished(run, POLL_MS) && now_ms() < until)
            ;
        break;
    }

    /* From here on the caller's memory may go away. */
    pthread_mutex_lock(&run->write_lock);
    run->write = NULL;
    pthread_mutex_unlock(&run->write_lock);
    pthread_mutex_lock(&run->lock);
    code = run->finished ? run->code : PRISM_CANCELLED;
    pthread_mutex_unlock(&run->lock);
    prism_run_release(run);
    return code;
}

int prism_tool_run(const char *tool, int argc, const char *const *argv, prism_write_fn write,
                   void *ctx, const volatile int *cancel)
{
    return prism_run_nested(tool, argc, argv, write, ctx, cancel, NULL);
}

int prism_tools_init(const char *bundle_dir, const char *cache_dir)
{
    return prism_python_init(bundle_dir, cache_dir);
}

void prism_tools_warm(void)
{
    prism_python_warm();
}
