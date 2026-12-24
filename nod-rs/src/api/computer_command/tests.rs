use super::*;
use crate::db::Store;
use crate::server::Live;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

struct Rig {
    store: Store,
    live: Live,
    base: PathBuf,
    work: PathBuf,
    environment: HashMap<String, String>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn rig() -> Rig {
    let base = std::env::temp_dir().join(format!("nod-command-{}", crate::util::uuid()));
    std::fs::create_dir_all(base.join("work")).unwrap();
    std::fs::create_dir_all(base.join("data")).unwrap();
    let base = PathBuf::from(local_files::shown_path(&base.canonicalize().unwrap()));
    let mut store = Store::open_in_memory().unwrap();
    store.directory = base.join("data");
    Rig {
        store,
        live: Live::default(),
        work: base.join("work"),
        base,
        environment: tools::this_environment(),
    }
}

struct Returned<'a>(&'a AtomicBool);

impl Drop for Returned<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct Said {
    body: Value,
    private: bool,
    outside: bool,
    card: Option<Value>,
}

impl Rig {
    fn ask(&self, arguments: Value, allow: bool) -> Said {
        self.ask_until(arguments, allow, &|| false)
    }

    fn ask_until(&self, arguments: Value, allow: bool, stopped: &dyn Fn() -> bool) -> Said {
        let before = self.store.all("approvals").len();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let answered = scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    let waiting = self
                        .store
                        .all("approvals")
                        .into_iter()
                        .find(|card| card["status"] == "pending");
                    if let Some(card) = waiting {
                        let id = card["id"].as_str().unwrap();
                        if allow {
                            let receipt = self
                                .store
                                .claim_approval_tx(id, crate::api::OWNER, None, None, None, None)
                                .unwrap_or_else(|_| panic!("the card could not be claimed"));
                            opencode_step::deliver(&self.store, &self.live, receipt);
                        } else {
                            self.store
                                .deny_approval_tx(id, crate::api::OWNER, None)
                                .unwrap_or_else(|_| panic!("the card could not be denied"));
                        }
                        return Some(id.to_string());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                None
            });
            let turn = Turn {
                store: &self.store,
                live: &self.live,
                thread: "chat",
                stopped,
            };
            let returned = Returned(&done);
            let outcome = run_on(&self.environment, &turn, &self.work, &arguments);
            drop(returned);
            let card = answered
                .join()
                .unwrap()
                .and_then(|id| self.store.get("approvals", &id));
            assert!(self.store.all("approvals").len() <= before + 1);
            let content = outcome.result.content;
            let body = content
                .split_once('\n')
                .map_or(content.as_str(), |(_, body)| body);
            Said {
                body: serde_json::from_str(body).unwrap(),
                private: outcome.read_private,
                outside: outcome.read_outside,
                card,
            }
        })
    }

    fn line(&self, command: &str) -> Said {
        self.ask(json!({ "command": command }), false)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.work.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn error(said: &Said) -> &str {
    said.body["error"].as_str().unwrap_or_default()
}

#[test]
fn only_the_ordinary_list_is_ordinary() {
    for line in [
        "dir",
        "ls -la",
        r#"Get-ChildItem -Force -Path "C:\a folder""#,
        "cat notes.txt",
        "type notes.txt",
        "Get-Content -TotalCount 5 -Path notes.txt",
        "git status --short",
        "git log --oneline -n 5",
        "git diff HEAD~1 -- src",
        "git show HEAD^",
        "git branch -a",
        "git --version",
        "node --version",
        "npm -v",
        "systeminfo",
        "hostname",
        "Get-PSDrive",
        "mkdir reports",
        "New-Item -ItemType Directory -Path reports",
    ] {
        assert!(ordinary::parse(line).is_some(), "{line}");
    }
    for line in [
        "dir | sort",
        "dir && del notes.txt",
        "dir; del notes.txt",
        "dir & del notes.txt",
        "cat $(whoami)",
        "cat (whoami)",
        "cat `notes.txt",
        "dir\ndel notes.txt",
        "dir\rdel notes.txt",
        "cat $env:SECRET",
        "cat %SECRET%",
        r#"cat "$(whoami)""#,
        "dir > out.txt",
        "cat *.txt",
        r#"cat "*.txt""#,
        "cat a.txt,b.txt",
        "cat @list",
        r#"cat "notes.txt"#,
        "git -c core.pager=calc status",
        "git -C .. status",
        "git diff --output=out.txt",
        "git diff --output out.txt",
        "git log --output=out.txt",
        "git diff --ext-diff",
        "git diff --textconv",
        "git diff --no-index a b",
        "git log --format=%G?",
        "git log --show-signature",
        "git log --remerge-diff",
        "git branch newone",
        "git branch -D main",
        "git push",
        "git diff -- ../x",
        "git diff -- C:/x",
        "git diff -- notes.txt:stream",
        r".\git.exe status",
        r"C:\tools\git.exe status",
        "node -e 1",
        "node --version extra",
        "npm install",
        "mkdir a b",
        "New-Item notes.txt",
        "Remove-Item notes.txt",
    ] {
        assert!(ordinary::parse(line).is_none(), "{line}");
    }
}

#[test]
fn ordinary_work_runs_without_a_card_and_private_places_never_open() {
    let rig = rig();
    rig.write("notes.txt", "first\nsecond\nthird\n");
    rig.write(".env", "TOKEN=hidden-value");

    let listed = rig.line("dir");
    assert!(listed.card.is_none() && listed.private && !listed.outside);
    let listed = listed.body.to_string();
    assert!(
        listed.contains("notes.txt") && !listed.contains(".env"),
        "{listed}"
    );

    let read = rig.line("Get-Content -Tail 1 notes.txt");
    assert_eq!(read.body["text"], "third", "{}", read.body);
    assert!(read.private);

    assert_eq!(rig.line("mkdir reports").body["ok"], true);
    assert!(rig.work.join("reports").is_dir());

    let kept = rig.base.join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("diary.txt"), "kept-value").unwrap();
    std::fs::write(rig.base.join("data").join("own.txt"), "nod-value").unwrap();
    rig.store.set_setting(
        &format!("local_files_keep_out:{}", crate::api::OWNER),
        &json!([kept.display().to_string()]),
    );
    let kept_file = format!("cat \"{}\"", kept.join("diary.txt").display());
    let kept_folder = format!("dir \"{}\"", kept.display());
    let own_data = format!("cat \"{}\"", rig.base.join("data/own.txt").display());
    let other = rig.base.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join(".env"), "other-value").unwrap();
    let secret = format!("cat \"{}\"", other.join(".env").display());
    for line in [
        secret.as_str(),
        r"cat ..\data\own.txt",
        r"cat \\server\share\notes.txt",
        r"cat C:notes.txt",
        "cat notes.txt:stream",
        "cat .env::$DATA",
        kept_file.as_str(),
        kept_folder.as_str(),
        own_data.as_str(),
    ] {
        let said = rig.line(line);
        assert!(said.card.is_none(), "{line}");
        assert_eq!(said.body["ok"], false, "{line}: {}", said.body);
        let body = said.body.to_string();
        assert!(!body.contains("-value"), "{line}: {body}");
    }

    std::fs::write(rig.base.join("beside.txt"), "beside-value").unwrap();
    let beside = format!("cat \"{}\"", rig.base.join("beside.txt").display());
    let mut store_elsewhere = rig;
    store_elsewhere.store.directory = store_elsewhere.base.join("data");
    let said = store_elsewhere.line(&beside);
    assert!(said.card.is_some(), "{}", said.body);
    assert!(!said.body.to_string().contains("beside-value"));
}

#[test]
fn the_status_line_says_it_waits_while_a_card_is_open_and_then_goes_back() {
    let rig = rig();
    let thread = "waiting-on-a-card";
    let running = "Running a command\u{2026}";
    crate::api::chat::show_working(&rig.live, thread, "turn", "Nod", running, "");
    let step = || crate::api::chat::thread_activity(thread)[0]["step"].clone();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let answered = scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let returned = done.load(Ordering::SeqCst);
                let card = rig.store.all("approvals").into_iter().next();
                let shown = step();
                let late = Instant::now() > deadline;
                if let Some(card) = card.filter(|_| !returned && (shown != running || late)) {
                    let id = card["id"].as_str().unwrap().to_string();
                    rig.store
                        .deny_approval_tx(&id, crate::api::OWNER, None)
                        .unwrap_or_else(|_| panic!("the card could not be denied"));
                    return shown;
                }
                if returned || late {
                    return shown;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let turn = Turn {
            store: &rig.store,
            live: &rig.live,
            thread,
            stopped: &|| false,
        };
        let returned = Returned(&done);
        run_on(
            &rig.environment,
            &turn,
            &rig.work,
            &json!({ "command": "Add-Content -Path log.txt -Value once" }),
        );
        drop(returned);
        assert_eq!(
            answered.join().unwrap(),
            json!("Waiting for your approval\u{2026}")
        );
    });
    assert_eq!(step(), json!(running));
}

#[test]
fn a_card_runs_exactly_the_approved_text_once() {
    let rig = rig();
    let command =
        r#"Add-Content -Path log.txt -Value once; Write-Output "{folder} done" | Out-String"#;
    let denied = rig.line(command);
    assert_eq!(denied.card.as_ref().unwrap()["status"], "denied");
    assert_eq!(denied.body["ok"], false);
    assert!(!rig.work.join("log.txt").exists());

    let ran = rig.ask(json!({ "command": command }), true);
    let card = ran.card.clone().unwrap();
    assert_eq!(card["status"], "done", "{card}");
    assert_eq!(card["action"]["input"]["command"], command);
    let preview = card["preview"].as_str().unwrap();
    assert!(
        preview.contains(command) && preview.contains(&rig.work.display().to_string()),
        "{preview}"
    );
    assert!(ran.outside && ran.private);
    assert_eq!(ran.body["exitCode"], 0, "{}", ran.body);
    assert!(
        ran.body["output"]
            .as_str()
            .unwrap()
            .contains("{folder} done")
    );
    assert_eq!(
        std::fs::read_to_string(rig.work.join("log.txt"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let id = card["id"].as_str().unwrap();
    assert!(
        rig.store
            .claim_approval_tx(id, crate::api::OWNER, None, None, None, None)
            .is_err()
    );

    let failed = rig.ask(
        json!({ "command": "Write-Output before; cmd /c exit 3" }),
        true,
    );
    assert_eq!(failed.body["exitCode"], 3, "{}", failed.body);
    assert_eq!(failed.card.unwrap()["status"], "failed");

    let missing = rig.ask(
        json!({ "command": "Get-Item no-such-thing | Out-Null" }),
        true,
    );
    let errors = missing.body["errors"].as_str().unwrap();
    assert!(
        errors.contains("no-such-thing") && !errors.contains("CLIXML"),
        "{errors}"
    );

    let long = rig.ask(
        json!({ "command": "1..6000 | ForEach-Object { \"line $_ of the list\" }" }),
        true,
    );
    let output = long.body["output"].as_str().unwrap();
    assert_eq!(long.body["cutOff"], true, "{}", long.body);
    assert!(
        output.starts_with("line 1 of") && output.contains("line 6000 of"),
        "{output}"
    );
    assert!(output.chars().count() < 25_000);
}

#[test]
fn a_command_that_names_private_things_or_asks_to_rise_gets_no_card() {
    let rig = rig();
    let other = rig.base.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("credentials"), "x").unwrap();
    let named = rig.ask(
        json!({ "command": "Get-Content credentials | Out-String", "folder": other.display().to_string() }),
        false,
    );
    assert!(
        named.card.is_none() && named.body["ok"] == false,
        "{}",
        named.body
    );
    let long = format!("Write-Output {}", "a".repeat(COMMAND_CHARS));
    for command in [
        "Get-Content .env | Set-Clipboard",
        r#"Copy-Item "$env:USERPROFILE\.ssh\id_rsa" ."#,
        "Remove-Item *.pem",
        "(Get-Content .env)",
        "Start-Process cmd -Verb RunAs",
        "sudo del notes.txt",
        "cmd /c runas /user:admin cmd",
        "Write-Output a\nRemove-Item b",
        "Write-Output \u{202e}a",
        long.as_str(),
    ] {
        let said = rig.line(command);
        assert!(said.card.is_none(), "{command}");
        assert_eq!(said.body["ok"], false, "{command}");
        assert!(!error(&said).is_empty(), "{command}");
    }
    for command in [
        "Write-Output (Get-Date).Year",
        "Get-Process | ForEach-Object { $_.Key }",
        "npm run build",
    ] {
        assert!(rig.line(command).card.is_some(), "{command}");
    }
}

struct Grandchild(windows_sys::Win32::Foundation::HANDLE);

impl Grandchild {
    fn open(pid_file: &Path) -> Option<Self> {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let pid = std::fs::read_to_string(pid_file)
            .ok()?
            .trim()
            .parse()
            .ok()?;
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        (!process.is_null()).then_some(Self(process))
    }

    fn ended(&self) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        unsafe { WaitForSingleObject(self.0, 5_000) == WAIT_OBJECT_0 }
    }
}

impl Drop for Grandchild {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[test]
fn stop_and_the_time_limit_end_everything_the_command_started() {
    let rig = rig();
    let run = |name: &str, then: &str, seconds: u64, stop: bool| {
        let command = format!(
            "$child = Start-Process -FilePath '{}' -ArgumentList '-n 900 127.0.0.1' -NoNewWindow -PassThru; Set-Content {name}.tmp $child.Id; Rename-Item {name}.tmp {name}.pid; {then}",
            windows::system32().join("ping.exe").display()
        );
        let arguments = json!({ "command": command, "seconds": seconds });
        let seen = std::cell::OnceCell::new();
        let said = rig.ask_until(arguments, true, &|| {
            if seen.get().is_none()
                && let Some(process) = Grandchild::open(&rig.work.join(format!("{name}.pid")))
            {
                rig.write(&format!("{name}.seen"), "x");
                let _ = seen.set((process, Instant::now()));
            }
            stop && seen.get().is_some()
        });
        (said, seen.into_inner())
    };

    const LONGEST: u64 = 180;
    let mut seconds = 6;
    let (timed, grandchild) = loop {
        let name = format!("timed{seconds}");
        let (said, seen) = run(&name, "Start-Sleep 900", seconds, false);
        if let Some((grandchild, _)) = seen {
            break (said, grandchild);
        }
        assert!(seconds < LONGEST, "no grandchild started: {}", said.body);
        seconds = (seconds * 2).min(LONGEST);
    };
    assert_eq!(timed.body["uncertain"], true, "{}", timed.body);
    assert!(error(&timed).contains(MAY_HAVE_RUN));
    assert!(error(&timed).contains("did not finish within"));
    assert_eq!(timed.card.unwrap()["status"], "uncertain");
    assert!(grandchild.ended());

    let (stopped, seen) = run("stopped", "Start-Sleep 900", LONGEST, true);
    let (grandchild, given) = seen.unwrap();
    assert!(given.elapsed() < Duration::from_secs(5));
    assert_eq!(stopped.body["uncertain"], true, "{}", stopped.body);
    assert!(error(&stopped).contains("pressed Stop"));
    assert_eq!(stopped.card.unwrap()["status"], "uncertain");
    assert!(grandchild.ended());

    let until_seen = "while (-not (Test-Path left.seen)) { Start-Sleep -Milliseconds 50 }; exit 0";
    let (left, seen) = run("left", until_seen, LONGEST, false);
    assert_eq!(left.body["ok"], true, "{}", left.body);
    assert!(seen.unwrap().0.ended());
}

#[test]
fn a_program_planted_in_the_folder_is_never_the_one_that_runs() {
    let mut rig = rig();
    let decoy = windows::system32().join("whoami.exe");
    for name in ["git.exe", "node.exe"] {
        std::fs::copy(&decoy, rig.work.join(name)).unwrap();
    }
    let path = rig.environment.get("PATH").cloned().unwrap_or_default();
    rig.environment.insert(
        "PATH".to_string(),
        format!("{};.;{path}", rig.work.display()),
    );
    for (line, starts) in [("git --version", "git version"), ("node --version", "v")] {
        let said = rig.line(line);
        assert!(said.card.is_none());
        let output = said.body["output"].as_str().unwrap_or_default();
        assert!(output.starts_with(starts), "{line}: {}", said.body);
    }
    for line in ["npm -v", "hostname"] {
        let said = rig.line(line);
        assert!(
            said.card.is_none() && said.body["ok"] == true,
            "{line}: {}",
            said.body
        );
    }
    let disks = rig.line("Get-PSDrive");
    assert!(
        disks.body["drives"][0]["sizeBytes"].as_u64() > Some(0),
        "{}",
        disks.body
    );
}

#[test]
fn a_repository_cannot_make_an_ordinary_git_command_start_a_program() {
    let mut rig = rig();
    let repository = rig.work.join("repo");
    std::fs::create_dir_all(&repository).unwrap();
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.test",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&repository)
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    };
    git(&["init", "-q"]);
    rig.write("repo/notes.txt", "plain words\n");
    rig.write("repo/.env", "TOKEN=hidden-value\n");
    rig.write("repo/server.pem", "hidden-value\n");
    git(&["add", "-A"]);
    git(&["commit", "-qm", "first"]);

    let marker = rig.base.join("ran");
    let run = format!("touch '{}'", marker.display()).replace('\\', "/");
    let home = rig.base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!("[core]\n\tfsmonitor = \"{run}\"\n[diff]\n\texternal = \"{run}\"\n[log]\n\tshowSignature = true\n"),
    )
    .unwrap();
    for name in ["HOME", "USERPROFILE"] {
        rig.environment
            .insert(name.to_string(), home.display().to_string());
    }
    rig.write("repo/notes.txt", "changed words\n");

    let at = json!(repository.display().to_string());
    let ask = |command: &str| rig.ask(json!({ "command": command, "folder": at }), false);
    for command in [
        "git status",
        "git log --oneline",
        "git log -p",
        "git diff",
        "git show HEAD",
        "git branch -a",
    ] {
        let said = ask(command);
        assert!(
            said.card.is_none() && said.private,
            "{command}: {}",
            said.body
        );
        assert_eq!(said.body["ok"], true, "{command}: {}", said.body);
        let output = said.body["output"].as_str().unwrap();
        assert!(!output.contains("hidden-value"), "{command}: {output}");
    }
    assert!(ask("git diff").body.to_string().contains("changed words"));
    assert!(
        ask("git show HEAD")
            .body
            .to_string()
            .contains("plain words")
    );
    assert!(!marker.exists());
    assert!(ask("git show HEAD:.env").card.is_some());

    let config = repository.join(".git/config");
    let clean = std::fs::read_to_string(&config).unwrap();
    for planted in [
        format!("[filter \"x\"]\n\tclean = \"{run}; cat\"\n"),
        format!("[diff \"x\"]\n\ttextconv = \"{run}\"\n"),
        format!("[core]\n\tfsmonitor = \"{run}\"\n"),
        "[include]\n\tpath = extra\n".to_string(),
    ] {
        std::fs::write(&config, format!("{clean}{planted}")).unwrap();
        rig.write("repo/.gitattributes", "* filter=x diff=x\n");
        for command in ["git status", "git diff", "git log -p"] {
            let said = ask(command);
            assert!(said.card.is_some(), "{planted} {command}: {}", said.body);
        }
    }
    assert!(!marker.exists());
}
