/*
 * js.h with QuickJS-ng. It is an interpreter, so it needs nothing an iPhone app may not do.
 *
 * JavaScriptCore without its JIT, all that an app gets of it, was up to twice as fast with the
 * player of December 2026 (some 10 seconds here), but has no public way to stop a script. The
 * result is kept (see prism_ytdlp.py), and then a video needs half a second with either.
 */
#include "js.h"

#include <pthread.h>
#include <stdlib.h>
#include <string.h>

#include "quickjs.h"
#include "runs.h"

/* The solver parses a script of some megabytes with a recursive parser. */
#define STACK_SIZE  (32u << 20)
#define STACK_LIMIT (30u << 20)
#define HEAP_LIMIT  (640u << 20) /* it needs 240 MB */

typedef struct Script {
    const char *code;
    size_t len;
    const volatile int *cancel;
    char *out;
    size_t out_len, out_size;
    int failed;
} Script;

static void add(Script *s, const char *bytes, size_t len)
{
    if (s->out_len + len + 1 > s->out_size) {
        size_t size = (s->out_len + len + 1) * 2;
        char *more = realloc(s->out, size);
        if (!more) {
            s->failed = 1;
            return;
        }
        s->out = more;
        s->out_size = size;
    }
    memcpy(s->out + s->out_len, bytes, len);
    s->out_len += len;
    s->out[s->out_len] = 0;
}

static void add_value(JSContext *ctx, Script *s, JSValueConst value)
{
    size_t len;
    const char *text = JS_ToCStringLen(ctx, &len, value);
    if (text)
        add(s, text, len);
    JS_FreeCString(ctx, text);
}

static JSValue console_log(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv)
{
    Script *s = JS_GetContextOpaque(ctx);
    for (int i = 0; i < argc; i++) {
        if (i)
            add(s, " ", 1);
        add_value(ctx, s, argv[i]);
    }
    add(s, "\n", 1);
    return JS_UNDEFINED;
}

static int interrupted(JSContext *ctx, void *opaque)
{
    Script *s = opaque;
    return is_set(s->cancel);
}

static void *work(void *arg)
{
    Script *s = arg;
    JSRuntime *rt = JS_NewRuntime();
    JSContext *ctx = rt ? JS_NewContext(rt) : NULL;
    if (!ctx) {
        if (rt)
            JS_FreeRuntime(rt);
        s->failed = 1;
        return NULL;
    }
    JS_SetMaxStackSize(rt, STACK_LIMIT);
    JS_UpdateStackTop(rt);
    JS_SetMemoryLimit(rt, HEAP_LIMIT);
    JS_SetInterruptHandler(rt, interrupted, s);
    JS_SetContextOpaque(ctx, s);

    JSValue global = JS_GetGlobalObject(ctx), console = JS_NewObject(ctx);
    JS_SetPropertyStr(ctx, console, "log", JS_NewCFunction(ctx, console_log, "log", 1));
    JS_SetPropertyStr(ctx, global, "console", console);
    JS_FreeValue(ctx, global);

    JSValue result = JS_Eval(ctx, s->code, s->len, "<solver>", JS_EVAL_TYPE_GLOBAL);
    JSContext *of;
    while (!JS_IsException(result) && JS_ExecutePendingJob(rt, &of) > 0)
        ;
    if (JS_IsException(result)) {
        JSValue error = JS_GetException(ctx);
        s->out_len = 0;
        add_value(ctx, s, error);
        if (JS_IsError(error)) {
            JSValue stack = JS_GetPropertyStr(ctx, error, "stack");
            if (!JS_IsUndefined(stack)) {
                add(s, "\n", 1);
                add_value(ctx, s, stack);
            }
            JS_FreeValue(ctx, stack);
        }
        JS_FreeValue(ctx, error);
        s->failed = 1;
    }
    JS_FreeValue(ctx, result);
    JS_FreeContext(ctx);
    JS_FreeRuntime(rt);
    return NULL;
}

char *prism_js_run(const char *code, size_t len, const volatile int *cancel, int *failed,
                   size_t *out_len)
{
    Script s = { .code = code, .len = len, .cancel = cancel };
    pthread_t thread;
    pthread_attr_t attr;
    int ret;

    add(&s, "", 0);
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, STACK_SIZE);
    /* Of the run, so that a broken promise inside the engine ends the run and not the app. */
    ret = prism_pthread_create(&thread, &attr, work, &s);
    pthread_attr_destroy(&attr);
    if (ret) {
        s.failed = 1;
        add(&s, "no thread", 9);
    } else {
        pthread_join(thread, NULL);
    }
    *failed = s.failed;
    *out_len = s.out_len;
    return s.out;
}
