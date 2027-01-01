/* What the parts of PrismTools know about a run of a tool. */
#ifndef PRISM_RUNS_H
#define PRISM_RUNS_H

#include <pthread.h>
#include <stdatomic.h>

#include "prism_tools.h"

typedef struct PrismRun PrismRun;

/** pthread_create() for a thread that belongs to the run of the one that starts it. */
int prism_pthread_create(pthread_t *thread, const pthread_attr_t *attr, void *(*work)(void *),
                         void *arg);

/** The exit code of a run that was cancelled. */
#define PRISM_CANCELLED 255

/** Whether a flag that another thread sets says stop. There may be none. */
static inline int is_set(const volatile int *flag)
{
    return flag && __atomic_load_n(flag, __ATOMIC_RELAXED);
}

/** Hands bytes to the caller of the run; does nothing when the caller has gone. */
void prism_run_write(PrismRun *run, int stream, const char *bytes, size_t len);
int prism_run_stopped(PrismRun *run);
/** Whether the run that this thread belongs to was told to stop. */
int prism_stopped(void);
/** The flag prism_run_stopped() reads, for a tool started by this run. */
const volatile int *prism_run_stop_flag(PrismRun *run);
/** Keeps a run's memory while something still points to it. */
void prism_run_keep(PrismRun *run);
void prism_run_release(PrismRun *run);
/** prism_tool_run() for a run that starts another tool: stops with either flag. */
int prism_run_nested(const char *tool, int argc, const char *const *argv, prism_write_fn write,
                     void *ctx, const volatile int *cancel, const volatile int *parent);
int prism_run_argc(PrismRun *run);
const char *const *prism_run_argv(PrismRun *run);

/** Python, see python_host.c. The run's own thread calls prism_python_run(). */
int prism_python_init(const char *bundle_dir, const char *cache_dir);
int prism_python_run(PrismRun *run);
/** Tells a running yt-dlp to stop. Called by another thread, never waits. */
void prism_python_stop(PrismRun *run);
void prism_python_warm(void);

#endif
