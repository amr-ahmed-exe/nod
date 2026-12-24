use crate::llm::ToolExecResult;
use crate::runtime::process;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LINE_CAP: u64 = 32 * 1024 * 1024;
const LOG_LINE_CHARS: usize = 2_000;
const TAIL_LINES: usize = 12;

pub enum Event {
    Message(Value),
    Log(String),
    Tool {
        name: String,
        arguments: Value,
        reply: Sender<ToolExecResult>,
    },
    Closed,
}

pub struct Client {
    child: Child,
    #[cfg(windows)]
    tree: crate::runtime::windows::ProcessTree,
    stdin: ChildStdin,
    events: Receiver<Event>,
    sender: Sender<Event>,
    tail: Arc<Mutex<VecDeque<String>>>,
    next: u64,
}

fn lines(reader: impl Read + Send + 'static, mut line: impl FnMut(String) + Send + 'static) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            match (&mut reader).take(LINE_CAP).read_until(b'\n', &mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(_) => line(String::from_utf8_lossy(&bytes).trim_end().to_string()),
            }
        }
        line(String::new());
    });
}

impl Client {
    pub fn start(
        program: &Path,
        args: &[OsString],
        environment: &[(String, String)],
        cwd: &Path,
    ) -> std::io::Result<Self> {
        let mut child = process::spawn(program, args, environment, Some(cwd), true)?;
        #[cfg(windows)]
        let tree = match crate::runtime::windows::ProcessTree::around(&child) {
            Ok(tree) => tree,
            Err(error) => {
                process::kill_tree(&mut child);
                return Err(error);
            }
        };
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            process::kill_tree(&mut child);
            return Err(std::io::Error::other("its pipes did not open"));
        };
        let (sender, events) = mpsc::channel();
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let kept = Arc::clone(&tail);
        let logs = sender.clone();
        lines(stderr, move |line| {
            if line.is_empty() {
                return;
            }
            let line: String = line.chars().take(LOG_LINE_CHARS).collect();
            let mut tail = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            tail.push_back(line.clone());
            while tail.len() > TAIL_LINES {
                tail.pop_front();
            }
            let _ = logs.send(Event::Log(line));
        });
        let messages = sender.clone();
        lines(stdout, move |line| {
            if line.is_empty() {
                let _ = messages.send(Event::Closed);
            } else if let Ok(message) = serde_json::from_str::<Value>(&line) {
                let _ = messages.send(Event::Message(message));
            }
        });
        Ok(Self {
            child,
            #[cfg(windows)]
            tree,
            stdin,
            events,
            sender,
            tail,
            next: 1,
        })
    }

    fn write(&mut self, message: &Value) -> std::io::Result<()> {
        let mut line = message.to_string();
        line.push('\n');
        self.stdin.write_all(line.as_bytes())?;
        self.stdin.flush()
    }

    pub fn request(&mut self, method: &str, params: Value) -> std::io::Result<u64> {
        let id = self.next;
        self.next += 1;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        Ok(id)
    }

    pub fn notify(&mut self, method: &str, params: Value) -> std::io::Result<()> {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    pub fn respond(&mut self, id: &Value, result: Value) -> std::io::Result<()> {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    pub fn refuse(&mut self, id: &Value, reason: &str) -> std::io::Result<()> {
        self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": reason }
        }))
    }

    pub fn next_event(&self, wait: Duration) -> Result<Event, RecvTimeoutError> {
        self.events.recv_timeout(wait)
    }

    pub fn drain(&self) {
        while self.events.try_recv().is_ok() {}
    }

    pub fn sender(&self) -> Sender<Event> {
        self.sender.clone()
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn kill(&mut self) {
        #[cfg(windows)]
        self.tree.terminate();
        process::kill_tree(&mut self.child);
        let _ = self.child.wait();
    }

    pub fn last_words(&self) -> String {
        std::thread::sleep(Duration::from_millis(100));
        let tail = self
            .tail
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        tail.iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.kill();
    }
}
