use super::RuntimeManager;
use std::time::Duration;

const OUTPUT_CHARS: usize = 200_000;
const WRITE_BYTES: usize = 200_000;
const EDIT_CHARS: usize = 100_000;
const COPY_BYTES: usize = 32 * 1024 * 1024;
const CHUNK_BYTES: u64 = 4 * 1024 * 1024;
const COMMAND_BYTES: usize = 4_000;
const NAME_BYTES: usize = 255;
const FAILURE_CHARS: usize = 4_000;
const WORD_TAIL: usize = 40;
const FIND_DEPTH: usize = 4;
const FIND_LIMIT: usize = 200;
const BASH_SECONDS: u64 = 55;
const DOCKER_FAILED: i32 = 125;
const SYSTEM_PATH: &str = "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
pub(super) const OFFLINE_PATH: &str =
    "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/home/node/.local/bin";
pub(super) const OFFLINE_HOME: &str = "/tmp/nod-home";
pub(super) const KEEP_KIB: u64 = 262_144;
pub(super) const KEEP_FOLDER: &str = "/var/tmp/nod-keep";
const SUBPATH_API: (u32, u32) = (1, 45);
const DOCUMENT_SECONDS: u64 = 45;
const EXTRACT: &str = include_str!("../../assets/workspace-extract.py");
const MAKE_BOOT: &str = "import io,sys;d=sys.stdin.buffer.read();h,_,c=d.partition(bytes(1)+b'INPUT'+bytes(1));sys.stdin=io.TextIOWrapper(io.BytesIO(c));exec(compile(h,'make','exec'))";
const MAKE: &str = include_str!("../../assets/workspace-make.py");
const MAKE_SECONDS: u64 = 100;
const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
pub(super) const KEEP: &str = r#"set -e
base=/var/tmp/nod-keep
mkdir -p -- "$base"
find "$base" -mindepth 1 -maxdepth 1 -mmin +180 -exec rm -rf -- {} + 2>/dev/null || true
size=$(du -sk -- "$2" | cut -f1)
if [ "$size" -gt "$1" ]; then echo "This chat's workspace is too big to protect. Set removesFiles to true so the owner is asked." >&2; exit 7; fi
mkdir -p -- "$3"
cp -a -- "$2/." "$3/""#;
pub(super) const RESTORE: &str = r#"cd -- "$2" || exit 8
status=0
find . \( -type f -o -type l \) | while IFS= read -r file; do
  name=${file#./}
  walk=$1
  rest=$name
  while [ "${rest#*/}" != "$rest" ]; do
    walk=$walk/${rest%%/*}
    rest=${rest#*/}
    if [ -L "$walk" ] || { [ -e "$walk" ] && [ ! -d "$walk" ]; }; then rm -f -- "$walk"; fi
  done
  if [ ! -e "$1/$name" ] && [ ! -L "$1/$name" ]; then
    mkdir -p -- "$walk" && cp -a -- "$file" "$1/$name" && printf '%s\n' "$name" || exit 9
  fi
done || status=$?
cd / && rm -rf -- "$2"
exit $status"#;
const PREPARE: &str =
    r#"mkdir -p -- "$1" || { echo "Could not prepare the workspace folder." >&2; exit 5; }"#;
pub(super) const SERVER_CONTAINED: &str = "A command that is limited to no internet or to package registries needs the desktop app's private computer. On a self-hosted server every command can use the internet and needs a card.";
pub const NO_ANSWER: &str = "The workspace did not answer";

const GUARD: &str = r#"root=$1
target=$(readlink -f "$2") || { echo "No file or folder exists at $2." >&2; exit 5; }
case "$target" in "$root"|"$root"/*) ;; *) echo "The path is outside this chat workspace." >&2; exit 6 ;; esac"#;

const EXISTS: &str =
    r#"[ -e "$target" ] || { echo "No file or folder exists at $target." >&2; exit 7; }"#;

const FILE: &str = r#"[ -e "$target" ] || { echo "No file exists at $target." >&2; exit 7; }
[ -f "$target" ] || { echo "That path is a folder, not a file: $target." >&2; exit 7; }"#;

const PATTERN: &str = r#"printf '\n' | grep -e "$3" >/dev/null 2>&1
[ $? -le 1 ] || { echo "The pattern is not a valid regular expression. Escape its special characters to find them as text." >&2; exit 4; }"#;

const READ_AWK: &str = r#"awk -v first="$3" -v last="$4" -v bom="$(printf '\357\273\277')" '
NR == 1 && index($0, bom) == 1 { $0 = substr($0, length(bom) + 1) }
NR >= first && NR <= last { printf "%d\t%s\n", NR, $0 }
END {
    if (NR < first) printf "[The file has %d lines, so there is nothing from line %d.]\n", NR, first
    else if (NR > last) printf "[Lines %d to %d of %d. Read from start %d for more.]\n", first, last, NR, last + 1
}'"#;

const LIMITED: &str = r#"awk -v most="$4" '
NR <= most { print }
END {
    if (NR == 0) print "[Nothing matched.]"
    else if (NR > most) printf "[%d more were left out. Narrow the pattern or the folder.]\n", NR - most
}'"#;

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
        sys.stderr.write("No file exists at %s.\n" % sys.argv[2])
        sys.exit(7)
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
        sys.stderr.write("No file exists at %s.\n" % sys.argv[2])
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
    if name.lower().endswith(".csv") and not updated.isascii() and not updated.startswith("\ufeff"):
        updated = "\ufeff" + updated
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
        code = process.wait(timeout=int(sys.argv[3]))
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
sys.exit(code if code >= 0 else 128 - code)
' "$1" "$2" "$3""#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    None,
    Registries,
    Full,
}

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
        network: Network,
        keep: bool,
    },
    Export {
        path: &'a str,
        max_bytes: u64,
    },
    Chunk {
        path: &'a str,
        offset: u64,
        length: u64,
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

pub(super) struct Target {
    pub docker: super::DockerTransport,
    pub container: String,
    pub root: String,
    pub identity: String,
}

impl Target {
    pub(super) fn prepare_folder(&self) -> Result<(), String> {
        let mkdir = self.docker.run(
            &[
                "exec",
                "-u",
                "node",
                "-w",
                "/var/tmp",
                self.container.as_str(),
                "/bin/mkdir",
                "-p",
                self.root.as_str(),
            ],
            Duration::from_secs(8),
            false,
        )?;
        if mkdir.success() {
            Ok(())
        } else {
            Err(clip(
                &format!(
                    "Could not prepare the workspace folder: {}",
                    mkdir.combined()
                ),
                1_000,
            ))
        }
    }
}

impl RuntimeManager {
    pub(super) fn workspace_target(&self, thread: &str) -> Result<Target, String> {
        if !self.wait_until_started(super::START_PATIENCE) {
            return Err("The private computer is not ready yet.".to_string());
        }
        if !valid_thread(thread) {
            return Err("The workspace thread ID is invalid.".to_string());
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
        Ok(Target {
            docker,
            container,
            root: format!("/workspace/{thread}"),
            identity,
        })
    }

    pub fn run_workspace(
        &self,
        thread: &str,
        query: WorkspaceQuery<'_>,
        timeout: Duration,
    ) -> Result<String, String> {
        if let Some(path) = query_path(&query).filter(|path| windows_host_path(path)) {
            return Err(format!(
                "That path ({}) is on the Windows host, not in the private Linux workspace. Use the files tool to access files on the owner's computer.",
                path.trim()
            ));
        }
        let target = self.workspace_target(thread)?;
        let docker = &target.docker;
        let (container, root) = (target.container.clone(), target.root.clone());

        let contained = matches!(
            query,
            WorkspaceQuery::Bash {
                network: Network::None | Network::Registries,
                ..
            }
        );
        let offline = match &query {
            WorkspaceQuery::Bash { .. } => contained,
            WorkspaceQuery::Read { path, .. } => {
                document_kind(path).is_some() && !docker.is_server()
            }
            WorkspaceQuery::Write { path, .. } => made_kind(path) && !docker.is_server(),
            _ => false,
        };
        if docker.is_server() && contained {
            return Err(SERVER_CONTAINED.to_string());
        }
        if offline {
            target.prepare_folder()?;
        }

        let WorkspaceInvocation {
            script,
            args,
            input,
        } = render(&query, &root)?;
        let script = format!("{PREPARE}\n{script}");
        let mut guarded = None;
        let mut command = if offline {
            let writable = matches!(
                query,
                WorkspaceQuery::Bash { .. } | WorkspaceQuery::Write { .. }
            );
            let network = match &query {
                WorkspaceQuery::Bash {
                    network: Network::Registries,
                    ..
                } => NetworkOptions::Registries,
                _ => NetworkOptions::None,
            };
            let (arguments, scoped) = offline_container(&target, thread, writable, network)?;
            if matches!(query, WorkspaceQuery::Bash { keep: true, .. }) {
                let folder = if scoped {
                    root.clone()
                } else {
                    "/workspace".to_string()
                };
                guarded = Some((folder, format!("{KEEP_FOLDER}/{}", crate::util::uuid())));
            }
            arguments
        } else {
            [
                "exec", "-i", "-u", "node", "-w", "/var/tmp", &container, "/bin/sh",
            ]
            .map(String::from)
            .to_vec()
        };
        command.extend(["-c".to_string(), script, "nod".to_string()]);
        command.extend(args);
        if let Some((folder, copy)) = &guarded {
            guard_files(
                docker,
                &container,
                KEEP,
                &[&KEEP_KIB.to_string(), folder, copy],
                "Could not protect the workspace files, so the command did not run",
            )?;
        }
        let refs: Vec<&str> = command.iter().map(String::as_str).collect();
        let timeout = match &query {
            WorkspaceQuery::Bash { .. } => Duration::from_secs(BASH_SECONDS + 5),
            WorkspaceQuery::Read { path, .. } if document_kind(path).is_some() => {
                Duration::from_secs(DOCUMENT_SECONDS)
            }
            WorkspaceQuery::Write { path, .. } if made_kind(path) => {
                Duration::from_secs(MAKE_SECONDS)
            }
            WorkspaceQuery::Copy { .. }
            | WorkspaceQuery::Export { .. }
            | WorkspaceQuery::Chunk { .. } => timeout.min(Duration::from_secs(60)),
            _ => timeout.min(Duration::from_secs(20)),
        };
        let ran = docker.run_with_input(&refs, input.as_deref(), timeout, false);
        let restored = match &guarded {
            Some((folder, copy)) => guard_files(
                docker,
                &container,
                RESTORE,
                &[folder, copy],
                "The command ran, but Nod could not put back files it may have removed",
            )?,
            None => String::new(),
        };
        let mut output = ran?;
        if contained && output.code != Some(DOCKER_FAILED) {
            output.stderr.clear();
        }
        if output.timed_out {
            return Err(format!(
                "{NO_ANSWER} within {} seconds. The step may still be running, so check its result before repeating it.",
                timeout.as_secs()
            ));
        }
        if !output.success() {
            return Err(with_restored(failure_message(&query, &output), &restored));
        }
        if matches!(
            query,
            WorkspaceQuery::Export { .. } | WorkspaceQuery::Chunk { .. }
        ) {
            return Ok(output.stdout);
        }
        if matches!(
            query,
            WorkspaceQuery::Find { .. } | WorkspaceQuery::Grep { .. }
        ) {
            return Ok(clip(
                &relative_results(&output.stdout, thread),
                OUTPUT_CHARS,
            ));
        }
        Ok(with_restored(clip(&output.stdout, OUTPUT_CHARS), &restored))
    }

    pub fn read_workspace_file(
        &self,
        thread: &str,
        path: &str,
        most: usize,
    ) -> Result<Vec<u8>, String> {
        #[cfg(test)]
        if let Some(files) = self
            .workspace_files
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
        {
            let bytes = files
                .get(path)
                .cloned()
                .ok_or_else(|| format!("No file exists at {path}."))?;
            if bytes.len() > most {
                return Err(format!(
                    "The file is {} bytes, larger than the limit of {most}.",
                    bytes.len()
                ));
            }
            return Ok(bytes);
        }
        let mut bytes: Vec<u8> = Vec::new();
        let mut size: Option<u64> = None;
        loop {
            let offset = bytes.len() as u64;
            let answer = self.run_workspace(
                thread,
                WorkspaceQuery::Chunk {
                    path,
                    offset,
                    length: CHUNK_BYTES,
                },
                Duration::from_secs(60),
            )?;
            let (first, rest) = answer
                .split_once('\n')
                .ok_or_else(|| "The workspace answered with an unreadable file.".to_string())?;
            let total: u64 = first
                .trim()
                .parse()
                .map_err(|_| "The workspace answered with an unreadable file size.".to_string())?;
            if size.is_some_and(|known| known != total) {
                return Err("The file changed while it was being read.".to_string());
            }
            if total as usize > most {
                return Err(format!(
                    "The file is {total} bytes, larger than the limit of {most}."
                ));
            }
            size = Some(total);
            let piece = crate::util::base64_decode(rest.trim())
                .ok_or_else(|| "The workspace answered with an unreadable file.".to_string())?;
            if piece.is_empty() && offset < total {
                return Err("The workspace stopped before the whole file was read.".to_string());
            }
            bytes.extend_from_slice(&piece);
            if bytes.len() as u64 >= total {
                bytes.truncate(total as usize);
                return Ok(bytes);
            }
        }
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
        #[cfg(test)]
        if let Ok(mut slot) = self.workspace_files.lock()
            && let Some(files) = slot.as_mut()
        {
            files.insert(path.clone(), content.to_vec());
            return Ok(path);
        }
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

fn render(query: &WorkspaceQuery<'_>, root: &str) -> Result<WorkspaceInvocation, String> {
    let (script, args, input) = match query {
        WorkspaceQuery::List { path } => (
            format!("{GUARD}\n{EXISTS}\nls -la \"$target\""),
            vec![target(root, path)?],
            None,
        ),
        WorkspaceQuery::Read { path, start, end } => {
            let start = (*start).max(1);
            let end = (*end).max(start).min(start.saturating_add(999));
            let mut args = vec![target(root, path)?, start.to_string(), end.to_string()];
            let (script, input) = match document_kind(path) {
                Some(kind) => {
                    args.push(kind.to_string());
                    (
                        format!("{GUARD}\n{FILE}\n{}", document_script()),
                        Some(EXTRACT.as_bytes().to_vec()),
                    )
                }
                None => (format!("{GUARD}\n{FILE}\n{READ_AWK} \"$target\""), None),
            };
            (script, args, input)
        }
        WorkspaceQuery::Find { path, pattern } => (
            format!(
                "{GUARD}\n{EXISTS}\nfind \"$target\" -maxdepth {FIND_DEPTH} -type f -name \"$3\" 2>/dev/null | sort | {LIMITED}"
            ),
            vec![
                target(root, path)?,
                safe_pattern(pattern)?,
                FIND_LIMIT.to_string(),
            ],
            None,
        ),
        WorkspaceQuery::Grep {
            path,
            pattern,
            limit,
        } => (
            format!(
                "{GUARD}\n{EXISTS}\n{PATTERN}\ngrep -rIn -e \"$3\" \"$target\" 2>/dev/null | {LIMITED}"
            ),
            vec![
                target(root, path)?,
                safe_pattern(pattern)?,
                (*limit).clamp(1, 200).to_string(),
            ],
            None,
        ),
        WorkspaceQuery::Write { path, content } => {
            if content.len() > WRITE_BYTES {
                return Err(format!(
                    "The text is {} bytes; one write takes at most {WRITE_BYTES}. Split it into smaller files.",
                    content.len()
                ));
            }
            (
                if made_kind(path) {
                    make_script()
                } else {
                    WRITE.to_string()
                },
                vec![file_path(path)?],
                Some(if made_kind(path) {
                    made_input(content)
                } else {
                    written_input(path, content)
                }),
            )
        }
        WorkspaceQuery::Edit { path, old, new } => {
            if old.is_empty() {
                return Err("Give the exact text to replace in old.".to_string());
            }
            if old.len() > EDIT_CHARS || new.len() > EDIT_CHARS {
                return Err(format!(
                    "The old and new text of one edit take at most {EDIT_CHARS} bytes each. Make several smaller edits."
                ));
            }
            let input = serde_json::json!({ "old": old, "new": new }).to_string();
            (
                EDIT.to_string(),
                vec![file_path(path)?],
                Some(input.into_bytes()),
            )
        }
        WorkspaceQuery::Copy { path, content } => {
            if content.len() > COPY_BYTES {
                return Err(format!(
                    "The file is {} bytes; the workspace takes at most {COPY_BYTES} per file.",
                    content.len()
                ));
            }
            (
                WRITE.to_string(),
                vec![file_path(path)?],
                Some(content.to_vec()),
            )
        }
        WorkspaceQuery::Export { path, max_bytes } => (
            format!(
                "{GUARD}\n{FILE}\nsize=$(wc -c < \"$target\")\n[ \"$size\" -le \"$3\" ] || {{ echo \"The file is $size bytes, larger than the limit of $3.\" >&2; exit 10; }}\nbase64 -w0 \"$target\""
            ),
            vec![
                format!("{root}/{}", file_path(path)?),
                max_bytes.to_string(),
            ],
            None,
        ),
        WorkspaceQuery::Chunk {
            path,
            offset,
            length,
        } => (
            format!(
                "{GUARD}\n{FILE}\nprintf '%s\\n' \"$(wc -c < \"$target\" | tr -d ' ')\"\ntail -c +$(( $3 + 1 )) \"$target\" | head -c \"$4\" | base64 -w0"
            ),
            vec![
                format!("{root}/{}", file_path(path)?),
                offset.to_string(),
                length.to_string(),
            ],
            None,
        ),
        WorkspaceQuery::Remove { path } => (
            format!("{GUARD}\n[ -f \"$target\" ] && rm -f -- \"$target\"; exit 0"),
            vec![format!("{root}/{}", file_path(path)?)],
            None,
        ),
        WorkspaceQuery::Bash { command, .. } => {
            let command = command.trim();
            if command.is_empty() {
                return Err("Give the shell command to run.".to_string());
            }
            if command.len() > COMMAND_BYTES {
                return Err(format!(
                    "The command is {} bytes; one command takes at most {COMMAND_BYTES}. Write a script file and run it.",
                    command.len()
                ));
            }
            if command.contains('\0') {
                return Err("The command contains a null character.".to_string());
            }
            (
                BASH.to_string(),
                vec![command.to_string(), BASH_SECONDS.to_string()],
                None,
            )
        }
    };
    Ok(WorkspaceInvocation {
        script,
        args: std::iter::once(root.to_string()).chain(args).collect(),
        input,
    })
}

fn document_kind(path: &str) -> Option<&'static str> {
    let name = path.trim().rsplit(['/', '\\']).next().unwrap_or_default();
    let (_, extension) = name.rsplit_once('.')?;
    ["pdf", "docx", "xlsx", "pptx"]
        .into_iter()
        .find(|kind| extension.eq_ignore_ascii_case(kind))
}

fn made_kind(path: &str) -> bool {
    let name = path.trim().rsplit(['/', '\\']).next().unwrap_or_default();
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        ["pdf", "docx", "xlsx"]
            .into_iter()
            .any(|kind| extension.eq_ignore_ascii_case(kind))
    })
}

fn written_input(path: &str, content: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(content.len() + UTF8_BOM.len());
    if path.trim().to_ascii_lowercase().ends_with(".csv")
        && !content.is_ascii()
        && !content.starts_with('\u{feff}')
    {
        bytes.extend_from_slice(UTF8_BOM);
    }
    bytes.extend_from_slice(content.as_bytes());
    bytes
}

fn made_input(content: &str) -> Vec<u8> {
    let mut input = MAKE.as_bytes().to_vec();
    input.extend_from_slice(b"\0INPUT\0");
    input.extend_from_slice(content.as_bytes());
    input
}

fn make_script() -> String {
    format!(
        "out=$(mktemp) || {{ echo \"Could not prepare a temporary file.\" >&2; exit 5; }}\ninfo=$(mktemp) || {{ echo \"Could not prepare a temporary file.\" >&2; exit 5; }}\ntrap 'rm -f \"$out\" \"$info\"' EXIT\ntimeout {} python3 -I -c \"{MAKE_BOOT}\" \"$2\" \"$out\" \"$info\" \"$1/$2\" || exit $?\n{WRITE} < \"$out\"\ncat \"$info\"",
        MAKE_SECONDS - 5
    )
}

fn document_script() -> String {
    format!(
        "out=$(mktemp) || {{ echo \"Could not prepare a temporary file.\" >&2; exit 5; }}\ntrap 'rm -f \"$out\"' EXIT\ntimeout 40 python3 -I - \"$5\" \"$target\" >\"$out\" || exit $?\n{READ_AWK} \"$out\""
    )
}

fn guard_files(
    docker: &super::DockerTransport,
    container: &str,
    script: &str,
    args: &[&str],
    failed: &str,
) -> Result<String, String> {
    let mut command = vec![
        "exec",
        "-u",
        "node",
        "-e",
        SYSTEM_PATH,
        "-w",
        "/var/tmp",
        container,
        "/bin/sh",
        "-c",
        script,
        "nod",
    ];
    command.extend(args);
    let output = docker.run(&command, Duration::from_secs(60), false)?;
    if !output.success() {
        return Err(clip(&format!("{failed}: {}", output.combined()), 1_000));
    }
    Ok(output.stdout)
}

fn with_restored(shown: String, restored: &str) -> String {
    let names: Vec<&str> = restored.lines().filter(|line| !line.is_empty()).collect();
    if names.is_empty() {
        return shown;
    }
    format!(
        "{shown}\n[Nod put back {} file(s) this command removed: {}. A command that runs without a card never removes files. If the owner asked for exactly that removal, run it with removesFiles set to true so they can allow it.]",
        names.len(),
        clip(&names.join(", "), 600)
    )
}

pub(super) enum NetworkOptions {
    None,
    Registries,
}

pub(super) const STEP_LABEL: &str = "io.nod.step-thread";

pub(super) struct Contained {
    pub thread: String,
    pub options: Vec<String>,
    pub volumes: Vec<String>,
    pub image: String,
    pub scoped: bool,
}

fn offline_container(
    target: &Target,
    thread: &str,
    writable: bool,
    network: NetworkOptions,
) -> Result<(Vec<String>, bool), String> {
    let contained = contained_container(target, thread, writable)?;
    let network = match network {
        NetworkOptions::None => vec!["--network".to_string(), "none".to_string()],
        NetworkOptions::Registries => {
            super::registries::ensure(&target.docker, &contained.image, &target.identity)?;
            super::registries::container_options(&target.identity)
        }
    };
    Ok(foreground_arguments(contained, &network))
}

pub(super) fn contained_container(
    target: &Target,
    thread: &str,
    writable: bool,
) -> Result<Contained, String> {
    let docker = &target.docker;
    let output = docker.run(
        &[
            "inspect",
            "-f",
            "{{.Image}} {{.HostConfig.Memory}} {{.HostConfig.NanoCpus}}{{range .Mounts}} {{.Type}}|{{.Name}}|{{.Source}}|{{.Destination}}{{end}}",
            target.container.as_str(),
        ],
        Duration::from_secs(8),
        false,
    )?;
    if !output.success() {
        return Err(clip(
            &format!(
                "Could not prepare a contained command: {}",
                output.combined()
            ),
            1_000,
        ));
    }
    let subpaths = docker
        .run(
            &["version", "--format", "{{.Server.APIVersion}}"],
            Duration::from_secs(8),
            false,
        )
        .ok()
        .filter(|version| version.success())
        .is_some_and(|version| volume_subpaths(version.stdout.trim()));
    contained(&output.stdout, &target.root, thread, subpaths, writable)
}

fn volume_subpaths(api_version: &str) -> bool {
    let mut parts = api_version.split('.').map(|part| part.parse::<u32>());
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= SUBPATH_API,
        _ => false,
    }
}

fn foreground_arguments(contained: Contained, network: &[String]) -> (Vec<String>, bool) {
    let mut arguments: Vec<String> = [
        "run",
        "--rm",
        "-i",
        "--init",
        "--label",
        super::LABEL_MANAGED_BY,
    ]
    .map(String::from)
    .to_vec();
    arguments.extend([
        "--label".to_string(),
        format!("{STEP_LABEL}={}", contained.thread),
    ]);
    arguments.extend(network.iter().cloned());
    arguments.extend(contained.options);
    arguments.extend(["--entrypoint", "/bin/sh"].map(String::from));
    arguments.extend(contained.volumes);
    arguments.push(contained.image);
    (arguments, contained.scoped)
}

#[cfg(test)]
fn offline_arguments(
    limits: &str,
    root: &str,
    thread: &str,
    subpaths: bool,
    writable: bool,
    network: &[String],
) -> Result<(Vec<String>, bool), String> {
    Ok(foreground_arguments(
        contained(limits, root, thread, subpaths, writable)?,
        network,
    ))
}

fn contained(
    limits: &str,
    root: &str,
    thread: &str,
    subpaths: bool,
    writable: bool,
) -> Result<Contained, String> {
    let fields: Vec<&str> = limits.split_whitespace().collect();
    let [image, memory, nano_cpus, ref mounts @ ..] = fields[..] else {
        return Err(
            "Could not prepare a contained command: the workspace limits are missing.".to_string(),
        );
    };
    let (Ok(memory), Ok(nano_cpus)) = (memory.parse::<u64>(), nano_cpus.parse::<u64>()) else {
        return Err(
            "Could not prepare a contained command: the workspace limits are not numbers."
                .to_string(),
        );
    };
    let cpus = format!("{:.2}", nano_cpus as f64 / 1e9);
    let memory = memory.to_string();
    let read_only = if writable { "" } else { ":ro" };
    let mut volumes = Vec::new();
    let mut workspace = false;
    let mut scoped = false;
    for mount in mounts {
        let [kind, name, source, destination] = mount.split('|').collect::<Vec<_>>()[..] else {
            return Err(
                "Could not prepare a contained command: a workspace folder is missing.".to_string(),
            );
        };
        if destination == "/workspace" {
            workspace = true;
            if kind == "volume" && subpaths && !name.contains(',') {
                scoped = true;
                volumes.push("--mount".to_string());
                volumes.push(format!(
                    "type=volume,src={name},dst={root},volume-subpath={thread}{}",
                    if writable { "" } else { ",readonly" }
                ));
            } else if kind != "volume" {
                scoped = true;
                volumes.push("--volume".to_string());
                volumes.push(format!("{source}/{thread}:{root}{read_only}"));
            } else {
                volumes.push("--volume".to_string());
                volumes.push(format!("{name}:{destination}{read_only}"));
            }
            continue;
        }
        let from = if kind == "volume" { name } else { source };
        volumes.push("--volume".to_string());
        volumes.push(format!("{from}:{destination}:ro"));
    }
    if !workspace {
        return Err(
            "Could not prepare a contained command: the workspace folder is missing.".to_string(),
        );
    }
    let options: Vec<String> = [
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges:true",
        "--pids-limit",
        "512",
        "--memory",
        &memory,
        "--memory-swap",
        &memory,
        "--cpus",
        &cpus,
        "-u",
        "node",
        "-w",
        root,
        "-e",
        OFFLINE_PATH,
        "-e",
        &format!("HOME={OFFLINE_HOME}"),
        "--tmpfs",
        &format!("{OFFLINE_HOME}:uid=1000,gid=1000,mode=700,size=256m"),
    ]
    .map(String::from)
    .to_vec();
    Ok(Contained {
        thread: thread.to_string(),
        options,
        volumes,
        image: image.to_string(),
        scoped,
    })
}

fn relative_results(stdout: &str, thread: &str) -> String {
    let root = format!("/workspace/{thread}/");
    stdout
        .lines()
        .map(|line| line.strip_prefix(&root).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn failure_message(query: &WorkspaceQuery<'_>, output: &super::wsl::CommandOutput) -> String {
    let shown = clip(&output.combined(), FAILURE_CHARS);
    let code = output.code.map_or("no exit code".to_string(), |code| {
        format!("exit code {code}")
    });
    if matches!(query, WorkspaceQuery::Bash { .. }) {
        let ended = match output.code {
            Some(124) => format!(
                "The command was stopped after {BASH_SECONDS} seconds ({code}). Run longer work in smaller steps."
            ),
            _ => format!("The command ended with {code}."),
        };
        return if shown.is_empty() {
            format!("{ended} It printed nothing.")
        } else {
            format!("{ended}\n{shown}")
        };
    }
    if shown.is_empty() {
        format!("The workspace step failed with {code}.")
    } else {
        shown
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
        | WorkspaceQuery::Chunk { path, .. }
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

fn target(root: &str, path: &str) -> Result<String, String> {
    let path = relative_path(path)?;
    if path == "." {
        Ok(root.to_string())
    } else {
        Ok(format!("{root}/{path}"))
    }
}

fn file_path(value: &str) -> Result<String, String> {
    match relative_path(value)?.as_str() {
        "." => Err("Give the path of a file inside this chat's workspace.".to_string()),
        path => Ok(path.to_string()),
    }
}

fn relative_path(value: &str) -> Result<String, String> {
    let value = value.trim().replace('\\', "/");
    if value.is_empty() {
        return Ok(".".to_string());
    }
    if value.starts_with('/') {
        return Err(
            "Use a path relative to this chat's workspace, without a leading slash.".to_string(),
        );
    }
    let mut parts = Vec::new();
    for part in value.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(
                "The workspace path must stay inside this chat, so it cannot contain \"..\"."
                    .to_string(),
            );
        }
        if part.starts_with('-') {
            return Err("A file or folder name here cannot start with a dash.".to_string());
        }
        if part.chars().any(char::is_control) {
            return Err("The path contains a control character.".to_string());
        }
        if part.len() > NAME_BYTES {
            return Err(format!(
                "A file or folder name takes at most {NAME_BYTES} bytes."
            ));
        }
        parts.push(part);
    }
    if parts.is_empty() {
        Ok(".".to_string())
    } else {
        Ok(parts.join("/"))
    }
}

fn safe_pattern(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 200
        || value.contains('\0')
        || value.contains('\n')
        || value.contains('\r')
    {
        return Err("Give a search pattern of 1 to 200 bytes on one line.".to_string());
    }
    Ok(value.to_string())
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
    if let Some(at) = clipped.rfind(char::is_whitespace)
        && clipped[at..].chars().count() <= WORD_TAIL
    {
        clipped.truncate(at);
    }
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
        assert_eq!(relative_path(".").as_deref(), Ok("."));
        assert_eq!(relative_path("notes/a.txt").as_deref(), Ok("notes/a.txt"));
        assert_eq!(
            relative_path("./notes//a.txt").as_deref(),
            Ok("notes/a.txt")
        );
        assert_eq!(
            relative_path("notes/report (1)+\u{0645}.pdf").as_deref(),
            Ok("notes/report (1)+\u{0645}.pdf")
        );
        assert!(relative_path("../secret").is_err());
        assert!(relative_path("notes/../../secret").is_err());
        assert!(relative_path("notes\\..\\..\\secret").is_err());
        assert!(relative_path("/etc/passwd").is_err());
        assert!(relative_path("-rf").is_err());
        assert!(relative_path("notes/-rf").is_err());
        assert!(relative_path("a/\0b").is_err());
        assert!(relative_path("a\nb").is_err());
        assert!(relative_path(&"a".repeat(NAME_BYTES + 1)).is_err());
    }

    #[test]
    fn found_paths_can_be_read_back_as_they_are() {
        let shown = relative_results(
            "/workspace/t1/notes/a.txt:3:/workspace/t1/b\n[Nothing matched.]\n",
            "t1",
        );
        assert_eq!(shown, "notes/a.txt:3:/workspace/t1/b\n[Nothing matched.]");
    }

    fn none() -> Vec<String> {
        vec!["--network".to_string(), "none".to_string()]
    }

    const LIMITS: &str = "sha256:abc 1073741824 1500000000 volume|ws-files|/var/lib/x|/workspace volume|ws-tools|/var/lib/y|/home/node";

    #[test]
    fn a_command_without_internet_keeps_the_workspace_limits_and_a_private_home() {
        let (made, scoped) = offline_arguments(LIMITS, "/workspace/t1", "t1", true, true, &none())
            .expect("arguments");
        assert!(scoped);
        let shown = made.join(" ");
        for kept in [
            "--network none",
            "--cap-drop ALL",
            "no-new-privileges:true",
            "--memory 1073741824",
            "--cpus 1.50",
            "-u node",
            "--mount type=volume,src=ws-files,dst=/workspace/t1,volume-subpath=t1",
            "--volume ws-tools:/home/node:ro",
            "-e HOME=/tmp/nod-home",
            "--tmpfs /tmp/nod-home:uid=1000,gid=1000,mode=700,size=256m",
        ] {
            assert!(shown.contains(kept), "{kept}: {shown}");
        }
        assert!(shown.contains(":/home/node/.local/bin "), "{shown}");
        assert!(!shown.contains("ws-files:/workspace"), "{shown}");
        assert_eq!(made.last().unwrap(), "sha256:abc");
        for broken in ["", "sha256:abc", "sha256:abc many 1", "sha256:abc 1 1"] {
            assert!(offline_arguments(broken, "/workspace/t1", "t1", true, true, &none()).is_err());
        }
    }

    #[test]
    fn a_command_mounts_only_its_own_folder_when_the_engine_can_and_the_whole_workspace_otherwise()
    {
        let (older, scoped) =
            offline_arguments(LIMITS, "/workspace/t1", "t1", false, true, &none())
                .expect("arguments");
        assert!(!scoped);
        assert!(
            older
                .join(" ")
                .contains("--volume ws-files:/workspace --volume ws-tools")
        );
        let (reading, _) = offline_arguments(LIMITS, "/workspace/t1", "t1", true, false, &none())
            .expect("arguments");
        assert!(reading.join(" ").contains("volume-subpath=t1,readonly"));
        let bound = "sha256:abc 1 1 bind||/srv/ws|/workspace volume|ws-tools|/var/lib/y|/home/node";
        let (made, scoped) = offline_arguments(bound, "/workspace/t1", "t1", false, true, &none())
            .expect("arguments");
        assert!(scoped);
        assert!(
            made.join(" ")
                .contains("--volume /srv/ws/t1:/workspace/t1 ")
        );
        assert!(volume_subpaths("1.45") && volume_subpaths("1.51") && volume_subpaths("2.0"));
        assert!(!volume_subpaths("1.44") && !volume_subpaths("") && !volume_subpaths("new"));
    }

    #[test]
    fn only_pdf_and_office_files_are_read_through_the_fixed_extraction() {
        for (path, kind) in [
            ("attachments/a1-Report.PDF", Some("pdf")),
            ("notes\\memo.docx", Some("docx")),
            ("sheet.xlsx", Some("xlsx")),
            ("deck.pptx", Some("pptx")),
            ("notes.md", None),
            ("pdf", None),
            ("old.doc", None),
        ] {
            assert_eq!(document_kind(path), kind, "{path}");
        }
        let plain = render(
            &WorkspaceQuery::Read {
                path: "notes.md",
                start: 1,
                end: 400,
            },
            "/workspace/t1",
        )
        .unwrap();
        assert_eq!(plain.args.len(), 4);
        assert!(!plain.script.contains("python3"));
        let pdf = render(
            &WorkspaceQuery::Read {
                path: "a.pdf",
                start: 1,
                end: 400,
            },
            "/workspace/t1",
        )
        .unwrap();
        assert_eq!(
            pdf.args,
            vec!["/workspace/t1", "/workspace/t1/a.pdf", "1", "400", "pdf"]
        );
        assert!(pdf.script.contains("python3 -I -") && pdf.script.contains("timeout 40"));
        assert_eq!(pdf.input.as_deref(), Some(EXTRACT.as_bytes()));
        assert!(!pdf.script.contains("import "));
    }

    #[test]
    fn word_pdf_and_sheet_files_are_made_by_the_fixed_converter_not_a_model_command() {
        for (path, made) in [
            ("report.docx", true),
            ("out/Report.PDF", true),
            ("sheet.xlsx", true),
            ("notes.md", false),
            ("docx", false),
        ] {
            assert_eq!(made_kind(path), made, "{path}");
        }
        let invocation = render(
            &WorkspaceQuery::Write {
                path: "report.docx",
                content: "# Title",
            },
            "/workspace/t1",
        )
        .unwrap();
        assert_eq!(invocation.args, vec!["/workspace/t1", "report.docx"]);
        assert!(invocation.script.contains("timeout 95 python3 -I -c"));
        let input = invocation.input.as_deref().unwrap();
        assert!(input.starts_with(MAKE.as_bytes()));
        assert!(input.ends_with(b"\0INPUT\0# Title"));
        let command_line: usize = [
            "docker",
            "exec",
            "-i",
            "-u",
            "node",
            "-w",
            "/var/tmp",
            "container",
            "/bin/sh",
            "-c",
            "nod",
        ]
        .iter()
        .chain(
            invocation
                .args
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .iter(),
        )
        .map(|part| part.len() + 3)
        .sum::<usize>()
            + invocation.script.len();
        assert!(
            command_line < 6_000,
            "the make command line is {command_line} characters, near the Windows limit of 32,767 once the program is inside it"
        );
        assert!(!MAKE.contains('\0'));
        let plain = render(
            &WorkspaceQuery::Write {
                path: "notes.md",
                content: "x",
            },
            "/workspace/t1",
        )
        .unwrap();
        assert!(!plain.script.contains("timeout"));
    }

    #[test]
    fn a_csv_with_non_ascii_text_gets_one_byte_order_mark_so_excel_reads_it() {
        let sent = |path: &str, content: &str| {
            render(&WorkspaceQuery::Write { path, content }, "/workspace/t1")
                .unwrap()
                .input
                .unwrap()
        };
        let mark = [0xEF, 0xBB, 0xBF];
        assert_eq!(
            sent("a.csv", "name\n\u{639}\u{644}\u{64a}\n"),
            [&mark[..], "name\n\u{639}\u{644}\u{64a}\n".as_bytes()].concat()
        );
        assert_eq!(sent("Sales.CSV", "\u{e9}\n")[..3], mark);
        assert_eq!(
            sent("a.csv", "\u{feff}name\n\u{639}\u{644}\u{64a}\n")[..3],
            mark
        );
        assert_ne!(
            sent("a.csv", "\u{feff}name\n\u{639}\u{644}\u{64a}\n")[3..6],
            mark
        );
        assert_eq!(sent("a.csv", "name,total\n"), b"name,total\n");
        assert_eq!(
            sent("a.md", "\u{639}\u{644}\u{64a}"),
            "\u{639}\u{644}\u{64a}".as_bytes()
        );
        let read = render(
            &WorkspaceQuery::Read {
                path: "a.csv",
                start: 1,
                end: 400,
            },
            "/workspace/t1",
        )
        .unwrap();
        assert!(read.script.contains("index($0, bom) == 1"));
    }

    fn python() -> Option<&'static str> {
        ["python3", "python"].into_iter().find(|name| {
            std::process::Command::new(name)
                .args(["-I", "-c", "print(7)"])
                .output()
                .is_ok_and(|output| output.stdout.starts_with(b"7"))
        })
    }

    fn run_python(python: &str, args: &[&str], input: &[u8]) -> std::process::Output {
        use std::io::Write;
        let mut child = std::process::Command::new(python)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    #[test]
    fn a_workbook_nod_made_is_rewritten_with_its_formulas_and_any_other_workbook_is_refused() {
        let Some(python) = python() else {
            return;
        };
        let folder = std::env::temp_dir().join(format!("nod-xlsx-{}", crate::util::uuid()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = |name: &str| folder.join(name).to_string_lossy().to_string();
        let make = |content: &str, target: &str, existing: &str| {
            let (out, info) = (path(target), path("info.txt"));
            let mut args = vec!["-I", "-c", MAKE_BOOT, "book.xlsx", &out, &info];
            if !existing.is_empty() {
                args.push(existing);
            }
            run_python(python, &args, &made_input(content))
        };
        let read = |target: &str| {
            let output = run_python(
                python,
                &["-I", "-", "xlsx", &path(target)],
                EXTRACT.as_bytes(),
            );
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
        };

        assert!(
            make("name,total\n007,=B1*2\n\n9,1\n", "made.xlsx", "")
                .status
                .success()
        );
        assert_eq!(
            read("made.xlsx"),
            "[Sheet: Sheet1]\nname\ttotal\n007\t=B1*2\n\n9\t1\n"
        );

        let again = make("name,total\n007,=B1*3\n", "again.xlsx", &path("made.xlsx"));
        assert!(again.status.success(), "{again:?}");
        assert!(read("again.xlsx").contains("=B1*3"));

        let tampered = path("chart.xlsx");
        let added = run_python(
            python,
            &[
                "-I",
                "-c",
                "import shutil, sys, zipfile; shutil.copy(sys.argv[1], sys.argv[2]); zipfile.ZipFile(sys.argv[2], 'a').writestr('xl/charts/chart1.xml', '<c/>')",
                &path("made.xlsx"),
                &tampered,
            ],
            b"",
        );
        assert!(added.status.success(), "{added:?}");
        let refused = make("a,b\n1,2\n", "never.xlsx", &tampered);
        assert!(!refused.status.success());
        let reason = String::from_utf8_lossy(&refused.stderr).to_string();
        assert!(
            reason.contains("xl/charts/chart1.xml") && reason.contains("under another name"),
            "{reason}"
        );
        assert!(!folder.join("never.xlsx").exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_removed_file_is_reported_only_when_something_was_put_back() {
        assert_eq!(with_restored("done".to_string(), "\n"), "done");
        let told = with_restored("done".to_string(), "a.csv\nnotes/b.md\n");
        assert!(told.starts_with("done\n"));
        assert!(told.contains("put back 2 file(s)"), "{told}");
        assert!(told.contains("a.csv, notes/b.md"), "{told}");
    }

    #[test]
    fn a_failed_command_reports_its_exit_code_and_output() {
        let ended = |code: i32, stdout: &str| super::super::wsl::CommandOutput {
            code: Some(code),
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out: false,
        };
        let command = WorkspaceQuery::Bash {
            command: "test",
            network: Network::Full,
            keep: false,
        };
        assert_eq!(
            failure_message(&command, &ended(1, "")),
            "The command ended with exit code 1. It printed nothing."
        );
        assert!(failure_message(&command, &ended(124, "half")).ends_with("\nhalf"));
        let read = WorkspaceQuery::List { path: "." };
        assert_eq!(
            failure_message(&read, &ended(5, "")),
            "The workspace step failed with exit code 5."
        );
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
            .is_err()
        );
        assert!(
            render(
                &WorkspaceQuery::Write {
                    path: ".",
                    content: "x",
                },
                "/workspace/t1",
            )
            .is_err()
        );
        assert!(
            render(
                &WorkspaceQuery::Write {
                    path: "a.txt",
                    content: &"x".repeat(WRITE_BYTES + 1),
                },
                "/workspace/t1",
            )
            .is_err()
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
            .is_err()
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
    fn a_failed_step_shows_the_cause_without_the_engine_warning_and_is_cut_at_a_word() {
        let output = super::super::wsl::CommandOutput {
            code: Some(1),
            stdout: String::new(),
            stderr: "WARNING: Your kernel does not support swap limit capabilities or the cgroup is not mounted. Memory limited without swap.\nThe workspace file operation failed (no space left): disk full\n".to_string(),
            timed_out: false,
        };
        let shown = failure_message(&WorkspaceQuery::List { path: "." }, &output);
        assert_eq!(
            shown,
            "The workspace file operation failed (no space left): disk full"
        );
        let program = super::super::wsl::CommandOutput {
            code: Some(1),
            stdout: String::new(),
            stderr:
                "WARNING: this platform is unsupported\nWARNING: X does not support Y\nfailed\n"
                    .to_string(),
            timed_out: false,
        };
        let shown = failure_message(&WorkspaceQuery::List { path: "." }, &program);
        assert!(shown.contains("this platform is unsupported"), "{shown}");
        assert!(shown.contains("X does not support Y"), "{shown}");
        let words = "alpha beta gamma ".repeat(10);
        let cut = clip(&words, 30);
        assert!(cut.starts_with("alpha beta gamma alpha beta\n"), "{cut}");
    }

    #[test]
    fn large_output_is_clipped_on_a_character_boundary() {
        let value = "a".repeat(OUTPUT_CHARS + 1);
        let clipped = clip(&value, OUTPUT_CHARS);
        assert!(clipped.chars().count() > OUTPUT_CHARS);
        assert!(clipped.ends_with("[output truncated]"));
    }

    #[test]
    fn the_job_scanner_wrapper_runs_only_scans_and_nothing_that_opens_a_browser_or_a_model() {
        let shell = std::process::Command::new("sh")
            .args(["-c", "true"])
            .output();
        if !shell.is_ok_and(|output| output.status.success()) {
            return;
        }
        let wrapper = include_str!("../../../src/providers/docker/career-ops");
        let refusal = |arguments: &[&str]| {
            let mut all = vec!["-s", "--"];
            all.extend_from_slice(arguments);
            let output = run_python("sh", &all, wrapper.as_bytes());
            assert_eq!(output.status.code(), Some(2), "{arguments:?}");
            String::from_utf8_lossy(&output.stderr).into_owned()
        };
        for (arguments, reason) in [
            (&["pdf", "a.html", "a.pdf"][..], "needs a browser"),
            (&["openai-eval"][..], "runs only its scans"),
            (&["doctor"][..], "runs only its scans"),
            (&["scan", "--verify"][..], "opens posting pages"),
            (&["scan", "--md-out=x"][..], "doesn't take --md-out=x"),
            (&["scan", "--company", "--verify"][..], "needs a value"),
            (&["scan:full", "--liveness"][..], "opens posting pages"),
            (&["scan:full", "--ats", "workday"][..], "not workday"),
            (
                &["scan", "--json"][..],
                "only inside a Nod workspace folder",
            ),
        ] {
            let said = refusal(arguments);
            assert!(said.contains(reason), "{arguments:?}: {said}");
        }
    }
}
