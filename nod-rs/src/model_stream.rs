use std::io::{Error, ErrorKind, Read, Result};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

const CHUNK_BYTES: usize = 16 * 1024;
const QUEUED_CHUNKS: usize = 64;
const STOP_CHECK: Duration = Duration::from_millis(500);

pub enum OpenFailure {
    Http(Box<ureq::Error>),
    Late,
    Stopped,
}

enum Part {
    Started(String),
    Failed(Box<ureq::Error>),
    Chunk(Vec<u8>),
    Broken(Error),
}

pub struct ModelStream<'a> {
    pub content_type: String,
    parts: Receiver<Part>,
    chunk: Vec<u8>,
    read: usize,
    first_by: Option<Instant>,
    stopped: &'a dyn Fn() -> bool,
}

#[derive(Debug)]
struct Late;

impl std::fmt::Display for Late {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the model did not start answering in time")
    }
}

impl std::error::Error for Late {}

pub fn is_late(error: &Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Late>())
}

pub fn open<'a>(
    request: ureq::Request,
    body: String,
    patience: Option<Duration>,
    stopped: &'a dyn Fn() -> bool,
) -> std::result::Result<ModelStream<'a>, OpenFailure> {
    let (sender, parts) = sync_channel(QUEUED_CHUNKS);
    std::thread::spawn(move || pump(request, &body, &sender));
    let first_by = patience.map(|patience| Instant::now() + patience);
    match next_part(&parts, first_by, stopped) {
        Ok(Some(Part::Started(content_type))) => Ok(ModelStream {
            content_type,
            parts,
            chunk: Vec::new(),
            read: 0,
            first_by,
            stopped,
        }),
        Ok(Some(Part::Failed(error))) => Err(OpenFailure::Http(error)),
        Ok(_) => Err(OpenFailure::Stopped),
        Err(error) if is_late(&error) => Err(OpenFailure::Late),
        Err(_) => Err(OpenFailure::Stopped),
    }
}

fn pump(request: ureq::Request, body: &str, sender: &SyncSender<Part>) {
    let response = match request.send_string(body) {
        Ok(response) => response,
        Err(error) => {
            let _ = sender.send(Part::Failed(Box::new(error)));
            return;
        }
    };
    if sender
        .send(Part::Started(response.content_type().to_string()))
        .is_err()
    {
        return;
    }
    let mut reader = response.into_reader();
    let mut buffer = vec![0u8; CHUNK_BYTES];
    loop {
        let part = match reader.read(&mut buffer) {
            Ok(0) => return,
            Ok(read) => Part::Chunk(buffer[..read].to_vec()),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => Part::Broken(error),
        };
        let ended = matches!(part, Part::Broken(_));
        if sender.send(part).is_err() || ended {
            return;
        }
    }
}

fn next_part(
    parts: &Receiver<Part>,
    by: Option<Instant>,
    stopped: &dyn Fn() -> bool,
) -> Result<Option<Part>> {
    loop {
        let left = by.map(|by| by.saturating_duration_since(Instant::now()));
        if left == Some(Duration::ZERO) {
            return Err(Error::other(Late));
        }
        let wait = left.map_or(STOP_CHECK, |left| left.min(STOP_CHECK));
        match parts.recv_timeout(wait) {
            Ok(part) => return Ok(Some(part)),
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
            Err(RecvTimeoutError::Timeout) if stopped() => {
                return Err(Error::new(ErrorKind::ConnectionAborted, "stopped"));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

impl ModelStream<'_> {
    pub fn talking(&mut self) {
        self.first_by = None;
    }
}

impl Read for ModelStream<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        if self.read == self.chunk.len() {
            match next_part(&self.parts, self.first_by, self.stopped)? {
                Some(Part::Chunk(chunk)) => {
                    self.chunk = chunk;
                    self.read = 0;
                }
                Some(Part::Broken(error)) => return Err(error),
                _ => return Ok(0),
            }
        }
        let count = buffer.len().min(self.chunk.len() - self.read);
        buffer[..count].copy_from_slice(&self.chunk[self.read..self.read + count]);
        self.read += count;
        Ok(count)
    }
}
