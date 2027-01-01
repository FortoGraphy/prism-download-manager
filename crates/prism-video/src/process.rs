//! Child-process helpers: no console windows on Windows, kill-on-drop, and
//! whole-tree termination (the PyInstaller yt-dlp executable runs a second
//! child process, and yt-dlp itself spawns ffmpeg). On iOS the same calls reach the tools
//! inside the app (see [`prism_engine::toolhost`]).

use std::ffi::OsStr;
use std::path::Path;
use std::process::{ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use prism_engine::toolhost::{InAppRun, is_in_app};
use tokio::io::AsyncRead;
use tokio::process::{Child, Command};

use crate::error::{Result, VideoError};
use crate::tools::Tool;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How many threads a conversion may use; 0: as many as ffmpeg likes.
static RECODE_THREADS: AtomicUsize = AtomicUsize::new(0);

/// For phones: ffmpeg uses at most this many threads when it decodes and encodes, and everything
/// else on the device goes first. By itself it takes every core for minutes, which heats the phone
/// more than anything else Prism does. Putting a video together without recoding stays as it is.
pub fn set_recode_threads(threads: usize) {
    RECODE_THREADS.store(threads, Ordering::Relaxed);
}

/// See [`set_recode_threads`].
pub(crate) fn recode_threads() -> Option<usize> {
    Some(RECODE_THREADS.load(Ordering::Relaxed)).filter(|n| *n > 0)
}

/// A tool about to run: a program, or one inside the app (its last part: behind everything else).
pub(crate) enum ToolCommand {
    Program(Command),
    InApp(std::path::PathBuf, Vec<String>, bool),
}

impl ToolCommand {
    pub fn args<I, S>(&mut self, args: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        match self {
            ToolCommand::Program(cmd) => {
                cmd.args(args);
            }
            ToolCommand::InApp(_, all, _) => all.extend(
                args.into_iter()
                    .map(|a| a.as_ref().to_string_lossy().into_owned()),
            ),
        }
        self
    }

    pub async fn output(&mut self) -> std::io::Result<Output> {
        match self {
            ToolCommand::Program(cmd) => cmd.output().await,
            ToolCommand::InApp(path, args, behind) => {
                let run = InAppRun::start_as(path, std::mem::take(args), *behind)?;
                run.output().await
            }
        }
    }

    /// Everything else on the phone goes first.
    pub fn step_back(&mut self) {
        match self {
            #[cfg(target_os = "android")]
            ToolCommand::Program(cmd) => {
                unsafe extern "C" {
                    fn setpriority(which: i32, who: u32, priority: i32) -> i32;
                }
                const PRIO_PROCESS: i32 = 0;
                // SAFETY: between fork and exec only this one system call is made.
                unsafe {
                    cmd.pre_exec(|| {
                        setpriority(PRIO_PROCESS, 0, 10);
                        Ok(())
                    });
                }
            }
            #[cfg(not(target_os = "android"))]
            ToolCommand::Program(_) => {}
            ToolCommand::InApp(_, _, behind) => *behind = true,
        }
    }
}

/// A command preconfigured for a background tool: no console window, UTF-8
/// Python I/O, null stdin, piped stdout/stderr, killed when dropped.
pub(crate) fn command(program: &Path) -> ToolCommand {
    if is_in_app(program) {
        return ToolCommand::InApp(program.to_path_buf(), Vec::new(), false);
    }
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8");
    // Started from the AppImage: the system's ffmpeg, yt-dlp and deno with the system's
    // libraries, not the AppImage's (#343).
    prism_engine::util::use_system_env_async(&mut cmd);
    // On a phone: Android gives a program no temporary folder, or one that nobody tidies up.
    if let Some(dir) = crate::probe::own_temp_dir() {
        cmd.env("TMPDIR", dir);
    }
    // The static macOS ffmpeg doesn't know where the system's certificates are (#483).
    // yt-dlp hands its environment on to the ffmpeg it starts.
    #[cfg(target_os = "macos")]
    if std::env::var_os("SSL_CERT_FILE").is_none() && std::env::var_os("SSL_CERT_DIR").is_none() {
        cmd.env("SSL_CERT_FILE", "/etc/ssl/cert.pem");
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        // Own process group so the whole tree can be signalled.
        cmd.process_group(0);
    }
    ToolCommand::Program(cmd)
}

/// A tool's output, still being written.
pub(crate) type ToolStream = Box<dyn AsyncRead + Send + Unpin>;

/// A running tool plus whatever is needed to kill its whole process tree.
pub(crate) struct Spawned {
    run: Run,
    #[cfg(windows)]
    job: Option<job::Job>,
}

enum Run {
    Program(Box<Child>),
    InApp(InAppRun),
}

impl Spawned {
    pub fn spawn(cmd: &mut ToolCommand) -> std::io::Result<Spawned> {
        let child = match cmd {
            ToolCommand::Program(cmd) => cmd.spawn()?,
            ToolCommand::InApp(path, args, behind) => {
                return Ok(Spawned {
                    run: Run::InApp(InAppRun::start_as(path, std::mem::take(args), *behind)?),
                    #[cfg(windows)]
                    job: None,
                });
            }
        };
        #[cfg(windows)]
        let job = job::Job::new().filter(|j| child.raw_handle().is_some_and(|h| j.assign(h)));
        Ok(Spawned {
            run: Run::Program(Box::new(child)),
            #[cfg(windows)]
            job,
        })
    }

    /// The standard output (once).
    pub fn take_stdout(&mut self) -> ToolStream {
        match &mut self.run {
            Run::Program(c) => Box::new(c.stdout.take().expect("piped")),
            Run::InApp(r) => Box::new(r.stdout.take().expect("piped")),
        }
    }

    /// The standard error output (once).
    pub fn take_stderr(&mut self) -> ToolStream {
        match &mut self.run {
            Run::Program(c) => Box::new(c.stderr.take().expect("piped")),
            Run::InApp(r) => Box::new(r.stderr.take().expect("piped")),
        }
    }

    pub async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        match &mut self.run {
            Run::Program(c) => c.wait().await,
            Run::InApp(r) => r.wait().await,
        }
    }

    /// Kill the child and all of its descendants.
    pub async fn kill_tree(&mut self) {
        let child = match &mut self.run {
            Run::Program(c) => c,
            Run::InApp(r) => return r.stop().await,
        };
        #[cfg(windows)]
        {
            if let Some(job) = &self.job {
                job.terminate();
            } else if let Some(pid) = child.id()
                && let ToolCommand::Program(mut cmd) = command(Path::new("taskkill"))
            {
                let _ = cmd
                    .args(["/T", "/F", "/PID", &pid.to_string()])
                    .status()
                    .await;
            }
        }
        #[cfg(unix)]
        {
            if let Some(pid) = child.id() {
                #[cfg(target_os = "android")]
                kill_group(pid);
                #[cfg(not(target_os = "android"))]
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{pid}")])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
        }
        let _ = child.kill().await;
    }
}

/// Kills a tool and what it started. Without the `kill` program: an Android app that is in the
/// background may not start another one.
#[cfg(target_os = "android")]
fn kill_group(pid: u32) {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    const SIGKILL: i32 = 9;
    if let Ok(group) = i32::try_from(pid)
        && group > 1
    {
        // SAFETY: a plain system call; the group is the one the tool was started in.
        unsafe { kill(-group, SIGKILL) };
    }
}

impl Drop for Spawned {
    /// Windows: dropping the job handle kills the tree (KILL_ON_JOB_CLOSE).
    /// Unix: `kill_on_drop` only reaches the direct child, so signal the whole group.
    /// Inside the app: dropping the run cancels it.
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Run::Program(child) = &mut self.run
            && let Ok(None) = child.try_wait()
            && let Some(pid) = child.id()
        {
            #[cfg(target_os = "android")]
            kill_group(pid);
            #[cfg(not(target_os = "android"))]
            let _ = std::process::Command::new("kill")
                .args(["-KILL", "--", &format!("-{pid}")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// Run a short-lived command and capture its output, with a timeout.
pub(crate) async fn run_capture<I, S>(
    tool: Tool,
    program: &Path,
    args: I,
    timeout: Duration,
) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = command(program);
    cmd.args(args);
    let mut sp = Spawned::spawn(&mut cmd)?;
    let read = |mut from: ToolStream| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        let _ = from.read_to_end(&mut buf).await;
        buf
    };
    let read_out = read(sp.take_stdout());
    let read_err = read(sp.take_stderr());
    let fut = async {
        let (out, err) = tokio::join!(read_out, read_err);
        let status = sp.wait().await?;
        Ok::<_, std::io::Error>(Output {
            status,
            stdout: out,
            stderr: err,
        })
    };
    match tokio::time::timeout(timeout, fut).await {
        Ok(r) => Ok(r?),
        Err(_) => {
            sp.kill_tree().await;
            Err(VideoError::ToolFailed {
                tool,
                code: None,
                message: format!("timed out after {}s", timeout.as_secs()),
            })
        }
    }
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::RawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    /// Job object with KILL_ON_JOB_CLOSE: closing the handle (drop) or
    /// terminating it kills every process in the tree.
    pub struct Job(HANDLE);

    // SAFETY: a job handle is a kernel object handle usable from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn new() -> Option<Job> {
            // SAFETY: plain Win32 calls with valid arguments; the handle is owned by `Job`.
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    CloseHandle(h);
                    return None;
                }
                Some(Job(h))
            }
        }

        pub fn assign(&self, process: RawHandle) -> bool {
            // SAFETY: `process` is a live process handle owned by the tokio Child.
            unsafe { AssignProcessToJobObject(self.0, process as HANDLE) != 0 }
        }

        pub fn terminate(&self) {
            // SAFETY: valid job handle.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: we own the handle.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
