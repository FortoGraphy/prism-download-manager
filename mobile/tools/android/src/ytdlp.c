// libytdlp.so: a program (not a library, whatever Android wants it to be called) that starts the
// Python next to it and runs yt-dlp. Everything Python reads lies in the same folder, the app's
// native library folder, and nothing is ever written there. See prism_ytdlp.py for the rest.
#include <Python.h>

#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static void check(PyStatus s) {
  if (PyStatus_Exception(s)) Py_ExitStatusException(s);
}

static void add_path(PyConfig *c, const char *dir, const char *file) {
  char path[PATH_MAX];
  snprintf(path, sizeof path, "%s/%s", dir, file);
  wchar_t *wide = Py_DecodeLocale(path, NULL);
  if (!wide) check(PyStatus_NoMemory());
  check(PyWideStringList_Append(&c->module_search_paths, wide));
  PyMem_RawFree(wide);
}

int main(int argc, char **argv) {
  // The real place, also when started through a link such as `bin/yt-dlp`.
  char exe[PATH_MAX], dir[PATH_MAX];
  ssize_t n = readlink("/proc/self/exe", exe, sizeof exe - 1);
  if (n <= 0) {
    perror("yt-dlp: /proc/self/exe");
    return 1;
  }
  exe[n] = 0;
  memcpy(dir, exe, n + 1);
  char *slash = strrchr(dir, '/');
  if (slash) *slash = 0;

  PyPreConfig pre;
  PyPreConfig_InitIsolatedConfig(&pre);
  pre.utf8_mode = 1;
  check(Py_PreInitialize(&pre));

  PyConfig c;
  PyConfig_InitIsolatedConfig(&c);
  c.site_import = 0;
  c.write_bytecode = 0;
  c.install_signal_handlers = 1;
  c.module_search_paths_set = 1;
  add_path(&c, dir, "libpystd.so");
  add_path(&c, dir, "libpyapp.so");
  // sys.executable: Python then knows it isn't inside an app and leaves stdout alone.
  check(PyConfig_SetBytesString(&c, &c.program_name, exe));
  check(PyConfig_SetBytesString(&c, &c.executable, exe));
  check(PyConfig_SetBytesString(&c, &c.base_executable, exe));
  check(PyConfig_SetBytesString(&c, &c.prefix, dir));
  check(PyConfig_SetBytesString(&c, &c.base_prefix, dir));
  check(PyConfig_SetBytesString(&c, &c.exec_prefix, dir));
  check(PyConfig_SetBytesString(&c, &c.base_exec_prefix, dir));
  check(PyConfig_SetBytesArgv(&c, argc, argv));
  check(PyConfig_SetString(&c, &c.run_command, L"import prism_ytdlp; prism_ytdlp.main()"));
  check(Py_InitializeFromConfig(&c));
  PyConfig_Clear(&c);
  return Py_RunMain();
}
