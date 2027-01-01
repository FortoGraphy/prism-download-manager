//! Tools that run inside the app.
//!
//! On a computer and on Android, ffmpeg and yt-dlp are separate programs. An iPhone app may not
//! start any program, so there they are libraries: the app registers a [`ToolHost`], and a tool's
//! path is [`in_app_path`]. Everything above (arguments, output, exit code, cancelling) is the
//! same as for a program.

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{Notify, oneshot};
use tokio_util::sync::CancellationToken;

/// The made-up folder of tools that live inside the app.
const IN_APP: &str = "prism-in-app";

/// How much of a tool's output waits to be read before the tool has to.
const WAITING: usize = 256 << 10;
/// How often a waiting tool looks whether it should stop.
const LOOK: Duration = Duration::from_millis(50);

/// Where a running tool writes its output. A tool that writes faster than the app reads waits,
/// as a program does at a full pipe; it goes on at once when nobody reads any more or the run is
/// cancelled, and what it writes then is dropped.
#[derive(Clone)]
pub struct ToolOutput(Arc<Writer>);

impl ToolOutput {
    /// Adds `bytes` to the output.
    pub fn write(&self, bytes: &[u8]) {
        for part in bytes.chunks(WAITING) {
            self.0.write(part);
        }
    }
}

/// The tool's end of the queue. The output ends when the last copy goes away.
struct Writer {
    queue: Arc<Queue>,
    cancel: CancellationToken,
}

#[derive(Default)]
struct Queue {
    state: Mutex<Waiting>,
    /// There is room again, or nobody reads any more.
    room: Condvar,
    /// There is something to read, or the end.
    more: Notify,
}

#[derive(Default)]
struct Waiting {
    bytes: Vec<u8>,
    /// The tool wrote everything.
    ended: bool,
    /// Nobody reads any more.
    closed: bool,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Writer {
    fn write(&self, bytes: &[u8]) {
        let mut w = self.queue.lock();
        while !w.closed && !w.bytes.is_empty() && w.bytes.len() + bytes.len() > WAITING {
            if self.cancel.is_cancelled() {
                return;
            }
            let waited = self.queue.room.wait_timeout(w, LOOK);
            w = waited.unwrap_or_else(|e| e.into_inner()).0;
        }
        if !w.closed {
            w.bytes.extend_from_slice(bytes);
            drop(w);
            self.queue.more.notify_one();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.queue.lock().ended = true;
        self.queue.more.notify_one();
    }
}

/// The app's end of the queue: gone with whoever reads, also when their runtime ends.
struct Reader(Arc<Queue>);

impl Reader {
    /// What was written since the last time; `None` at the end.
    async fn next(&self) -> Option<Vec<u8>> {
        loop {
            {
                let mut w = self.0.lock();
                if !w.bytes.is_empty() {
                    let bytes = std::mem::take(&mut w.bytes);
                    self.0.room.notify_all();
                    return Some(bytes);
                }
                if w.ended {
                    return None;
                }
            }
            self.0.more.notified().await;
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut w = self.0.lock();
        w.closed = true;
        w.bytes = Vec::new();
        self.0.room.notify_all();
    }
}

/// What a tool inside the app is started with.
pub struct ToolRun {
    /// `ffmpeg`, `ffprobe` or `yt-dlp`.
    pub tool: String,
    /// The arguments, without the program's name.
    pub args: Vec<String>,
    /// The tool's standard output.
    pub stdout: ToolOutput,
    /// The tool's standard error output.
    pub stderr: ToolOutput,
    /// Cancelled when the run should stop.
    pub cancel: CancellationToken,
}

/// Runs the tools an app carries inside itself.
pub trait ToolHost: Send + Sync + 'static {
    /// Runs one tool to its end and returns its exit code. Called on a thread of its own, so it
    /// may block; several runs can be going at the same time.
    fn run(&self, run: ToolRun) -> i32;
}

static HOST: OnceLock<Arc<dyn ToolHost>> = OnceLock::new();

/// Registers the app's tools (once, at start; later calls are ignored).
pub fn set_tool_host(host: Arc<dyn ToolHost>) {
    let _ = HOST.set(host);
}

/// The path that stands for a tool inside the app.
pub fn in_app_path(tool: &str) -> PathBuf {
    Path::new(IN_APP).join(tool)
}

/// Whether `path` is a tool inside the app, and the app has registered them.
pub fn is_in_app(path: &Path) -> bool {
    HOST.get().is_some() && path.parent() == Some(Path::new(IN_APP))
}

/// Puts this thread, and the ones it is going to start, behind what the user looks at.
fn step_back() {
    #[cfg(target_vendor = "apple")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
        }
        const QOS_CLASS_UTILITY: u32 = 0x11;
        // SAFETY: it changes only this thread, which nobody gave another class.
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0) };
    }
}

/// A tool running inside the app.
pub struct InAppRun {
    /// The standard output, until taken.
    pub stdout: Option<DuplexStream>,
    /// The standard error output, until taken.
    pub stderr: Option<DuplexStream>,
    exit: oneshot::Receiver<i32>,
    done: Option<i32>,
    cancel: CancellationToken,
}

/// An exit status with this code.
pub fn exit_status(code: i32) -> ExitStatus {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw((code & 0xff) << 8)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code as u32)
    }
}

/// Forwards what the tool writes to the reading end.
fn pipe(cancel: &CancellationToken) -> (ToolOutput, DuplexStream) {
    let queue = Arc::new(Queue::default());
    let reader = Reader(queue.clone());
    let (mut write, read) = tokio::io::duplex(64 << 10);
    tokio::spawn(async move {
        while let Some(bytes) = reader.next().await {
            if write.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });
    let cancel = cancel.clone();
    (ToolOutput(Arc::new(Writer { queue, cancel })), read)
}

impl InAppRun {
    /// Starts the tool `path` stands for (see [`in_app_path`]).
    pub fn start(path: &Path, args: Vec<String>) -> std::io::Result<InAppRun> {
        Self::start_as(path, args, false)
    }

    /// [`Self::start`]; with `behind` it is long work that gives way to everything else.
    pub fn start_as(path: &Path, args: Vec<String>, behind: bool) -> std::io::Result<InAppRun> {
        let host = HOST
            .get()
            .cloned()
            .ok_or_else(|| std::io::Error::other("no tools inside the app"))?;
        let tool = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cancel = CancellationToken::new();
        let (stdout, out) = pipe(&cancel);
        let (stderr, err) = pipe(&cancel);
        let (tx, exit) = oneshot::channel();
        let run = ToolRun {
            tool: tool.clone(),
            args,
            stdout,
            stderr,
            cancel: cancel.clone(),
        };
        std::thread::Builder::new()
            .name(format!("prism-{tool}"))
            // Python and ffmpeg need more than a thread's usual stack.
            .stack_size(8 << 20)
            .spawn(move || {
                if behind {
                    step_back();
                }
                let _ = tx.send(host.run(run));
            })?;
        Ok(InAppRun {
            stdout: Some(out),
            stderr: Some(err),
            exit,
            done: None,
            cancel,
        })
    }

    /// Waits for the end of the run. Safe to call again.
    pub async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        let code = match self.done {
            Some(code) => code,
            // The sender goes away without a code only when the run panicked.
            None => (&mut self.exit).await.unwrap_or(101),
        };
        self.done = Some(code);
        Ok(exit_status(code))
    }

    /// Asks the tool to stop, and waits for it a moment.
    pub async fn stop(&mut self) {
        self.cancel.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.wait()).await;
    }

    /// The whole output, like `Command::output`.
    pub async fn output(mut self) -> std::io::Result<Output> {
        let read = |s: Option<DuplexStream>| async move {
            let mut buf = Vec::new();
            if let Some(mut s) = s {
                let _ = s.read_to_end(&mut buf).await;
            }
            buf
        };
        let (out, err) = (self.stdout.take(), self.stderr.take());
        let (stdout, stderr) = tokio::join!(read(out), read(err));
        Ok(Output {
            status: self.wait().await?,
            stdout,
            stderr,
        })
    }
}

impl Drop for InAppRun {
    fn drop(&mut self) {
        if self.done.is_none() {
            self.cancel.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    /// What the endless tool has written so far.
    static WRITTEN: AtomicUsize = AtomicUsize::new(0);

    struct Fake;
    impl ToolHost for Fake {
        fn run(&self, run: ToolRun) -> i32 {
            match run.args.first().map(String::as_str) {
                Some("echo") => {
                    run.stdout.write(run.args[1].as_bytes());
                    run.stderr.write(b"warning");
                    3
                }
                Some("big") => {
                    for _ in 0..100 {
                        run.stdout.write(&[7; 10_000]);
                    }
                    0
                }
                Some("endless") => {
                    while !run.cancel.is_cancelled() && WRITTEN.load(Relaxed) < 200 << 20 {
                        run.stdout.write(&[7; 10_000]);
                        WRITTEN.fetch_add(10_000, Relaxed);
                    }
                    9
                }
                Some("hang") => {
                    while !run.cancel.is_cancelled() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    255
                }
                _ => panic!("unknown"),
            }
        }
    }

    #[tokio::test]
    async fn runs_like_a_program() {
        assert!(!is_in_app(Path::new("prism-in-app/other/ffmpeg")));
        set_tool_host(Arc::new(Fake));
        let ffmpeg = in_app_path("ffmpeg");
        assert!(is_in_app(&ffmpeg) && !is_in_app(Path::new("/usr/bin/ffmpeg")));
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        let run = InAppRun::start(&ffmpeg, args(&["echo", "hello"])).unwrap();
        let out = run.output().await.unwrap();
        assert_eq!(
            (out.stdout.as_slice(), out.stderr.as_slice()),
            (&b"hello"[..], &b"warning"[..])
        );
        assert_eq!(out.status.code(), Some(3));

        // More output than the pipe holds.
        let run = InAppRun::start(&ffmpeg, args(&["big"])).unwrap();
        assert_eq!(run.output().await.unwrap().stdout.len(), 1_000_000);

        let mut run = InAppRun::start(&ffmpeg, args(&["hang"])).unwrap();
        run.stop().await;
        assert_eq!(run.wait().await.unwrap().code(), Some(255));

        // Nobody reads for a while: it waits instead of filling the memory, and goes on after.
        let mut run = InAppRun::start(&ffmpeg, args(&["endless"])).unwrap();
        let mut out = run.stdout.take().unwrap();
        let quiet = async || {
            let mut before = usize::MAX;
            while before != WRITTEN.load(Relaxed) {
                before = WRITTEN.load(Relaxed);
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            before
        };
        let waiting = quiet().await;
        assert!(
            (1..=2 * WAITING + (64 << 10)).contains(&waiting),
            "{waiting}"
        );
        let mut read = vec![0; 3 << 20];
        out.read_exact(&mut read).await.unwrap();
        assert!(read.iter().all(|b| *b == 7));
        assert!(quiet().await > 3 << 20);
        // A waiting one can be stopped, though nobody reads the rest.
        let since = std::time::Instant::now();
        run.stop().await;
        assert_eq!(run.wait().await.unwrap().code(), Some(9));
        assert!(since.elapsed() < Duration::from_secs(4));

        // Nobody will ever read it: it isn't held up.
        WRITTEN.store(0, Relaxed);
        let mut run = InAppRun::start(&ffmpeg, args(&["endless"])).unwrap();
        drop(run.stdout.take());
        assert_eq!(run.wait().await.unwrap().code(), Some(9));
        assert!(WRITTEN.load(Relaxed) >= 200 << 20);

        // A crash is an error, not a hang.
        let run = InAppRun::start(&ffmpeg, args(&["boom"])).unwrap();
        assert!(!run.output().await.unwrap().status.success());
    }
}
