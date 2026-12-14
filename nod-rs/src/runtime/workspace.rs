use super::RuntimeManager;
use std::time::Duration;

const OUTPUT_CHARS: usize = 200_000;
const WRITE_BYTES: usize = 200_000;
const EDIT_CHARS: usize = 100_000;

const GUARD: &str = r#"root=$1
target=$(readlink -f "$2") || exit 5
case "$target" in "$root"|"$root"/*) ;; *) exit 6 ;; esac"#;

const WRITE: &str = r#"python3 -I -c '
import errno, os, secrets, stat, sys
REASONS = {errno.ENOSPC: "no_space", errno.EDQUOT: "no_space", errno.EACCES: "permission", errno.EPERM: "permission", errno.EROFS: "read_only", errno.ENAMETOOLONG: "name_too_long", errno.EISDIR: "is_directory", errno.ENOTDIR: "not_directory", errno.ELOOP: "symlink", errno.ENOENT: "missing_base"}
root = os.path.realpath(sys.argv[1])
parts = [p for p in sys.argv[2].split("/") if p]
if not parts or any(p in (".", "..") for p in parts):
    sys.stderr.write("The path is outside this chat workspace.\n")
    sys.exit(6)
flags = os.O_RDONLY | os.O_DIRECTORY | getattr(os, "O_NOFOLLOW", 0)
fd = os.open(root, flags)
try:
    for seg in parts[:-1]:
        try:
            nxt = os.open(seg, flags, dir_fd=fd)
        except FileNotFoundError:
            os.mkdir(seg, 0o755, dir_fd=fd)
            nxt = os.open(seg, flags, dir_fd=fd)
        except OSError:
            sys.stderr.write("The path is outside this chat workspace.\n")
            sys.exit(6)
        os.close(fd)
        fd = nxt
    name = parts[-1]
    try:
        st = os.lstat(name, dir_fd=fd)
        if stat.S_ISLNK(st.st_mode):
            sys.stderr.write("The path is outside this chat workspace.\n")
            sys.exit(6)
    except FileNotFoundError:
        pass
    data = sys.stdin.buffer.read()
    tmp = ".nod-tmp-" + secrets.token_hex(8)
    tfd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o644, dir_fd=fd)
    try:
        with os.fdopen(tfd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp, name, src_dir_fd=fd, dst_dir_fd=fd)
    except OSError as error:
        try:
            os.unlink(tmp, dir_fd=fd)
        except OSError:
            pass
        sys.stderr.write("The workspace file operation failed (%s): %s\n" % (REASONS.get(error.errno, "unknown"), error.strerror or error))
        sys.exit(5)
finally:
    os.close(fd)
print("Wrote %d bytes to %s" % (len(data), sys.argv[2]))
' "$1" "$2""#;

const EDIT: &str = r#"python3 -I -c '
import errno, json, os, secrets, stat, sys
REASONS = {errno.ENOSPC: "no_space", errno.EDQUOT: "no_space", errno.EACCES: "permission", errno.EPERM: "permission", errno.EROFS: "read_only", errno.ENAMETOOLONG: "name_too_long", errno.EISDIR: "is_directory", errno.ENOTDIR: "not_directory", errno.ELOOP: "symlink", errno.ENOENT: "missing_base"}
root = os.path.realpath(sys.argv[1])
parts = [p for p in sys.argv[2].split("/") if p]
if not parts or any(p in (".", "..") for p in parts):
    sys.stderr.write("The path is outside this chat workspace.\n")
    sys.exit(6)
flags = os.O_RDONLY | os.O_DIRECTORY | getattr(os, "O_NOFOLLOW", 0)
fd = os.open(root, flags)
try:
    for seg in parts[:-1]:
        try:
            nxt = os.open(seg, flags, dir_fd=fd)
        except OSError:
            sys.stderr.write("The path is outside this chat workspace.\n")
            sys.exit(6)
        os.close(fd)
        fd = nxt
    name = parts[-1]
    try:
        st = os.lstat(name, dir_fd=fd)
    except FileNotFoundError:
        sys.stderr.write("The file does not exist.\n")
        sys.exit(7)
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
        sys.stderr.write("The file does not exist.\n")
        sys.exit(7)
    try:
        payload = json.load(sys.stdin)
        old = payload["old"]
        new = payload["new"]
    except (ValueError, KeyError, TypeError):
        sys.stderr.write("The edit request is invalid.\n")
        sys.exit(4)
    rfd = os.open(name, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0), dir_fd=fd)
    with os.fdopen(rfd, "r", encoding="utf-8", newline="") as handle:
        text = handle.read()
    count = text.count(old)
    if count != 1:
        sys.stderr.write("The old text appears %d times; it must appear once.\n" % count)
        sys.exit(8 if count == 0 else 9)
    updated = text.replace(old, new, 1)
    tmp = ".nod-tmp-" + secrets.token_hex(8)
    tfd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), stat.S_IMODE(st.st_mode), dir_fd=fd)
    try:
        with os.fdopen(tfd, "w", encoding="utf-8", newline="") as handle:
            handle.write(updated)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp, name, src_dir_fd=fd, dst_dir_fd=fd)
    except OSError as error:
        try:
            os.unlink(tmp, dir_fd=fd)
        except OSError:
            pass
        sys.stderr.write("The workspace file operation failed (%s): %s\n" % (REASONS.get(error.errno, "unknown"), error.strerror or error))
        sys.exit(5)
finally:
    os.close(fd)
print("Updated %s" % sys.argv[2])
' "$1" "$2""#;

const BASH: &str = r#"python3 -I -c '
import os, signal, subprocess, sys, tempfile
root = os.path.realpath(sys.argv[1])
command = sys.argv[2]
with tempfile.TemporaryFile() as output:
    process = subprocess.Popen(["/bin/sh", "-c", command], cwd=root, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT, start_new_session=True)
    code = 0
    try:
        code = process.wait(timeout=55)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait()
        code = 124
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    output.seek(0)
    data = output.read(200001)
if len(data) > 200000:
    sys.stdout.buffer.write(data[:200000])
    sys.stdout.buffer.write(b"\n[output truncated]")
else:
    sys.stdout.buffer.write(data)
sys.exit(code)
' "$1" "$2""#;

pub enum WorkspaceQuery<'a> {
    List {
        path: &'a str,
    },
    Read {
        path: &'a str,
        start: u64,
        end: u64,
    },
    Find {
        path: &'a str,
        pattern: &'a str,
    },
    Grep {
        path: &'a str,
        pattern: &'a str,
        limit: u64,
    },
    Write {
        path: &'a str,
        content: &'a str,
    },
    Edit {
        path: &'a str,
        old: &'a str,
        new: &'a str,
    },
    Copy {
        path: &'a str,
        content: &'a [u8],
    },
    Bash {
        command: &'a str,
    },
    Export {
        path: &'a str,
        max_bytes: u64,
    },
    Remove {
        path: &'a str,
    },
}

struct WorkspaceInvocation {
    script: String,
    args: Vec<String>,
    input: Option<Vec<u8>>,
}

impl RuntimeManager {
    pub fn run_workspace(
        &self,
        thread: &str,
        query: WorkspaceQuery<'_>,
        timeout: Duration,
    ) -> Result<String, String> {
        if !self.is_ready() {
            return Err("The private computer is not ready yet.".to_string());
        }
        if !valid_thread(thread) {
            return Err("The workspace thread ID is invalid.".to_string());
        }
        if let Some(path) = query_path(&query).filter(|path| windows_host_path(path)) {
            return Err(format!(
                "That path ({}) is on the Windows host, not in the private Linux workspace. Use the files tool to access files on the owner's computer.",
                path.trim()
            ));
        }
        let paths = self
            .paths
            .read()
            .map_err(|_| "Runtime paths unavailable.".to_string())?
            .clone();
        let docker = self
            .docker_transport(&paths)
            .ok_or_else(|| "The runtime manifest is missing.".to_string())?;
        let identity = super::storage::identity_for(&paths.distribution);
        let container = docker.workspace_name(&identity);
        let root = format!("/workspace/{thread}");

        let mkdir = docker.run(
            &[
                "exec",
                "-u",
                "node",
                "-w",
                "/var/tmp",
                container.as_str(),
                "mkdir",
                "-p",
                root.as_str(),
            ],
            Duration::from_secs(8),
            false,
        )?;
        if !mkdir.success() {
            return Err(clip(
                &format!(
                    "Could not prepare the workspace folder: {}",
                    mkdir.combined()
                ),
                1_000,
            ));
        }

        let WorkspaceInvocation {
            script,
            args,
            input,
        } = render(&query, &root)
            .ok_or_else(|| "The workspace path must stay inside this chat.".to_string())?;
        let mut command: Vec<String> = vec![
            "exec".to_string(),
            "-i".to_string(),
            "-u".to_string(),
            "node".to_string(),
            "-w".to_string(),
            root,
            container,
            "sh".to_string(),
            "-c".to_string(),
            script,
            "nod".to_string(),
        ];
        command.extend(args);
        let refs: Vec<&str> = command.iter().map(String::as_str).collect();
        let output = docker.run_with_input(
            &refs,
            input.as_deref(),
            match &query {
                WorkspaceQuery::Bash { .. }
                | WorkspaceQuery::Copy { .. }
                | WorkspaceQuery::Export { .. } => timeout.min(Duration::from_secs(60)),
                _ => timeout.min(Duration::from_secs(20)),
            },
            false,
        )?;
        if output.timed_out {
            return Err("The workspace command timed out.".to_string());
        }
        if !output.success() {
            return Err(clip(&output.combined(), 4_000));
        }
        if matches!(query, WorkspaceQuery::Export { .. }) {
            return Ok(output.stdout);
        }
        Ok(clip(&output.stdout, OUTPUT_CHARS))
    }

    pub fn store_attachment(
        &self,
        thread: &str,
        id: &str,
        name: &str,
        content: &[u8],
    ) -> Result<String, String> {
        let path = attachment_path(id, name)
            .ok_or_else(|| "The attachment name is invalid.".to_string())?;
        self.run_workspace(
            thread,
            WorkspaceQuery::Copy {
                path: &path,
                content,
            },
            Duration::from_secs(60),
        )?;
        Ok(path)
    }
}

fn render(query: &WorkspaceQuery<'_>, root: &str) -> Option<WorkspaceInvocation> {
    match query {
        WorkspaceQuery::List { path } => Some(WorkspaceInvocation {
            script: format!("{GUARD}\nls -la \"$target\""),
            args: vec![root.to_string(), target(root, path)?],
            input: None,
        }),
        WorkspaceQuery::Read { path, start, end } => {
            let start = (*start).max(1);
            let end = (*end).max(start).min(start.saturating_add(999));
            Some(WorkspaceInvocation {
                script: format!("{GUARD}\nsed -n \"${{3}},${{4}}p\" \"$target\""),
                args: vec![
                    root.to_string(),
                    target(root, path)?,
                    start.to_string(),
                    end.to_string(),
                ],
                input: None,
            })
        }
        WorkspaceQuery::Find { path, pattern } => Some(WorkspaceInvocation {
            script: format!(
                "{GUARD}\nfind \"$target\" -maxdepth 4 -type f -name \"$3\" 2>/dev/null | sort | head -n 200"
            ),
            args: vec![
                root.to_string(),
                target(root, path)?,
                safe_pattern(pattern)?,
            ],
            input: None,
        }),
        WorkspaceQuery::Grep {
            path,
            pattern,
            limit,
        } => Some(WorkspaceInvocation {
            script: format!(
                "{GUARD}\ngrep -rIn -e \"$3\" \"$target\" 2>/dev/null | head -n \"$4\" || true"
            ),
            args: vec![
                root.to_string(),
                target(root, path)?,
                safe_pattern(pattern)?,
                (*limit).clamp(1, 200).to_string(),
            ],
            input: None,
        }),
        WorkspaceQuery::Write { path, content } => {
            if content.len() > WRITE_BYTES {
                return None;
            }
            let path = relative_path(path)?;
            if path == "." {
                return None;
            }
            Some(WorkspaceInvocation {
                script: WRITE.to_string(),
                args: vec![root.to_string(), path],
                input: Some(content.as_bytes().to_vec()),
            })
        }
        WorkspaceQuery::Edit { path, old, new } => {
            if old.is_empty() || old.len() > EDIT_CHARS || new.len() > EDIT_CHARS {
                return None;
            }
            let path = relative_path(path)?;
            if path == "." {
                return None;
            }
            let input = serde_json::json!({ "old": old, "new": new }).to_string();
            Some(WorkspaceInvocation {
                script: EDIT.to_string(),
                args: vec![root.to_string(), path],
                input: Some(input.into_bytes()),
            })
        }
        WorkspaceQuery::Copy { path, content } => {
            if content.len() > 16 * 1024 * 1024 {
                return None;
            }
            let path = relative_path(path)?;
            if path == "." {
                return None;
            }
            Some(WorkspaceInvocation {
                script: WRITE.to_string(),
                args: vec![root.to_string(), path],
                input: Some(content.to_vec()),
            })
        }
        WorkspaceQuery::Export { path, max_bytes } => {
            let path = relative_path(path)?;
            if path == "." {
                return None;
            }
            Some(WorkspaceInvocation {
                script: format!(
                    "{GUARD}\n[ -f \"$target\" ] || {{ echo 'The file does not exist.' >&2; exit 7; }}\nsize=$(wc -c < \"$target\")\n[ \"$size\" -le \"$3\" ] || {{ echo 'The file is larger than the publication limit.' >&2; exit 10; }}\nbase64 -w0 \"$target\""
                ),
                args: vec![
                    root.to_string(),
                    target(root, &path)?,
                    max_bytes.to_string(),
                ],
                input: None,
            })
        }
        WorkspaceQuery::Remove { path } => {
            let path = relative_path(path)?;
            if path == "." {
                return None;
            }
            Some(WorkspaceInvocation {
                script: format!("{GUARD}\n[ -f \"$target\" ] && rm -f -- \"$target\"; exit 0"),
                args: vec![root.to_string(), target(root, &path)?],
                input: None,
            })
        }
        WorkspaceQuery::Bash { command } => {
            let command = command.trim();
            if command.is_empty() || command.len() > 4_000 || command.contains('\0') {
                return None;
            }
            Some(WorkspaceInvocation {
                script: BASH.to_string(),
                args: vec![root.to_string(), command.to_string()],
                input: None,
            })
        }
    }
}

fn attachment_path(id: &str, name: &str) -> Option<String> {
    let id = id.trim();
    if id.is_empty()
        || id.len() > 80
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    let base = name.rsplit(['/', '\\']).next().unwrap_or("file");
    let mut safe: String = base
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ' ') {
                character
            } else {
                '_'
            }
        })
        .collect();
    safe = safe
        .trim_matches(|character: char| character == '.' || character == ' ')
        .to_string();
    if safe.is_empty() {
        safe = "file".to_string();
    }
    let safe: String = safe.chars().take(80).collect();
    Some(format!("attachments/{id}-{safe}"))
}

fn query_path<'a>(query: &WorkspaceQuery<'a>) -> Option<&'a str> {
    match query {
        WorkspaceQuery::List { path }
        | WorkspaceQuery::Read { path, .. }
        | WorkspaceQuery::Find { path, .. }
        | WorkspaceQuery::Grep { path, .. }
        | WorkspaceQuery::Write { path, .. }
        | WorkspaceQuery::Edit { path, .. }
        | WorkspaceQuery::Copy { path, .. }
        | WorkspaceQuery::Export { path, .. }
        | WorkspaceQuery::Remove { path } => Some(path),
        WorkspaceQuery::Bash { .. } => None,
    }
}

fn windows_host_path(path: &str) -> bool {
    let path = path.trim().trim_start_matches('@');
    let bytes = path.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
        || path.starts_with("\\\\")
}

fn target(root: &str, path: &str) -> Option<String> {
    let path = relative_path(path)?;
    if path == "." {
        Some(root.to_string())
    } else {
        Some(format!("{root}/{path}"))
    }
}

fn relative_path(value: &str) -> Option<String> {
    let value = value.trim().replace('\\', "/");
    if value.is_empty() {
        return Some(".".to_string());
    }
    if value.starts_with('/') || value.starts_with('-') || value.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for part in value.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".."
            || part.starts_with('-')
            || !part.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ' ')
            })
        {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        Some(".".to_string())
    } else {
        Some(parts.join("/"))
    }
}

fn safe_pattern(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 200
        || value.contains('\0')
        || value.contains('\n')
        || value.contains('\r')
    {
        return None;
    }
    Some(value.to_string())
}

fn valid_thread(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn clip(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_string();
    }
    let mut clipped: String = value.chars().take(limit).collect();
    clipped.push_str("\n[output truncated]");
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_host_paths_are_recognised_and_linux_paths_are_not() {
        assert!(windows_host_path("C:\\Users\\me\\notes.txt"));
        assert!(windows_host_path("@d:/work/file"));
        assert!(windows_host_path("\\\\server\\share"));
        assert!(!windows_host_path("notes/c:/file"));
        assert!(!windows_host_path("src/main.rs"));
    }

    #[test]
    fn thread_names_are_single_safe_segments() {
        assert!(valid_thread("2482b671-3dae-4436-b4b7-08ae81f1914e"));
        assert!(valid_thread("t-sec"));
        assert!(!valid_thread("../other"));
        assert!(!valid_thread("a/b"));
        assert!(!valid_thread(""));
        assert!(!valid_thread(&"a".repeat(101)));
    }

    #[test]
    fn relative_paths_stay_inside_the_thread() {
        assert_eq!(relative_path(".").as_deref(), Some("."));
        assert_eq!(relative_path("notes/a.txt").as_deref(), Some("notes/a.txt"));
        assert_eq!(
            relative_path("./notes//a.txt").as_deref(),
            Some("notes/a.txt")
        );
        assert!(relative_path("../secret").is_none());
        assert!(relative_path("notes/../../secret").is_none());
        assert!(relative_path("/etc/passwd").is_none());
        assert!(relative_path("-rf").is_none());
        assert!(relative_path("a/\0b").is_none());
    }

    #[test]
    fn writes_and_edits_use_stdin_and_a_confined_path() {
        let write = render(
            &WorkspaceQuery::Write {
                path: "notes/a.txt",
                content: "hello",
            },
            "/workspace/t1",
        )
        .expect("write");
        assert_eq!(write.input.as_deref(), Some(&b"hello"[..]));
        assert_eq!(write.args, vec!["/workspace/t1", "notes/a.txt"]);

        let edit = render(
            &WorkspaceQuery::Edit {
                path: "notes/a.txt",
                old: "hello",
                new: "world",
            },
            "/workspace/t1",
        )
        .expect("edit");
        let input: serde_json::Value =
            serde_json::from_slice(edit.input.as_deref().expect("input")).expect("json");
        assert_eq!(input["old"], serde_json::json!("hello"));
        assert_eq!(input["new"], serde_json::json!("world"));

        assert!(
            render(
                &WorkspaceQuery::Write {
                    path: "../escape",
                    content: "x",
                },
                "/workspace/t1",
            )
            .is_none()
        );
        assert!(
            render(
                &WorkspaceQuery::Write {
                    path: ".",
                    content: "x",
                },
                "/workspace/t1",
            )
            .is_none()
        );
        assert!(
            render(
                &WorkspaceQuery::Write {
                    path: "a.txt",
                    content: &"x".repeat(WRITE_BYTES + 1),
                },
                "/workspace/t1",
            )
            .is_none()
        );
        assert!(
            render(
                &WorkspaceQuery::Edit {
                    path: "a.txt",
                    old: "",
                    new: "x",
                },
                "/workspace/t1",
            )
            .is_none()
        );
    }

    #[test]
    fn attachment_paths_drop_directories_and_unsafe_characters() {
        assert_eq!(
            attachment_path("abc123", "report.pdf").as_deref(),
            Some("attachments/abc123-report.pdf")
        );
        assert_eq!(
            attachment_path("abc123", "../../etc/passwd").as_deref(),
            Some("attachments/abc123-passwd")
        );
        assert_eq!(
            attachment_path("abc123", "").as_deref(),
            Some("attachments/abc123-file")
        );
        assert_eq!(
            attachment_path("abc123", "a:b?.pdf").as_deref(),
            Some("attachments/abc123-a_b_.pdf")
        );
        assert!(attachment_path("../", "x").is_none());
        assert!(attachment_path("abc123", &"x".repeat(200)).unwrap().len() <= 99);
    }

    #[test]
    fn large_output_is_clipped_on_a_character_boundary() {
        let value = "a".repeat(OUTPUT_CHARS + 1);
        let clipped = clip(&value, OUTPUT_CHARS);
        assert!(clipped.chars().count() > OUTPUT_CHARS);
        assert!(clipped.ends_with("[output truncated]"));
    }
}
