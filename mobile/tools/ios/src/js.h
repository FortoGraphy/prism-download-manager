/* A JavaScript engine for the scripts YouTube's player needs (yt-dlp's challenge solver). */
#ifndef PRISM_JS_H
#define PRISM_JS_H

#include <stddef.h>

/**
 * Runs a script and gives back what it printed with console.log(), malloc()ed. When the script
 * fails, *failed is set and the text is its error. NULL when there is no memory.
 *
 * The script sees plain JavaScript only: no files, no network, no timers. It ends early when
 * *cancel stops being zero.
 */
char *prism_js_run(const char *code, size_t len, const volatile int *cancel, int *failed,
                   size_t *out_len);

#endif
