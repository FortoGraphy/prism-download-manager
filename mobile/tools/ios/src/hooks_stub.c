/* Lets FFmpeg's configure link small test programs with our libraries. The real ones: runs.c. */
#include <pthread.h>
#include <stdlib.h>

int prism_pthread_create(pthread_t *thread, const pthread_attr_t *attr, void *(*work)(void *),
                         void *arg)
{
    return pthread_create(thread, attr, work, arg);
}

_Noreturn void prism_abort(void)
{
    abort();
}

_Noreturn void prism_exit(int code)
{
    exit(code);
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
