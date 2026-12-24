use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(25);
pub const USER_ENVIRONMENT: &[&str] = &[
    "ALLUSERSPROFILE",
    "APPDATA",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "COMMONPROGRAMW6432",
    "COMPUTERNAME",
    "COMSPEC",
    "HOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "PATH",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "PUBLIC",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "USERDOMAIN",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
];

pub fn spawn<A: AsRef<std::ffi::OsStr>>(
    program: &Path,
    args: &[A],
    env: &[(String, String)],
    cwd: Option<&Path>,
    stdin: bool,
) -> std::io::Result<Child> {
    let mut process = Command::new(program);
    process
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(if stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    super::windows::hide_console(&mut process);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        process.process_group(0);
    }
    process.spawn()
}

pub fn kill_tree(child: &mut Child) {
    let pid = child.id();
    #[cfg(windows)]
    {
        let mut command = Command::new(super::windows::system32().join("taskkill.exe"));
        super::windows::hide_console(&mut command);
        let _ = command
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[derive(Default)]
struct Kept {
    head: Vec<u8>,
    tail: Vec<u8>,
    dropped: usize,
}

impl Kept {
    fn take(&mut self, bytes: &[u8], head: usize, cap: usize) {
        let first = bytes.len().min(head.saturating_sub(self.head.len()));
        self.head.extend_from_slice(&bytes[..first]);
        self.tail.extend_from_slice(&bytes[first..]);
        if self.tail.len() > cap {
            let excess = self.tail.len() - cap;
            self.tail.drain(..excess);
            self.dropped += excess;
        }
    }

    fn text(&self) -> String {
        if self.head.is_empty() {
            return String::from_utf8_lossy(&self.tail).into_owned();
        }
        if self.dropped == 0 {
            let whole = [self.head.as_slice(), self.tail.as_slice()].concat();
            return String::from_utf8_lossy(&whole).into_owned();
        }
        format!(
            "{}\n[{} bytes left out]\n{}",
            String::from_utf8_lossy(&self.head),
            self.dropped,
            String::from_utf8_lossy(&self.tail)
        )
    }
}

pub struct Capture {
    buffer: Arc<Mutex<Kept>>,
    handle: JoinHandle<()>,
}

impl Capture {
    pub fn start(reader: impl Read + Send + 'static, cap: usize) -> Self {
        Self::keeping(reader, 0, cap)
    }

    fn keeping(mut reader: impl Read + Send + 'static, head: usize, cap: usize) -> Self {
        let buffer = Arc::new(Mutex::new(Kept::default()));
        let shared = Arc::clone(&buffer);
        let handle = std::thread::spawn(move || {
            let mut chunk = [0_u8; 8192];
            while let Ok(read) = reader.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                shared
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take(&chunk[..read], head, cap);
            }
        });
        Self { buffer, handle }
    }

    fn settled(self) -> (String, bool) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while !self.handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let held = self.buffer.lock().unwrap_or_else(|p| p.into_inner());
        (held.text(), held.dropped > 0)
    }

    pub fn so_far(&self) -> String {
        self.buffer.lock().unwrap_or_else(|p| p.into_inner()).text()
    }
}

#[derive(Debug)]
pub enum Ended {
    Exited(Option<ExitStatus>),
    TimedOut,
    Stopped,
}

pub struct Ran {
    pub ended: Ended,
    pub stdout: String,
    pub stderr: String,
    pub cut: bool,
}

pub struct Watch<'a> {
    pub input: Option<String>,
    pub limit: Duration,
    pub head: usize,
    pub cap: usize,
    pub contain: bool,
    pub spare_children: bool,
    pub stopped: &'a dyn Fn() -> bool,
}

pub fn run_capped(mut child: Child, watch: Watch<'_>) -> std::io::Result<Ran> {
    #[cfg(windows)]
    let tree = match watch
        .contain
        .then(|| super::windows::ProcessTree::around(&child))
        .transpose()
    {
        Ok(tree) => tree,
        Err(error) => {
            kill_tree(&mut child);
            return Err(error);
        }
    };
    let writer = watch
        .input
        .and_then(|input| child.stdin.take().map(|stdin| (stdin, input)))
        .map(|(mut stdin, input)| {
            std::thread::spawn(move || stdin.write_all(input.as_bytes()).is_ok())
        });
    let stdout = child
        .stdout
        .take()
        .map(|pipe| Capture::keeping(pipe, watch.head, watch.cap));
    let stderr = child
        .stderr
        .take()
        .map(|pipe| Capture::keeping(pipe, watch.head, watch.cap));
    let started = Instant::now();
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ended::Exited(Some(status)),
            Err(_) => break Ended::Exited(None),
            Ok(None) => {}
        }
        if (watch.stopped)() {
            break Ended::Stopped;
        }
        if started.elapsed() >= watch.limit {
            break Ended::TimedOut;
        }
        std::thread::sleep(POLL);
    };
    let finished = matches!(ended, Ended::Exited(_));
    if watch.spare_children && !finished {
        let _ = child.kill();
        let _ = child.wait();
    }
    let finished = finished || watch.spare_children;
    #[cfg(windows)]
    match &tree {
        Some(tree) => {
            tree.terminate();
            let _ = child.wait();
        }
        None if !finished => kill_tree(&mut child),
        None => {}
    }
    #[cfg(not(windows))]
    if watch.contain || !finished {
        kill_tree(&mut child);
    }
    drop(writer);
    let (stdout, stdout_cut) = stdout.map(Capture::settled).unwrap_or_default();
    let (stderr, stderr_cut) = stderr.map(Capture::settled).unwrap_or_default();
    Ok(Ran {
        ended,
        stdout,
        stderr,
        cut: stdout_cut || stderr_cut,
    })
}
