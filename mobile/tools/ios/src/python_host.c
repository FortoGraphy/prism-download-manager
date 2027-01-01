/*
 * Python and yt-dlp inside the app.
 *
 * One thread starts Python and stays for its whole life: Python calls the thread it was started
 * on the main one. Later it only does what other threads ask for: load yt-dlp ahead of time,
 * tell a run to stop, tidy up. Every run has its own thread and its own Python context
 * (prism_ytdlp.py), so runs don't see each other.
 */
#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include <pthread.h>
#include <sys/stat.h>
#ifdef __APPLE__
#include <sys/sysctl.h>
#endif

#include "js.h"
#include "runs.h"

#define RUN_CAPSULE "prism.run"
#define HOST_STACK  (16u << 20)

/* ---- the module _prism, for prism_ytdlp.py ------------------------------------------------ */

static PyObject *Script_Error;

static PrismRun *run_of(PyObject *capsule)
{
    return PyCapsule_GetPointer(capsule, RUN_CAPSULE);
}

static void capsule_free(PyObject *capsule)
{
    prism_run_release(PyCapsule_GetPointer(capsule, RUN_CAPSULE));
}

static PyObject *capsule_new(PrismRun *run)
{
    prism_run_keep(run);
    PyObject *capsule = PyCapsule_New(run, RUN_CAPSULE, capsule_free);
    if (!capsule)
        prism_run_release(run);
    return capsule;
}

static PyObject *p_write(PyObject *self, PyObject *args)
{
    PyObject *capsule;
    int stream;
    Py_buffer data;
    if (!PyArg_ParseTuple(args, "Oiy*", &capsule, &stream, &data))
        return NULL;
    PrismRun *run = run_of(capsule);
    if (run) {
        Py_BEGIN_ALLOW_THREADS
        prism_run_write(run, stream, data.buf, data.len);
        Py_END_ALLOW_THREADS
    }
    PyBuffer_Release(&data);
    if (!run)
        return NULL;
    Py_RETURN_NONE;
}

static PyObject *p_stopped(PyObject *self, PyObject *capsule)
{
    PrismRun *run = run_of(capsule);
    return run ? PyBool_FromLong(prism_run_stopped(run)) : NULL;
}

typedef struct Output {
    PrismRun *run;
    int keep;   /* bit 1: output, bit 2: errors, for the caller; else they go to the run */
    char *bytes[3];
    size_t len[3], size[3];
} Output;

static void collect(void *ctx, int stream, const char *bytes, size_t len)
{
    Output *o = ctx;
    if (!(o->keep & stream)) {
        prism_run_write(o->run, stream, bytes, len);
        return;
    }
    if (o->len[stream] + len > o->size[stream]) {
        size_t size = (o->len[stream] + len) * 2 + 4096;
        char *more = realloc(o->bytes[stream], size);
        if (!more)
            return;
        o->bytes[stream] = more;
        o->size[stream] = size;
    }
    memcpy(o->bytes[stream] + o->len[stream], bytes, len);
    o->len[stream] += len;
}

/* tool(run, name, arguments, keep, stop) -> (code, output, errors); stop is a bytearray(4) */
static PyObject *p_tool(PyObject *self, PyObject *args)
{
    PyObject *capsule, *list, *result = NULL;
    const char *name;
    int keep, code;
    Py_buffer stop;
    if (!PyArg_ParseTuple(args, "OsO!iw*", &capsule, &name, &PyList_Type, &list, &keep, &stop))
        return NULL;
    PrismRun *run = run_of(capsule);
    Py_ssize_t argc = PyList_GET_SIZE(list);
    char **argv = calloc(argc + 1, sizeof(char *));
    Output o = { .run = run, .keep = keep };
    if (!run || !argv || stop.len < (Py_ssize_t)sizeof(int)) {
        if (!PyErr_Occurred())
            PyErr_SetString(PyExc_ValueError, "tool() needs a run and a stop flag");
        goto end;
    }
    for (Py_ssize_t i = 0; i < argc; i++) {
        const char *text = PyUnicode_AsUTF8(PyList_GET_ITEM(list, i));
        if (!text)
            goto end;
        if (!(argv[i] = strdup(text))) {
            PyErr_NoMemory();
            goto end;
        }
    }
    Py_BEGIN_ALLOW_THREADS
    code = prism_run_nested(name, (int)argc, (const char *const *)argv, collect, &o, stop.buf,
                            prism_run_stop_flag(run));
    Py_END_ALLOW_THREADS
    result = Py_BuildValue("iy#y#", code, o.bytes[1] ? o.bytes[1] : "", (Py_ssize_t)o.len[1],
                           o.bytes[2] ? o.bytes[2] : "", (Py_ssize_t)o.len[2]);
end:
    for (Py_ssize_t i = 0; argv && i < argc; i++)
        free(argv[i]);
    free(argv);
    free(o.bytes[1]);
    free(o.bytes[2]);
    PyBuffer_Release(&stop);
    return result;
}

static PyObject *p_js(PyObject *self, PyObject *args)
{
    PyObject *capsule;
    const char *code;
    Py_ssize_t len;
    if (!PyArg_ParseTuple(args, "Os#", &capsule, &code, &len))
        return NULL;
    PrismRun *run = run_of(capsule);
    if (!run)
        return NULL;
    char *out;
    int failed;
    size_t out_len;
    Py_BEGIN_ALLOW_THREADS
    out = prism_js_run(code, len, prism_run_stop_flag(run), &failed, &out_len);
    Py_END_ALLOW_THREADS
    if (!out)
        return PyErr_NoMemory();
    PyObject *text = PyUnicode_DecodeUTF8(out, out_len, "replace");
    free(out);
    if (text && failed) {
        PyErr_SetObject(Script_Error, text);
        Py_CLEAR(text);
    }
    return text;
}

/* pycryptodomex loads its C code by the names of the functions (crypto() in build.sh). */
typedef struct Symbol {
    const char *name;
    void *at;
} Symbol;
extern const Symbol prism_crypto_symbols[];
/* What it uses of Python itself. ctypes.pythonapi finds only what the app was linked to, and the
 * app opens this library with dlopen(). */
static const Symbol python_symbols[] = {
    { "PyObject_GetBuffer", (void *)PyObject_GetBuffer },
    { "PyBuffer_Release", (void *)PyBuffer_Release },
    { NULL, NULL },
};

static PyObject *p_symbol(PyObject *self, PyObject *arg)
{
    const char *name = PyUnicode_AsUTF8(arg);
    if (!name)
        return NULL;
    const Symbol *const tables[] = { prism_crypto_symbols, python_symbols };
    for (size_t i = 0; i < sizeof(tables) / sizeof(*tables); i++)
        for (const Symbol *s = tables[i]; s->name; s++)
            if (!strcmp(s->name, name))
                return PyLong_FromVoidPtr(s->at);
    Py_RETURN_NONE;
}

/* The version of iOS, or an empty text. */
static PyObject *p_version(PyObject *self, PyObject *unused)
{
    char text[64] = "";
#ifdef __APPLE__
    size_t size = sizeof(text) - 1;
    if (sysctlbyname("kern.osproductversion", text, &size, NULL, 0))
        text[0] = 0;
#endif
    return PyUnicode_DecodeUTF8(text, strlen(text), "replace");
}

static PyMethodDef methods[] = {
    { "write", p_write, METH_VARARGS, NULL },
    { "stopped", p_stopped, METH_O, NULL },
    { "tool", p_tool, METH_VARARGS, NULL },
    { "js", p_js, METH_VARARGS, NULL },
    { "symbol", p_symbol, METH_O, NULL },
    { "version", p_version, METH_NOARGS, NULL },
    { NULL, NULL, 0, NULL },
};

static struct PyModuleDef module = {
    PyModuleDef_HEAD_INIT, .m_name = "_prism", .m_size = -1, .m_methods = methods,
};

static PyObject *init_module(void)
{
    PyObject *m = PyModule_Create(&module);
    if (!m)
        return NULL;
    Script_Error = PyErr_NewException("_prism.ScriptError", PyExc_RuntimeError, NULL);
    if (PyModule_AddObjectRef(m, "ScriptError", Script_Error) < 0)
        Py_CLEAR(m);
    return m;
}

extern PyObject *PyInit__brotli(void);

/* ---- the thread of Python --------------------------------------------------------------------- */

typedef struct Job {
    struct Job *next;
    const char *call; /* a function of prism_ytdlp */
    PrismRun *run;
} Job;

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static enum { OFF, STARTING, READY, BROKEN } state;
static char *folder, *cache;
static char problem[512];
static Job *jobs, **last_job = &jobs;
static PyObject *runner;

static int add_path(PyConfig *config, const char *name)
{
    char path[4096];
    PyStatus status;
    snprintf(path, sizeof(path), "%s/%s", folder, name);
    wchar_t *wide = Py_DecodeLocale(path, NULL);
    if (!wide)
        return -1;
    status = PyWideStringList_Append(&config->module_search_paths, wide);
    PyMem_RawFree(wide);
    return PyStatus_Exception(status) ? -1 : 0;
}

/* Says what the current exception is, for the log of the run that meets it. */
static void note_problem(const char *when)
{
    PyObject *error = PyErr_GetRaisedException();
    PyObject *text = error ? PyObject_Repr(error) : NULL;
    const char *utf8 = text ? PyUnicode_AsUTF8(text) : NULL;
    snprintf(problem, sizeof(problem), "%s: %s", when, utf8 ? utf8 : "unknown error");
    Py_XDECREF(text);
    Py_XDECREF(error);
    PyErr_Clear();
}

static int start_python(void)
{
    PyPreConfig pre;
    PyConfig config;
    PyStatus status;

    PyPreConfig_InitIsolatedConfig(&pre);
    pre.utf8_mode = 1;
    status = Py_PreInitialize(&pre);
    if (PyStatus_Exception(status))
        goto failed;
    if (PyImport_AppendInittab("_prism", init_module) < 0 ||
        PyImport_AppendInittab("_brotli", PyInit__brotli) < 0) {
        snprintf(problem, sizeof(problem), "Python could not start: no memory");
        return -1;
    }

    PyConfig_InitIsolatedConfig(&config);
    config.site_import = 0;
    config.write_bytecode = 0;
    config.install_signal_handlers = 0;
    config.pathconfig_warnings = 0;
    config.configure_c_stdio = 0;
    config.thread_inherit_context = 1; /* a thread belongs to the run that started it */
#ifdef __APPLE__
    config.use_system_logger = 0;
#endif
    config.module_search_paths_set = 1;
    if (add_path(&config, "stdlib.zip") < 0 || add_path(&config, "app.zip") < 0) {
        snprintf(problem, sizeof(problem), "Python could not start: a bad path");
        PyConfig_Clear(&config);
        return -1;
    }
    status = PyConfig_SetString(&config, &config.program_name, L"yt-dlp");
    if (!PyStatus_Exception(status))
        status = PyConfig_SetString(&config, &config.executable, L"yt-dlp");
    if (!PyStatus_Exception(status))
        status = Py_InitializeFromConfig(&config);
    PyConfig_Clear(&config);
    if (PyStatus_Exception(status))
        goto failed;

    runner = PyImport_ImportModule("prism_ytdlp");
    PyObject *done = runner ? PyObject_CallMethod(runner, "set_up", "ss", folder, cache) : NULL;
    if (!done) {
        note_problem("yt-dlp could not start");
        PyEval_SaveThread();
        return -1;
    }
    Py_DECREF(done);
    return 0;
failed:
    snprintf(problem, sizeof(problem), "Python could not start: %s",
             status.err_msg ? status.err_msg : "unknown error");
    return -1;
}

/* C code of Python that works for long asks here (patches/python-*.patch). */
static int still_wanted(void)
{
    if (!prism_stopped())
        return 0;
    PyErr_SetNone(PyExc_KeyboardInterrupt);
    return -1;
}

static void *host(void *unused)
{
    PrismPython_Check = still_wanted;
    int broken = start_python() < 0;
    if (!broken)
        PyEval_SaveThread();
    pthread_mutex_lock(&lock);
    state = broken ? BROKEN : READY;
    pthread_cond_broadcast(&changed);
    while (!broken) {
        while (!jobs)
            pthread_cond_wait(&changed, &lock);
        Job *job = jobs;
        jobs = job->next;
        if (!jobs)
            last_job = &jobs;
        pthread_mutex_unlock(&lock);

        PyGILState_STATE gil = PyGILState_Ensure();
        PyObject *capsule = job->run ? capsule_new(job->run) : NULL;
        PyObject *result = capsule ? PyObject_CallMethod(runner, job->call, "O", capsule)
                                   : PyObject_CallMethod(runner, job->call, NULL);
        Py_XDECREF(capsule);
        Py_XDECREF(result);
        PyErr_Clear();
        PyGILState_Release(gil);

        if (job->run)
            prism_run_release(job->run);
        free(job);
        pthread_mutex_lock(&lock);
    }
    pthread_mutex_unlock(&lock);
    return NULL;
}

/* Asks the thread of Python to do something. With the lock held. */
static void ask(const char *call, PrismRun *run)
{
    Job *job = calloc(1, sizeof(*job));
    if (!job)
        return;
    job->call = call;
    if ((job->run = run))
        prism_run_keep(run);
    *last_job = job;
    last_job = &job->next;
    pthread_cond_broadcast(&changed);
}

/* Starts the thread when there is none yet; it imports yt-dlp first. With the lock held. */
static void start_host(void)
{
    pthread_t thread;
    pthread_attr_t attr;
    if (state != OFF)
        return;
    if (!folder) {
        snprintf(problem, sizeof(problem), "prism_tools_init() was not called");
        return;
    }
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, HOST_STACK);
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    if (!pthread_create(&thread, &attr, host, NULL)) {
        state = STARTING;
        ask("load", NULL);
    } else {
        snprintf(problem, sizeof(problem), "Python could not start: no thread");
    }
    pthread_attr_destroy(&attr);
}

/* ---- for runs.c ---------------------------------------------------------------------------------- */

static char *find_folder(const char *base)
{
    static const char *const places[] = { "", "/python", "/Resources/python" };
    char path[4096];
    struct stat st;
    for (size_t i = 0; i < sizeof(places) / sizeof(*places); i++) {
        snprintf(path, sizeof(path), "%s%s/stdlib.zip", base, places[i]);
        if (stat(path, &st) == 0) {
            *strrchr(path, '/') = 0;
            return strdup(path);
        }
    }
    return NULL;
}

int prism_python_init(const char *bundle_dir, const char *cache_dir)
{
    int ret = -1;
    pthread_mutex_lock(&lock);
    if (folder) {
        ret = 0; /* called again: the first call counts */
    } else if (bundle_dir && cache_dir && (folder = find_folder(bundle_dir))) {
        cache = strdup(cache_dir);
        ret = 0;
    }
    pthread_mutex_unlock(&lock);
    return ret;
}

void prism_python_warm(void)
{
    pthread_mutex_lock(&lock);
    start_host();
    pthread_mutex_unlock(&lock);
}

void prism_python_stop(PrismRun *run)
{
    pthread_mutex_lock(&lock);
    if (state == READY)
        ask("stop", run);
    pthread_mutex_unlock(&lock);
}

int prism_python_run(PrismRun *run)
{
    int ready, code = 1;

    pthread_mutex_lock(&lock);
    start_host();
    while (state == STARTING)
        pthread_cond_wait(&changed, &lock);
    ready = state == READY;
    pthread_mutex_unlock(&lock);
    if (!ready) {
        prism_run_write(run, 2, "ERROR: ", 7);
        prism_run_write(run, 2, problem, strlen(problem));
        prism_run_write(run, 2, "\n", 1);
        return 1;
    }

    PyGILState_STATE gil = PyGILState_Ensure();
    int argc = prism_run_argc(run);
    const char *const *argv = prism_run_argv(run);
    PyObject *capsule = capsule_new(run), *args = PyList_New(argc), *result = NULL;
    for (int i = 0; args && i < argc; i++)
        PyList_SET_ITEM(args, i, PyUnicode_DecodeUTF8(argv[i], strlen(argv[i]), "surrogateescape"));
    if (capsule && args && !PyErr_Occurred())
        result = PyObject_CallMethod(runner, "main", "OO", capsule, args);
    if (result)
        code = (int)PyLong_AsLong(result);
    PyErr_Clear();
    Py_XDECREF(result);
    Py_XDECREF(args);
    Py_XDECREF(capsule);
    PyGILState_Release(gil);

    pthread_mutex_lock(&lock);
    ask("tidy", NULL);
    pthread_mutex_unlock(&lock);
    return prism_run_stopped(run) ? PRISM_CANCELLED : code & 0xff;
}
