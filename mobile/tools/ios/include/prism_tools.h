/*
 * ffmpeg, ffprobe and yt-dlp as functions of an iPhone app, which may not start programs.
 */
#ifndef PRISM_TOOLS_H
#define PRISM_TOOLS_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/** Gets what a tool prints: stream 1 is its output, 2 its errors. Calls of one run never
 * overlap, but they come from different threads. */
typedef void (*prism_write_fn)(void *ctx, int stream, const char *bytes, size_t len);

/**
 * Remembers where the Python files are and where yt-dlp may keep its cache. Cheap: Python
 * starts with the first run of yt-dlp. Safe to call again. Returns 0, or -1 when a folder is
 * missing.
 *
 * bundle_dir is the app's resources folder, or the folder "python" in it.
 */
int prism_tools_init(const char *bundle_dir, const char *cache_dir);

/**
 * Runs a tool and returns its exit code. May be called from any thread, several at a time.
 *
 * tool    "ffmpeg", "ffprobe" or "yt-dlp"
 * argv    the arguments without the program name
 * cancel  may be NULL; when it stops being zero, the run ends within half a second with 255
 *
 * write is never called after the function has returned. The first run makes the app ignore
 * SIGPIPE if the app has left that as it was: a closed connection would end the app otherwise.
 */
int prism_tool_run(const char *tool, int argc, const char *const *argv, prism_write_fn write,
                   void *ctx, const volatile int *cancel);

/** Starts Python and loads yt-dlp in the background, so the first video opens faster. */
void prism_tools_warm(void);

#ifdef __cplusplus
}
#endif

#endif /* PRISM_TOOLS_H */
