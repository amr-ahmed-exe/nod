use super::RuntimeManager;
use super::workspace::{
    KEEP, KEEP_FOLDER, KEEP_KIB, Network, RESTORE, STEP_LABEL, Target, contained_container,
};
use chrono::{DateTime, Utc};
use std::sync::Arc;
use std::time::Duration;

pub const SERVER_BACKGROUND: &str = "A background command needs the desktop app's private computer. The self-hosted server's Docker access allows only commands in its two containers.";
pub const CAP_SECONDS: u64 = 15 * 60;
pub const MOST_RUNNING: usize = 2;
const MOST_LISTED: usize = 5;
const TAIL_LINES: &str = "200";
const TAIL_CHARS: usize = 8_000;
const COMMAND_BYTES: usize = 4_000;
const JOB_LABEL: &str = "io.nod.job=true";
const THREAD_LABEL: &str = "io.nod.job-thread";
const NAME_PREFIX: &str = "nod-job-";
const SUPERVISOR: &str = include_str!("../../assets/workspace-job.py");
const FIELDS: &str = "{{.Name}}|{{.State.Status}}|{{.State.ExitCode}}|{{.State.OOMKilled}}|{{.State.StartedAt}}|{{.State.FinishedAt}}";
const TIMED_OUT: i64 = 124;
const STOPPED: i64 = 143;
const PRUNE_AFTER: &str = "1h";

fn supervisor() -> String {
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    format!(
        "KEEP = {}\nRESTORE = {}\n{SUPERVISOR}",
        quoted(KEEP),
        quoted(RESTORE)
    )
}

fn valid_id(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn label_filter(thread: &str) -> String {
    format!("label={THREAD_LABEL}={thread}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndKind {
    Finished,
    OutOfMemory,
    TimedOut,
    Stopped,
    Ended,
}

pub struct Ended {
    pub id: String,
    pub kind: EndKind,
    pub code: i64,
    pub seconds: i64,
}

fn ended_facts(fields: &str) -> Option<Ended> {
    let parts: Vec<&str> = fields.trim().split('|').collect();
    let [name, state, code, killed, started, finished] = parts[..] else {
        return None;
    };
    if matches!(state, "running" | "created" | "restarting") {
        return None;
    }
    let id = name.trim_start_matches('/').strip_prefix(NAME_PREFIX)?;
    let code: i64 = code.parse().ok()?;
    let started = DateTime::parse_from_rfc3339(started)
        .ok()?
        .with_timezone(&Utc);
    let finished = DateTime::parse_from_rfc3339(finished)
        .ok()
        .map(|at| at.with_timezone(&Utc))
        .filter(|at| *at > started);
    let (kind, seconds) = match finished {
        Some(end) => (
            if killed == "true" {
                EndKind::OutOfMemory
            } else if code == TIMED_OUT {
                EndKind::TimedOut
            } else if code == STOPPED {
                EndKind::Stopped
            } else {
                EndKind::Finished
            },
            ((end - started).num_milliseconds() + 500) / 1000,
        ),
        None => (EndKind::Ended, 0),
    };
    Some(Ended {
        id: id.to_string(),
        kind,
        code,
        seconds,
    })
}

fn duration_text(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 90 {
        format!("{seconds} seconds")
    } else {
        format!("{} minutes", (seconds + 30) / 60)
    }
}

fn tail(output: &str) -> String {
    let output = output.trim();
    if output.is_empty() {
        return "[Nothing printed yet.]".to_string();
    }
    let total = output.chars().count();
    if total <= TAIL_CHARS {
        return output.to_string();
    }
    let kept: String = output.chars().skip(total - TAIL_CHARS).collect();
    format!("[Earlier output was left out.]\n{kept}")
}

pub struct Report {
    pub text: String,
    pub running: bool,
}

pub const MOST_WAIT_SECONDS: u64 = 30;
const POLL_SECONDS: u64 = 2;

fn describe(fields: &str, now: DateTime<Utc>) -> Option<(String, bool)> {
    let parts: Vec<&str> = fields.trim().split('|').collect();
    let [name, state, code, killed, started, finished] = parts[..] else {
        return None;
    };
    let id = name.trim_start_matches('/').strip_prefix(NAME_PREFIX)?;
    let code: i64 = code.parse().ok()?;
    let started = DateTime::parse_from_rfc3339(started)
        .ok()?
        .with_timezone(&Utc);
    let finished = DateTime::parse_from_rfc3339(finished)
        .ok()
        .map(|at| at.with_timezone(&Utc))
        .filter(|at| *at > started);
    let ran = |end: DateTime<Utc>| duration_text(((end - started).num_milliseconds() + 500) / 1000);
    let running = matches!(state, "running" | "created" | "restarting");
    let line = match (state, finished) {
        ("running" | "created" | "restarting", _) => format!(
            "Background command {id} is running ({} so far, stopped at {} minutes).",
            ran(now),
            CAP_SECONDS / 60
        ),
        (_, Some(end)) if killed == "true" => format!(
            "Background command {id} ran out of memory and was stopped after {} (exit code {code}).",
            ran(end)
        ),
        (_, Some(end)) if code == TIMED_OUT => format!(
            "Background command {id} was stopped at its {} minute limit after {} (exit code {code}).",
            CAP_SECONDS / 60,
            ran(end)
        ),
        (_, Some(end)) if code == STOPPED => format!(
            "Background command {id} was stopped after {} (exit code {code}).",
            ran(end)
        ),
        (_, Some(end)) => format!(
            "Background command {id} finished with exit code {code} after {}.",
            ran(end)
        ),
        _ => format!("Background command {id} ended with exit code {code}."),
    };
    Some((line, running))
}

impl RuntimeManager {
    pub fn start_background(
        &self,
        thread: &str,
        command: &str,
        network: Network,
        keep: bool,
    ) -> Result<String, String> {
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
        let target = self.workspace_target(thread)?;
        if target.docker.is_server() {
            return Err(SERVER_BACKGROUND.to_string());
        }
        let running = listed(&target, thread, true)?.len();
        if running >= MOST_RUNNING {
            return Err(format!(
                "{running} background commands are already running in this chat, the most allowed. Read them with workspace_job and start another when one finishes."
            ));
        }
        let _ = target.docker.run(
            &[
                "container",
                "prune",
                "-f",
                "--filter",
                &format!("label={JOB_LABEL}"),
                "--filter",
                &format!("until={PRUNE_AFTER}"),
            ],
            Duration::from_secs(20),
            false,
        );
        target.prepare_folder()?;
        let contained = contained_container(&target, thread, true)?;
        let network_options = match network {
            Network::None => vec!["--network".to_string(), "none".to_string()],
            Network::Registries => {
                super::registries::ensure(&target.docker, &contained.image, &target.identity)?;
                super::registries::container_options(&target.identity)
            }
            Network::Full => vec![
                "--network".to_string(),
                format!("container:{}", target.container),
            ],
        };
        let id: String = crate::util::uuid()
            .chars()
            .filter(|character| character.is_ascii_hexdigit())
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        let folder = if contained.scoped {
            target.root.clone()
        } else {
            "/workspace".to_string()
        };
        let copy = format!("{KEEP_FOLDER}/{}", crate::util::uuid());
        let script = supervisor();
        let mut arguments: Vec<String> = [
            "run",
            "-d",
            "--init",
            "--name",
            &format!("{NAME_PREFIX}{id}"),
            "--label",
            super::LABEL_MANAGED_BY,
            "--label",
            JOB_LABEL,
            "--label",
            &format!("{THREAD_LABEL}={thread}"),
            "--log-driver",
            "json-file",
            "--log-opt",
            "max-size=1m",
            "--log-opt",
            "max-file=1",
        ]
        .map(String::from)
        .to_vec();
        arguments.extend(network_options);
        arguments.extend(contained.options);
        arguments.extend(["--entrypoint", "python3"].map(String::from));
        arguments.extend(contained.volumes);
        arguments.extend([
            contained.image,
            "-I".to_string(),
            "-c".to_string(),
            script,
            target.root.clone(),
            command.to_string(),
            CAP_SECONDS.to_string(),
            if keep { "1" } else { "0" }.to_string(),
            KEEP_KIB.to_string(),
            folder,
            copy,
        ]);
        let refs: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let started = target.docker.run(&refs, Duration::from_secs(60), false)?;
        if !started.success() {
            let reason: String = started.combined().trim().chars().take(1_000).collect();
            return Err(format!("The background command did not start: {reason}"));
        }
        Ok(id)
    }

    pub fn background_ended(&self, thread: &str, id: &str) -> Result<Option<String>, String> {
        if !valid_id(id) {
            return Err("A background command id is 8 letters and digits.".to_string());
        }
        let target = self.workspace_target(thread)?;
        let name = format!("{NAME_PREFIX}{id}");
        let (line, running) = summary(&target, thread, &name, Utc::now())?;
        Ok((!running).then_some(line))
    }

    pub fn background_ended_facts(&self, thread: &str, id: &str) -> Result<Option<Ended>, String> {
        if !valid_id(id) {
            return Err("A background command id is 8 letters and digits.".to_string());
        }
        let target = self.workspace_target(thread)?;
        let name = format!("{NAME_PREFIX}{id}");
        let fields = inspect_fields(&target, thread, &name)?;
        Ok(ended_facts(&fields))
    }

    pub fn background_wait(
        &self,
        thread: &str,
        id: &str,
        seconds: u64,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Report, String> {
        let until = std::time::Instant::now() + Duration::from_secs(seconds.min(MOST_WAIT_SECONDS));
        while std::time::Instant::now() < until && !stopped() {
            if self.background_ended(thread, id)?.is_some() {
                break;
            }
            let left = until.saturating_duration_since(std::time::Instant::now());
            std::thread::sleep(Duration::from_secs(POLL_SECONDS).min(left));
        }
        self.background_status(thread, Some(id))
    }

    pub fn background_status(&self, thread: &str, id: Option<&str>) -> Result<Report, String> {
        let target = self.workspace_target(thread)?;
        let now = Utc::now();
        let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) else {
            let names = listed(&target, thread, false)?;
            if names.is_empty() {
                return Ok(Report {
                    text: "No background commands in this chat.".to_string(),
                    running: false,
                });
            }
            let mut lines = Vec::new();
            let mut running = false;
            for name in names.iter().take(MOST_LISTED) {
                let (line, active) = summary(&target, thread, name, now)?;
                running |= active;
                lines.push(line);
            }
            return Ok(Report {
                text: lines.join("\n"),
                running,
            });
        };
        if !valid_id(id) {
            return Err(
                "A background command id is 8 letters and digits, as given when it started."
                    .to_string(),
            );
        }
        let name = format!("{NAME_PREFIX}{id}");
        let (line, running) = summary(&target, thread, &name, now)?;
        let logs = target.docker.run(
            &["logs", "--tail", TAIL_LINES, &name],
            Duration::from_secs(20),
            false,
        )?;
        Ok(Report {
            text: format!("{line}\nLast output:\n{}", tail(&logs.combined())),
            running,
        })
    }

    pub fn stop_background(self: &Arc<Self>, thread: &str) {
        let runtime = Arc::clone(self);
        let thread = thread.to_string();
        std::thread::spawn(move || {
            let Ok(target) = runtime.workspace_target(&thread) else {
                return;
            };
            let filter = format!("label={STEP_LABEL}={thread}");
            if let Ok(steps) = target.docker.run(
                &["ps", "-q", "--filter", &filter],
                Duration::from_secs(20),
                false,
            ) {
                let ids: Vec<&str> = steps.stdout.split_whitespace().collect();
                if !ids.is_empty() {
                    let mut arguments = vec!["kill"];
                    arguments.extend(ids);
                    let _ = target
                        .docker
                        .run(&arguments, Duration::from_secs(20), false);
                }
            }
            let Ok(names) = listed(&target, &thread, true) else {
                return;
            };
            if names.is_empty() {
                return;
            }
            let mut arguments = vec!["stop".to_string(), "-t".to_string(), "10".to_string()];
            arguments.extend(names);
            let refs: Vec<&str> = arguments.iter().map(String::as_str).collect();
            let _ = target.docker.run(&refs, Duration::from_secs(40), false);
        });
    }
}

fn listed(target: &Target, thread: &str, running_only: bool) -> Result<Vec<String>, String> {
    let filter = label_filter(thread);
    let mut arguments = vec![
        "ps",
        "-a",
        "--no-trunc",
        "--filter",
        &filter,
        "--format",
        "{{.Names}}",
    ];
    if running_only {
        arguments.extend(["--filter", "status=running"]);
    }
    let output = target
        .docker
        .run(&arguments, Duration::from_secs(20), false)?;
    if !output.success() {
        return Err(format!(
            "Could not list background commands: {}",
            output.combined().trim()
        ));
    }
    Ok(output
        .stdout
        .lines()
        .map(str::trim)
        .filter(|name| name.strip_prefix(NAME_PREFIX).is_some_and(valid_id))
        .map(String::from)
        .collect())
}

fn summary(
    target: &Target,
    thread: &str,
    name: &str,
    now: DateTime<Utc>,
) -> Result<(String, bool), String> {
    let fields = inspect_fields(target, thread, name)?;
    describe(&fields, now)
        .ok_or_else(|| "The background command's state could not be read.".to_string())
}

fn inspect_fields(target: &Target, thread: &str, name: &str) -> Result<String, String> {
    let format = format!("{FIELDS}|{{{{index .Config.Labels \"{THREAD_LABEL}\"}}}}");
    let output = target.docker.run(
        &["inspect", "-f", &format, name],
        Duration::from_secs(20),
        false,
    )?;
    let missing = "No background command with that id in this chat.".to_string();
    if !output.success() {
        return Err(missing);
    }
    let line = output.stdout.trim();
    let Some((fields, owner)) = line.rsplit_once('|') else {
        return Err(missing);
    };
    if owner != thread {
        return Err(missing);
    }
    Ok(fields.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn a_job_is_described_by_its_state_exit_code_and_time() {
        let now = at("2026-01-01T00:10:00Z");
        let started = "2026-01-01T00:00:00.123456789Z";
        let none = "0001-01-01T00:00:00Z";
        let line = |state: &str, code: i64, killed: bool, finished: &str| {
            describe(
                &format!("/nod-job-0a1b2c3d|{state}|{code}|{killed}|{started}|{finished}"),
                now,
            )
            .unwrap()
            .0
        };
        assert!(line("running", 0, false, none).contains("0a1b2c3d is running (10 minutes so far"));
        let (_, running) = describe(
            &format!("/nod-job-0a1b2c3d|running|0|false|{started}|{none}"),
            now,
        )
        .unwrap();
        assert!(running);
        let done = line("exited", 0, false, "2026-01-01T00:00:41Z");
        assert!(
            done.contains("finished with exit code 0 after 41 seconds"),
            "{done}"
        );
        let failed = line("exited", 2, false, "2026-01-01T00:03:00Z");
        assert!(failed.contains("exit code 2 after 3 minutes"), "{failed}");
        let capped = line("exited", 124, false, "2026-01-01T00:15:00Z");
        assert!(capped.contains("15 minute limit"), "{capped}");
        let stopped = line("exited", 143, false, "2026-01-01T00:00:12Z");
        assert!(
            stopped.contains("was stopped after 12 seconds"),
            "{stopped}"
        );
        let memory = line("exited", 137, true, "2026-01-01T00:01:00Z");
        assert!(memory.contains("ran out of memory"), "{memory}");
        assert!(describe("garbage", now).is_none());
        assert!(describe("/other|running|0|false|x|y", now).is_none());
    }

    #[test]
    fn only_eight_hex_characters_name_a_job() {
        assert!(valid_id("0a1b2c3d"));
        for bad in [
            "",
            "0A1B2C3D",
            "0a1b2c3",
            "0a1b2c3de",
            "--force1",
            "../x1b2c3",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_tail_keeps_the_end_and_says_when_nothing_was_printed() {
        assert_eq!(tail("  \n"), "[Nothing printed yet.]");
        let long = format!("{}END", "x".repeat(TAIL_CHARS * 2));
        let shown = tail(&long);
        assert!(shown.starts_with("[Earlier output was left out.]"));
        assert!(shown.ends_with("END"));
        assert!(shown.chars().count() < TAIL_CHARS + 60);
    }

    #[test]
    fn the_supervisor_carries_the_file_protection_scripts() {
        let source = supervisor();
        assert!(source.starts_with("KEEP = \""));
        assert!(source.contains("\nRESTORE = \""));
        let first = source.lines().next().unwrap().trim_start_matches("KEEP = ");
        assert_eq!(serde_json::from_str::<String>(first).unwrap(), KEEP);
        assert!(!source.contains('\r'));
    }

    mod supervised {
        use super::super::*;
        use crate::runtime::registries::python_for_tests;
        use std::process::{Child, Command, Stdio};
        use std::time::Instant;

        struct Run {
            child: Child,
            folder: std::path::PathBuf,
        }

        impl Drop for Run {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = std::fs::remove_dir_all(&self.folder);
            }
        }

        fn start(python: &str, command: &str, seconds: u64, protect: bool) -> Run {
            let folder = std::env::temp_dir().join(format!("nod-job-test-{}", crate::util::uuid()));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("keep.txt"), "kept").unwrap();
            let root = folder.to_string_lossy().to_string();
            let copy = format!("{KEEP_FOLDER}/{}", crate::util::uuid());
            let child = Command::new(python)
                .args(["-I", "-c", &supervisor(), &root, command])
                .args([
                    seconds.to_string(),
                    if protect { "1" } else { "0" }.to_string(),
                    KEEP_KIB.to_string(),
                    root.clone(),
                    copy,
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            Run { child, folder }
        }

        fn finish(mut run: Run) -> (Option<i32>, String, Run) {
            let mut output = String::new();
            std::io::Read::read_to_string(run.child.stdout.as_mut().unwrap(), &mut output).unwrap();
            let status = run.child.wait().unwrap();
            (status.code(), output, run)
        }

        #[test]
        fn a_background_command_finishes_with_its_exit_code_and_output() {
            let Some(python) = python_for_tests().filter(|_| cfg!(unix)) else {
                eprintln!("python3 is not available here, so the supervisor was not run");
                return;
            };
            let (code, output, _run) = finish(start(
                python,
                "echo built; echo warn >&2; exit 3",
                30,
                false,
            ));
            assert_eq!(code, Some(3));
            assert!(
                output.contains("built") && output.contains("warn"),
                "{output}"
            );
        }

        #[test]
        fn a_background_command_is_killed_at_its_time_cap() {
            let Some(python) = python_for_tests().filter(|_| cfg!(unix)) else {
                return;
            };
            let started = Instant::now();
            let (code, output, _run) = finish(start(python, "echo begun; sleep 60", 2, false));
            assert_eq!(code, Some(124));
            assert!(output.contains("begun"));
            assert!(started.elapsed() < Duration::from_secs(20));
        }

        #[test]
        fn stopping_a_background_command_ends_it_and_puts_back_what_it_removed() {
            let Some(python) = python_for_tests().filter(|_| cfg!(unix)) else {
                return;
            };
            let run = start(python, "rm keep.txt; echo removed; sleep 60", 600, true);
            let file = run.folder.join("keep.txt");
            let waited = Instant::now();
            while file.exists() && waited.elapsed() < Duration::from_secs(15) {
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(!file.exists(), "the command did not start");
            let stopped = Instant::now();
            let sent = Command::new("kill")
                .args(["-TERM", &run.child.id().to_string()])
                .status()
                .unwrap();
            assert!(sent.success());
            let (code, output, run) = finish(run);
            assert_eq!(code, Some(143));
            assert!(stopped.elapsed() < Duration::from_secs(15));
            assert!(output.contains("put back 1 file"), "{output}");
            assert_eq!(
                std::fs::read_to_string(run.folder.join("keep.txt")).unwrap(),
                "kept"
            );
        }
    }
}
