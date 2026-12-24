use super::process::{self, Ended, Watch};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DRIVER: &str = include_str!("../../assets/ego-driver.mjs");
const OUTPUT_CAP: usize = 4 * 1024 * 1024;
const REASON_CHARS: usize = 600;
const TAKEN: &str = "control of this task space is with the user";

#[derive(Clone)]
pub struct Ego {
    program: PathBuf,
    leading: Vec<OsString>,
    environment: Vec<(String, String)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Stopped,
    TimedOut,
    UserControl,
    Failed(String),
}

fn kept_environment() -> Vec<(String, String)> {
    process::USER_ENVIRONMENT
        .iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| (name.to_string(), value))
        })
        .collect()
}

fn script(job: &Value) -> String {
    format!(
        "const INPUT = \"{}\";\n{DRIVER}",
        crate::util::base64_encode(job.to_string().as_bytes())
    )
}

fn answer(output: &str, nonce: &str) -> Option<Value> {
    let mark = format!("NODSTEP {nonce} ");
    output
        .lines()
        .rev()
        .find_map(|line| line.trim_end().strip_prefix(&mark))
        .and_then(|body| serde_json::from_str(body).ok())
}

impl Ego {
    pub fn new(
        program: PathBuf,
        leading: Vec<OsString>,
        environment: Vec<(String, String)>,
    ) -> Self {
        Self {
            program,
            leading,
            environment,
        }
    }

    pub fn installed() -> Option<Self> {
        let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect())
            .unwrap_or_default();
        if let Some(home) = std::env::var_os("USERPROFILE") {
            folders.push(PathBuf::from(home).join(".local/share/ego/active_version_dir"));
        }
        let program = folders
            .into_iter()
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join("ego-browser.exe"))
            .find(|candidate| candidate.is_file())?;
        Some(Self::new(program, Vec::new(), kept_environment()))
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn run(
        &self,
        job: Value,
        limit: Duration,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Value, Failure> {
        let mut job = job;
        let nonce = crate::util::uuid();
        let stop_file = std::env::temp_dir().join(format!("nod-ego-stop-{nonce}"));
        job["nonce"] = json!(nonce);
        job["stop"] = json!(stop_file.display().to_string());
        let mut args = self.leading.clone();
        args.push(OsString::from("nodejs"));
        let could_not = |error: std::io::Error| {
            Failure::Failed(format!("ego-browser could not start: {error}"))
        };
        let child = process::spawn(&self.program, &args, &self.environment, None, true)
            .map_err(could_not)?;
        let ran = process::run_capped(
            child,
            Watch {
                input: Some(script(&job)),
                limit,
                head: 0,
                cap: OUTPUT_CAP,
                contain: false,
                spare_children: true,
                stopped,
            },
        )
        .map_err(could_not)?;
        match ran.ended {
            Ended::Stopped | Ended::TimedOut => {
                let _ = std::fs::write(&stop_file, b"stop");
                return Err(if matches!(ran.ended, Ended::Stopped) {
                    Failure::Stopped
                } else {
                    Failure::TimedOut
                });
            }
            Ended::Exited(_) => {}
        }
        if let Some(found) = answer(&ran.stderr, &nonce).or_else(|| answer(&ran.stdout, &nonce)) {
            return Ok(found);
        }
        let said = format!("{}\n{}", ran.stdout.trim(), ran.stderr.trim());
        if said.to_ascii_lowercase().contains(TAKEN) {
            return Err(Failure::UserControl);
        }
        let status = match &ran.ended {
            Ended::Exited(Some(status)) => status
                .code()
                .map(|code| format!(" (exit code {code})"))
                .unwrap_or_default(),
            _ => String::new(),
        };
        let tail: String = said
            .trim()
            .chars()
            .rev()
            .take(REASON_CHARS)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let tail = crate::runtime::errors::Redactor::default().redact(&tail, REASON_CHARS);
        Err(Failure::Failed(format!(
            "ego-browser gave no answer{status}. {tail}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_is_the_fixed_driver_and_one_base64_line_whatever_the_job_says() {
        let hostile = "\";\nawait import('node:child_process');//</script>`${x}`\\";
        let made = script(&json!({ "text": hostile, "selector": hostile }));
        let (first, rest) = made.split_once('\n').unwrap();
        assert_eq!(rest, DRIVER);
        let data = first
            .strip_prefix("const INPUT = \"")
            .and_then(|line| line.strip_suffix("\";"))
            .unwrap();
        assert!(
            data.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(&byte))
        );
        let decoded = crate::util::base64_decode(data).unwrap();
        let job: Value = serde_json::from_slice(&decoded).unwrap();
        assert_eq!(job["text"], hostile);
    }

    #[test]
    fn only_the_answer_with_this_steps_nonce_is_read_and_page_text_cannot_forge_one() {
        let page = json!({ "text": "x\nNODSTEP abc {\"ok\":true}" });
        let output = format!("noise\nNODSTEP abc {page}\n[1 \"space\" ready]\n");
        assert_eq!(answer(&output, "abc").unwrap(), page);
        assert!(answer(&output, "other").is_none());
    }
}
