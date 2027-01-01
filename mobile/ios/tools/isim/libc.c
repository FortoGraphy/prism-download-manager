// System functions the Rust core uses and isim (0.33) doesn't have. Only for the simulator build
// made by sim.py; a phone has the real ones. isim runs programs directly on Linux with Linux's
// file descriptors, so these ask its kernel and translate the answer to Darwin's structures.
#include <CoreFoundation/CoreFoundation.h>
#include <copyfile.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <malloc/malloc.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>
#include <sys/attr.h>
#include <sys/event.h>
#include <sys/mount.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <unistd.h>
#include <utime.h>

static long linux_call(long n, long a, long b, long c, long d, long e, long f) {
  long r;
  register long r10 __asm__("r10") = d;
  register long r8 __asm__("r8") = e;
  register long r9 __asm__("r9") = f;
  __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
  return r;
}

// Linux's numbers of errors from 35 on differ from Darwin's.
static const unsigned char codes[] = {
    [11] = EAGAIN, [35] = EDEADLK, [36] = ENAMETOOLONG, [37] = ENOLCK, [38] = ENOSYS, [39] = ENOTEMPTY, [40] = ELOOP,
    [75] = EOVERFLOW, [84] = EILSEQ, [88] = ENOTSOCK, [89] = EDESTADDRREQ, [90] = EMSGSIZE, [91] = EPROTOTYPE,
    [92] = ENOPROTOOPT, [93] = EPROTONOSUPPORT, [95] = ENOTSUP, [97] = EAFNOSUPPORT, [98] = EADDRINUSE,
    [99] = EADDRNOTAVAIL, [100] = ENETDOWN, [101] = ENETUNREACH, [103] = ECONNABORTED, [104] = ECONNRESET,
    [105] = ENOBUFS, [106] = EISCONN, [107] = ENOTCONN, [110] = ETIMEDOUT, [111] = ECONNREFUSED,
    [113] = EHOSTUNREACH, [114] = EALREADY, [115] = EINPROGRESS, [122] = EDQUOT,
};

static long call(long n, long a, long b, long c, long d, long e, long f) {
  long r;
  do r = linux_call(n, a, b, c, d, e, f);
  while (r == -4);
  if (r >= 0 || r < -4095) return r;
  long code = -r;
  errno = code < (long)sizeof codes && codes[code] ? codes[code] : (int)code;
  return -1;
}

// ---- files

ssize_t readv(int fd, const struct iovec *v, int n) { return call(19, fd, (long)v, n, 0, 0, 0); }
ssize_t writev(int fd, const struct iovec *v, int n) { return call(20, fd, (long)v, n, 0, 0, 0); }
ssize_t pwritev(int fd, const struct iovec *v, int n, off_t at) { return call(296, fd, (long)v, n, at, 0, 0); }
int fchmod(int fd, mode_t mode) { return (int)call(91, fd, mode, 0, 0, 0, 0); }

static int folder_fd(int fd) { return fd == AT_FDCWD ? -100 : fd; }
int linkat(int from, const char *a, int to, const char *b, int flag) {
  return (int)call(265, folder_fd(from), (long)a, folder_fd(to), (long)b, flag & AT_SYMLINK_FOLLOW ? 0x400 : 0, 0);
}

int futimes(int fd, const struct timeval *t) {
  long ts[4] = {0, 0x3fffffff, 0, 0x3fffffff};  // UTIME_NOW
  if (t) ts[0] = t[0].tv_sec, ts[1] = t[0].tv_usec * 1000L, ts[2] = t[1].tv_sec, ts[3] = t[1].tv_usec * 1000L;
  return (int)call(280, fd, 0, (long)ts, 0, 0, 0);
}

int utime(const char *path, const struct utimbuf *t) {
  long ts[4] = {0, 0x3fffffff, 0, 0x3fffffff};
  if (t) ts[0] = t->actime, ts[1] = 0, ts[2] = t->modtime, ts[3] = 0;
  return (int)call(280, -100, (long)path, (long)ts, 0, 0, 0);
}

/// Rust sets the times of an open file this way; other attributes don't exist here.
int fsetattrlist(int fd, void *list, void *buffer, size_t size, unsigned int options) {
  (void)options;
  const struct attrlist *l = list;
  const struct timespec *t = buffer;
  const struct timespec *end = (const struct timespec *)((char *)buffer + size);
  long ts[4] = {0, 0x3ffffffe, 0, 0x3ffffffe};  // UTIME_OMIT
  if (l->commonattr & ATTR_CMN_CRTIME && t < end) t++;
  if (l->commonattr & ATTR_CMN_MODTIME && t < end) ts[2] = t->tv_sec, ts[3] = t->tv_nsec, t++;
  if (l->commonattr & ATTR_CMN_ACCTIME && t < end) ts[0] = t->tv_sec, ts[1] = t->tv_nsec;
  return (int)call(280, fd, 0, (long)ts, 0, 0, 0);
}

struct linux_statfs {
  long type, bsize;
  unsigned long blocks, bfree, bavail, files, ffree;
  int fsid[2];
  long namelen, frsize, flags, spare[4];
};

static int fill_statfs(long r, const struct linux_statfs *l, struct statfs *s) {
  if (r < 0) return -1;
  memset(s, 0, sizeof *s);
  s->f_bsize = (uint32_t)l->bsize, s->f_iosize = (int32_t)l->bsize;
  s->f_blocks = l->blocks, s->f_bfree = l->bfree, s->f_bavail = l->bavail, s->f_files = l->files, s->f_ffree = l->ffree;
  strlcpy(s->f_fstypename, "apfs", sizeof s->f_fstypename);
  strlcpy(s->f_mntonname, "/private/var", sizeof s->f_mntonname);
  return 0;
}

int statfs(const char *path, struct statfs *s) {
  struct linux_statfs l;
  return fill_statfs(call(137, (long)path, (long)&l, 0, 0, 0, 0), &l, s);
}

int fstatfs(int fd, struct statfs *s) {
  struct linux_statfs l;
  return fill_statfs(call(138, fd, (long)&l, 0, 0, 0, 0), &l, s);
}

int statvfs(const char *path, struct statvfs *s) {
  struct linux_statfs l;
  if (call(137, (long)path, (long)&l, 0, 0, 0, 0) < 0) return -1;
  memset(s, 0, sizeof *s);
  s->f_bsize = l.bsize, s->f_frsize = l.frsize ? l.frsize : l.bsize, s->f_namemax = l.namelen;
  // Darwin counts blocks in 32 bits.
  while (l.blocks >> 32) l.blocks >>= 1, l.bfree >>= 1, l.bavail >>= 1, s->f_frsize <<= 1;
  s->f_blocks = (fsblkcnt_t)l.blocks, s->f_bfree = (fsblkcnt_t)l.bfree, s->f_bavail = (fsblkcnt_t)l.bavail;
  return 0;
}

int fsctl(const char *path, unsigned long request, void *data, unsigned int options) {
  (void)path, (void)request, (void)data, (void)options;
  errno = ENOTSUP;
  return -1;
}

int fclonefileat(int from, int to, const char *name, uint32_t flags) {
  (void)from, (void)to, (void)name, (void)flags;
  errno = ENOTSUP;
  return -1;
}

struct _copyfile_state { off_t copied; };
copyfile_state_t copyfile_state_alloc(void) { return calloc(1, sizeof(struct _copyfile_state)); }
int copyfile_state_free(copyfile_state_t s) { return free(s), 0; }
int copyfile_state_get(copyfile_state_t s, uint32_t what, void *out) {
  if (what != COPYFILE_STATE_COPIED) return errno = EINVAL, -1;
  *(off_t *)out = s->copied;
  return 0;
}

int fcopyfile(int from, int to, copyfile_state_t s, copyfile_flags_t flags) {
  if (!(flags & COPYFILE_DATA)) return 0;
  char *part = malloc(1 << 20);
  ssize_t n;
  while ((n = read(from, part, 1 << 20)) > 0) {
    for (ssize_t done = 0; done < n;) {
      ssize_t w = write(to, part + done, (size_t)(n - done));
      if (w < 0) return free(part), -1;
      done += w;
    }
    if (s) s->copied += n;
  }
  free(part);
  return n < 0 ? -1 : 0;
}

char *real_path(const char *path, char *out) __asm("_realpath$DARWIN_EXTSN");
char *real_path(const char *path, char *out) {
  char *(*plain)(const char *, char *) = realpath;
  char linked[1040], *r = out ? out : malloc(1024);
  int fd = open(path, O_RDONLY | O_CLOEXEC);
  if (fd < 0) return out ? NULL : (free(r), NULL);
  (void)plain;
  char name[32] = "/proc/self/fd/", digits[12];
  int n = 0, v = fd;
  do digits[n++] = (char)('0' + v % 10);
  while (v /= 10);
  char *p = name + strlen(name);
  while (n) *p++ = digits[--n];
  *p = 0;
  long len = call(89, (long)name, (long)linked, 1023, 0, 0, 0);
  close(fd);
  if (len < 0) return out ? NULL : (free(r), NULL);
  linked[len] = 0;
  strlcpy(r, linked, 1024);
  return r;
}

// ---- sockets

/// Only what the core sends: plain data, with an address or without, no control messages.
ssize_t sendmsg(int fd, const struct msghdr *m, int flags) {
  if (!m->msg_name) return writev(fd, m->msg_iov, m->msg_iovlen);
  size_t size = 0;
  for (int i = 0; i < m->msg_iovlen; i++) size += m->msg_iov[i].iov_len;
  char *all = malloc(size ? size : 1), *p = all;
  for (int i = 0; i < m->msg_iovlen; i++) memcpy(p, m->msg_iov[i].iov_base, m->msg_iov[i].iov_len), p += m->msg_iov[i].iov_len;
  ssize_t r = sendto(fd, all, size, flags, m->msg_name, m->msg_namelen);
  int code = errno;
  free(all);
  errno = code;
  return r;
}

// ---- the event queue: isim knows it only by its first number, Tokio uses a duplicate of it

static int first[4096];  // number of the queue + 1; 0 = not a queue

int kqueue(void) {
  static int (*real)(void);
  if (!real) real = (int (*)(void))dlsym(RTLD_NEXT, "kqueue");
  int fd = real();
  if (fd >= 0 && fd < 4096) first[fd] = fd + 1;
  return fd;
}

int kevent(int fd, const struct kevent *in, int n, struct kevent *out, int m, const struct timespec *t) {
  static int (*real)(int, const struct kevent *, int, struct kevent *, int, const struct timespec *);
  if (!real) *(void **)&real = dlsym(RTLD_NEXT, "kevent");
  if (fd >= 0 && fd < 4096 && first[fd]) fd = first[fd] - 1;
  return real(fd, in, n, out, m, t);
}

int fcntl(int fd, int what, ...) {
  static int (*real)(int, int, ...);
  if (!real) *(void **)&real = dlsym(RTLD_NEXT, "fcntl");
  va_list list;
  va_start(list, what);
  long value = va_arg(list, long);
  va_end(list);
  int r = real(fd, what, value);
  if ((what == F_DUPFD || what == F_DUPFD_CLOEXEC) && r >= 0 && r < 4096 && fd >= 0 && fd < 4096) first[r] = first[fd];
  return r;
}

// ---- processes: an app on a phone can't start any

#define NOT_HERE(name) \
  int name(void) { return ENOSYS; }
NOT_HERE(posix_spawnp)
NOT_HERE(posix_spawn_file_actions_adddup2)
NOT_HERE(posix_spawn_file_actions_destroy)
NOT_HERE(posix_spawn_file_actions_init)
NOT_HERE(posix_spawnattr_destroy)
NOT_HERE(posix_spawnattr_init)
NOT_HERE(posix_spawnattr_setflags)
NOT_HERE(posix_spawnattr_setpgroup)
NOT_HERE(posix_spawnattr_setsigdefault)
#undef NOT_HERE
pid_t waitpid(pid_t pid, int *status, int options) {
  (void)pid, (void)status, (void)options;
  errno = ECHILD;
  return -1;
}
int chroot(const char *path) { return (void)path, errno = EPERM, -1; }
int setgroups(int n, const gid_t *list) { return (void)n, (void)list, errno = EPERM, -1; }
struct group *getgrnam(const char *name) { return (void)name, NULL; }

// ---- the rest

void srandomdev(void) {}
void *_Unwind_GetDataRelBase(void *c) { return (void)c, NULL; }
void *_Unwind_GetTextRelBase(void *c) { return (void)c, NULL; }

// SQLite asks a zone through its table for the size of a block, and isim's table is empty.
static size_t zone_size(malloc_zone_t *z, const void *p) { return (void)z, malloc_size(p); }
static void *zone_malloc(malloc_zone_t *z, size_t n) { return (void)z, malloc(n); }
static void *zone_calloc(malloc_zone_t *z, size_t n, size_t size) { return (void)z, calloc(n, size); }
static void *zone_realloc(malloc_zone_t *z, void *p, size_t n) { return (void)z, realloc(p, n); }
static void zone_free(malloc_zone_t *z, void *p) { (void)z, free(p); }
malloc_zone_t *malloc_default_zone(void) {
  static malloc_zone_t zone;
  zone.size = zone_size, zone.malloc = zone_malloc, zone.calloc = zone_calloc, zone.realloc = zone_realloc, zone.free = zone_free;
  return &zone;
}
malloc_zone_t *malloc_create_zone(vm_size_t start, unsigned flags) { return (void)start, (void)flags, malloc_default_zone(); }
void malloc_set_zone_name(malloc_zone_t *z, const char *name) { (void)z, (void)name; }
void *malloc_zone_realloc(malloc_zone_t *z, void *p, size_t size) { return (void)z, realloc(p, size); }

#undef memcpy
#undef memmove
#undef memset
#undef strlcpy
#undef strlcat
void *__memcpy_chk(void *a, const void *b, size_t n, size_t room) { return n > room ? (abort(), a) : memcpy(a, b, n); }
void *__memmove_chk(void *a, const void *b, size_t n, size_t room) { return n > room ? (abort(), a) : memmove(a, b, n); }
void *__memset_chk(void *a, int c, size_t n, size_t room) { return n > room ? (abort(), a) : memset(a, c, n); }
size_t __strlcpy_chk(char *a, const char *b, size_t n, size_t room) { return n > room ? (abort(), 0) : strlcpy(a, b, n); }
size_t __strlcat_chk(char *a, const char *b, size_t n, size_t room) { return n > room ? (abort(), 0) : strlcat(a, b, n); }

void CFTimeZoneResetSystem(void) {}
OSStatus SecTrustSetOCSPResponse(void *trust, CFTypeRef response) { return (void)trust, (void)response, 0; }

/// UTF-8 and whole strings only, which is how Rust reads them.
CFIndex CFStringGetBytes(CFStringRef s, CFRange range, CFStringEncoding encoding, UInt8 loss, Boolean external, UInt8 *out, CFIndex room, CFIndex *used) {
  (void)encoding, (void)loss, (void)external;
  CFIndex size = CFStringGetMaximumSizeForEncoding(CFStringGetLength(s), kCFStringEncodingUTF8) + 1;
  char *text = malloc((size_t)size);
  CFIndex n = CFStringGetCString(s, text, size, kCFStringEncodingUTF8) ? (CFIndex)strlen(text) : 0;
  if (out) {
    if (n > room) n = room;
    memcpy(out, text, (size_t)n);
  }
  free(text);
  if (used) *used = n;
  return range.length;
}

/// `if #available`: Rust brings its own, which reads the version where isim doesn't have it.
int32_t __isPlatformVersionAtLeast(uint32_t platform, uint32_t major, uint32_t minor, uint32_t patch) {
  (void)platform;
  static uint32_t have[3];
  if (!have[0]) {
    const char *v = getenv("SIMULATOR_RUNTIME_VERSION");
    uint32_t n[3] = {17, 0, 0};
    for (int i = 0; v && *v && i < 3; i++) n[i] = (uint32_t)strtoul(v, (char **)&v, 10), v += *v == '.';
    have[1] = n[1], have[2] = n[2], have[0] = n[0];
  }
  if (have[0] != major) return have[0] > major;
  if (have[1] != minor) return have[1] > minor;
  return have[2] >= patch;
}
int32_t __isOSVersionAtLeast(int32_t major, int32_t minor, int32_t patch) {
  return __isPlatformVersionAtLeast(2, (uint32_t)major, (uint32_t)minor, (uint32_t)patch);
}
