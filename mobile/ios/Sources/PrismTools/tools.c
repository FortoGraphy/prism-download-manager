#include "PrismTools.h"
#include <CoreFoundation/CoreFoundation.h>
#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>

static struct {
  int (*init)(const char *, const char *);
  int (*run)(const char *, int, const char *const *, prism_write_fn, void *, const volatile int *);
  void (*warm)(void);
  int started;
  char error[512];
} tools;

static pthread_once_t loaded = PTHREAD_ONCE_INIT;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static char bundle[1024], cache[1024];

static int library(char *out, size_t size) {
  CFURLRef url = CFBundleCopyPrivateFrameworksURL(CFBundleGetMainBundle());
  if (!url) return 0;
  char folder[1024];
  Boolean ok = CFURLGetFileSystemRepresentation(url, true, (UInt8 *)folder, sizeof folder);
  CFRelease(url);
  return ok && snprintf(out, size, "%s/PrismTools.framework/PrismTools", folder) < (int)size;
}

static void load(void) {
  char path[1200];
  void *lib = library(path, sizeof path) ? dlopen(path, RTLD_NOW | RTLD_LOCAL) : NULL;
  if (!lib) {
    const char *why = dlerror();
    snprintf(tools.error, sizeof tools.error, "The video tools are not in this build. %s\n", why ? why : "");
    return;
  }
  *(void **)&tools.init = dlsym(lib, "prism_tools_init");
  *(void **)&tools.run = dlsym(lib, "prism_tool_run");
  *(void **)&tools.warm = dlsym(lib, "prism_tools_warm");
  if (!tools.init || !tools.run) {
    snprintf(tools.error, sizeof tools.error, "The video tools are damaged.\n");
    tools.run = NULL;
  }
}

/// Loads the library and tells it where its files are, both once. 0 when it can be used.
static int ready(void) {
  pthread_once(&loaded, load);
  if (!tools.run) return -1;
  pthread_mutex_lock(&lock);
  if (!tools.started) {
    if (tools.init(bundle, cache) == 0) tools.started = 1;
    else snprintf(tools.error, sizeof tools.error, "The files of the video tools are missing.\n");
  }
  int code = tools.started ? 0 : -1;
  pthread_mutex_unlock(&lock);
  return code;
}

int prism_tools_present(void) {
  char path[1200];
  struct stat s;
  return library(path, sizeof path) && stat(path, &s) == 0;
}

int prism_tools_init(const char *bundle_dir, const char *cache_dir) {
  pthread_mutex_lock(&lock);
  strlcpy(bundle, bundle_dir ? bundle_dir : "", sizeof bundle);
  strlcpy(cache, cache_dir ? cache_dir : "", sizeof cache);
  pthread_mutex_unlock(&lock);
  return prism_tools_present() ? 0 : -1;
}

/// Python, yt-dlp and a page's script take up to 300 MB. Past its limit iOS ends the whole app without
/// a word; so the one download fails instead. 0: there is no limit, or nobody knows it.
static int short_of_memory(const char *tool) {
  static size_t (*left)(void);
  if (!left) left = (size_t (*)(void))dlsym(RTLD_DEFAULT, "os_proc_available_memory");
  size_t bytes = left ? left() : 0;
  return bytes > 0 && bytes < (size_t)200 << 20 && strcmp(tool, "yt-dlp") == 0;
}

int prism_tool_run(const char *tool, int argc, const char *const *argv, prism_write_fn write,
                   void *ctx, const volatile int *cancel) {
  if (short_of_memory(tool)) {
    static const char text[] = "ERROR: out of memory: other parts of Prism need it now\n";
    if (write) write(ctx, 2, text, sizeof text - 1);
    return 1;
  }
  if (ready() != 0) {
    if (write) write(ctx, 2, tools.error, strlen(tools.error));
    return 127;
  }
  return tools.run(tool, argc, argv, write, ctx, cancel);
}

void prism_tools_warm(void) {
  if (ready() == 0 && tools.warm) tools.warm();
}
