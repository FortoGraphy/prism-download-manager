// ffmpeg, ffprobe and yt-dlp for the core. The code is in Frameworks/PrismTools.framework
// (mobile/tools/ios) and loads when it is first needed, so the app starts without waiting for it.
#pragma once
#include <stddef.h>

typedef void (*prism_write_fn)(void *ctx, int stream, const char *bytes, size_t len);

int prism_tools_init(const char *bundle_dir, const char *cache_dir);
int prism_tool_run(const char *tool, int argc, const char *const *argv, prism_write_fn write,
                   void *ctx, const volatile int *cancel);

/// Loads yt-dlp in the background, so the first video opens faster.
void prism_tools_warm(void);

/// 1 when the app was built with the tools.
int prism_tools_present(void);
