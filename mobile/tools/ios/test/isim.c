/* What isim's C library lacks of Apple's and the frameworks need (app.sh isim). Only for the test:
 * the frameworks are linked to this in place of libSystem, and it passes everything else on. */
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/time.h>

/* The system's own versions of what is replaced below, in a library of their own (-DREAL): there
 * the names mean libSystem's. */
#define SYSTEM(type, name, args, use) \
    type system_##name args
#ifdef REAL
#undef SYSTEM
#define SYSTEM(type, name, args, use) \
    type system_##name args { return name use; }
#endif
SYSTEM(int, fclose, (FILE *f), (f));
SYSTEM(size_t, fwrite, (const void *data, size_t size, size_t n, FILE *f), (data, size, n, f));
SYSTEM(int, vfprintf, (FILE *f, const char *format, va_list args), (f, format, args));
SYSTEM(int, fputs, (const char *text, FILE *f), (text, f));
SYSTEM(int, fputc, (int c, FILE *f), (c, f));
SYSTEM(int, fflush, (FILE *f), (f));
SYSTEM(int, setvbuf, (FILE *f, char *buffer, int mode, size_t size), (f, buffer, mode, size));

#ifndef REAL
/* ---- streams that call a function ------------------------------------------------------------ */

typedef struct Stream {
    FILE file; /* never used, only its place is needed */
    void *ctx;
    int (*write)(void *, const char *, int);
} Stream;

static Stream *open_streams[256];
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;

static Stream *ours(FILE *f)
{
    Stream *found = NULL;
    pthread_mutex_lock(&lock);
    for (int i = 0; i < 256 && !found; i++)
        if (open_streams[i] && (FILE *)open_streams[i] == f)
            found = open_streams[i];
    pthread_mutex_unlock(&lock);
    return found;
}

FILE *funopen(const void *ctx, int (*read)(void *, char *, int),
              int (*write)(void *, const char *, int), fpos_t (*seek)(void *, fpos_t, int),
              int (*close)(void *))
{
    Stream *s = calloc(1, sizeof(*s));
    s->ctx = (void *)ctx;
    s->write = write;
    pthread_mutex_lock(&lock);
    for (int i = 0; i < 256; i++)
        if (!open_streams[i]) {
            open_streams[i] = s;
            break;
        }
    pthread_mutex_unlock(&lock);
    return (FILE *)s;
}

int fclose(FILE *f)
{
    Stream *s = ours(f);
    if (!s)
        return system_fclose(f);
    pthread_mutex_lock(&lock);
    for (int i = 0; i < 256; i++)
        if (open_streams[i] == s)
            open_streams[i] = NULL;
    pthread_mutex_unlock(&lock);
    free(s);
    return 0;
}

size_t fwrite(const void *data, size_t size, size_t n, FILE *f)
{
    Stream *s = ours(f);
    if (!s)
        return system_fwrite(data, size, n, f);
    if (size * n)
        s->write(s->ctx, data, (int)(size * n));
    return n;
}

int vfprintf(FILE *f, const char *format, va_list args)
{
    Stream *s = ours(f);
    if (!s)
        return system_vfprintf(f, format, args);
    va_list again;
    va_copy(again, args);
    int len = vsnprintf(NULL, 0, format, args);
    char *text = malloc(len + 1);
    vsnprintf(text, len + 1, format, again);
    va_end(again);
    if (len > 0)
        s->write(s->ctx, text, len);
    free(text);
    return len;
}

int fprintf(FILE *f, const char *format, ...)
{
    va_list args;
    va_start(args, format);
    int ret = vfprintf(f, format, args);
    va_end(args);
    return ret;
}

int fputs(const char *text, FILE *f)
{
    if (!ours(f))
        return system_fputs(text, f);
    fwrite(text, 1, strlen(text), f);
    return 0;
}

int fputc(int c, FILE *f)
{
    char byte = (char)c;
    if (!ours(f))
        return system_fputc(c, f);
    fwrite(&byte, 1, 1, f);
    return (unsigned char)byte;
}

int fflush(FILE *f)
{
    return f && ours(f) ? 0 : system_fflush(f);
}

int setvbuf(FILE *f, char *buffer, int mode, size_t size)
{
    return ours(f) ? 0 : system_setvbuf(f, buffer, mode, size);
}

int __srget(FILE *f)
{
    return fgetc(f);
}

/* ---- other names of functions that are there -------------------------------------------------- */

FILE *fopen_apple(const char *, const char *) __asm("_fopen$DARWIN_EXTSN");
FILE *fopen_apple(const char *path, const char *mode) { return fopen(path, mode); }
FILE *fdopen_apple(int, const char *) __asm("_fdopen$DARWIN_EXTSN");
FILE *fdopen_apple(int fd, const char *mode) { return fdopen(fd, mode); }
char *realpath_apple(const char *, char *) __asm("_realpath$DARWIN_EXTSN");
char *realpath_apple(const char *path, char *out) { return realpath(path, out); }
int select_apple(int, fd_set *, fd_set *, fd_set *, struct timeval *) __asm("_select$DARWIN_EXTSN");
int select_apple(int n, fd_set *r, fd_set *w, fd_set *e, struct timeval *t) { return select(n, r, w, e, t); }

void *__memcpy_chk(void *to, const void *from, size_t n, size_t room) { return memcpy(to, from, n); }
void *__memmove_chk(void *to, const void *from, size_t n, size_t room) { return memmove(to, from, n); }
void *__memset_chk(void *to, int c, size_t n, size_t room) { return memset(to, c, n); }
char *__strcpy_chk(char *to, const char *from, size_t room) { return strcpy(to, from); }
char *__strncpy_chk(char *to, const char *from, size_t n, size_t room) { return strncpy(to, from, n); }
char *__strcat_chk(char *to, const char *from, size_t room) { return strcat(to, from); }
char *__strncat_chk(char *to, const char *from, size_t n, size_t room) { return strncat(to, from, n); }
int __sprintf_chk(char *to, int flags, size_t room, const char *format, ...)
{
    va_list args;
    va_start(args, format);
    int ret = vsnprintf(to, room, format, args);
    va_end(args);
    return ret;
}

int __darwin_check_fd_set_overflow(int fd, const void *set, int unlimited) { return fd >= 0 && fd < 1024; }
int __fpclassifyd(double x) { return x != x ? 1 : x - x != 0 ? 2 : x == 0 ? 3 : fabs(x) < 0x1p-1022 ? 5 : 4; }
int h_errno;

/* ---- small ones ------------------------------------------------------------------------------- */

char *nl_langinfo(int item) { return item == 0 ? "UTF-8" : ""; } /* 0 = CODESET */
int pthread_attr_getdetachstate(const pthread_attr_t *attr, int *state)
{
    *state = 1; /* joinable */
    return 0;
}
int pthread_getname_np(pthread_t thread, char *name, size_t room)
{
    if (room)
        *name = 0;
    return 0;
}
int _dyld_shared_cache_contains_path(const char *path) { return 0; }
int pthread_kill(pthread_t thread, int number) { return 0; }
int utimensat(int folder, const char *path, const struct timespec *t, int flags)
{
    struct timeval both[2] = { { t[0].tv_sec, t[0].tv_nsec / 1000 }, { t[1].tv_sec, t[1].tv_nsec / 1000 } };
    return utimes(path, both);
}

/* rbx rbp r12 r13 r14 r15 rsp rip */
__attribute__((naked, returns_twice)) int setjmp(void *buffer)
{
    __asm("movq %rbx, (%rdi)\n movq %rbp, 8(%rdi)\n movq %r12, 16(%rdi)\n movq %r13, 24(%rdi)\n"
          "movq %r14, 32(%rdi)\n movq %r15, 40(%rdi)\n leaq 8(%rsp), %rax\n movq %rax, 48(%rdi)\n"
          "movq (%rsp), %rax\n movq %rax, 56(%rdi)\n xorl %eax, %eax\n retq");
}
__attribute__((naked, noreturn)) void longjmp(void *buffer, int value)
{
    __asm("movl %esi, %eax\n testl %eax, %eax\n jne 1f\n incl %eax\n1:\n movq (%rdi), %rbx\n"
          "movq 8(%rdi), %rbp\n movq 16(%rdi), %r12\n movq 24(%rdi), %r13\n movq 32(%rdi), %r14\n"
          "movq 40(%rdi), %r15\n movq 48(%rdi), %rsp\n jmpq *56(%rdi)");
}
#endif
