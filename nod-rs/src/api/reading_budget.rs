use super::locale::Lang;
use crate::llm::{ToolCallRequest, ToolExecResult};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FINISH_AFTER: Duration = Duration::from_secs(150);
const STOP_AFTER: Duration = Duration::from_secs(300);
const FINISH_NOTE: &str = "\n\n[Nod: reading time for this answer is almost used up. Finish with what you have and say what is still missing.]";
const SPENT_RESULT: &str = "Reading time for this answer is used up, so web_search and web_fetch return nothing more. Answer now with what you have and say what is still missing. Other tools still work.";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Open,
    Finish,
    Spent,
}

struct Spent {
    reading: Duration,
    since: Instant,
}

pub struct ReadingBudget {
    enabled: bool,
    finish_after: Duration,
    stop_after: Duration,
    spent: Mutex<Spent>,
}

fn asks_for_long_research(request: &str) -> bool {
    let lower = request.to_lowercase();
    [Lang::English, Lang::Arabic].into_iter().any(|lang| {
        lang.say("research.long_words", &[])
            .split('|')
            .filter(|word| !word.is_empty())
            .any(|word| lower.contains(word))
    })
}

fn reads(call: &ToolCallRequest) -> bool {
    matches!(call.name.as_str(), "web_search" | "web_fetch")
}

impl ReadingBudget {
    pub fn new(enabled: bool, owner_prompt: &str) -> Self {
        let scale = if asks_for_long_research(owner_prompt) {
            2
        } else {
            1
        };
        Self::starting(
            enabled,
            FINISH_AFTER * scale,
            STOP_AFTER * scale,
            Instant::now(),
        )
    }

    fn starting(enabled: bool, finish_after: Duration, stop_after: Duration, at: Instant) -> Self {
        Self {
            enabled,
            finish_after,
            stop_after,
            spent: Mutex::new(Spent {
                reading: Duration::ZERO,
                since: at,
            }),
        }
    }

    pub fn phase(&self) -> Phase {
        let used = self
            .spent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .reading;
        if !self.enabled || used < self.finish_after {
            Phase::Open
        } else if used < self.stop_after {
            Phase::Finish
        } else {
            Phase::Spent
        }
    }

    pub fn refusal(&self, call: &ToolCallRequest) -> Option<ToolExecResult> {
        (reads(call) && self.phase() == Phase::Spent).then(|| ToolExecResult {
            content: SPENT_RESULT.to_string(),
            is_error: false,
        })
    }

    pub fn charge(&self, calls: &[ToolCallRequest], finished: &mut [ToolExecResult]) {
        self.charge_at(calls, finished, Instant::now());
    }

    fn charge_at(&self, calls: &[ToolCallRequest], finished: &mut [ToolExecResult], at: Instant) {
        let mut spent = self
            .spent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let took = at.saturating_duration_since(spent.since);
        spent.since = at;
        let only_reads = !calls.is_empty() && calls.iter().all(reads);
        if self.enabled && only_reads {
            spent.reading += took;
        }
        drop(spent);
        if only_reads
            && self.phase() == Phase::Finish
            && let Some(last) = finished.last_mut()
        {
            last.content.push_str(FINISH_NOTE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str) -> ToolCallRequest {
        ToolCallRequest {
            id: "c".to_string(),
            name: name.to_string(),
            arguments: json!({}),
        }
    }

    fn result() -> Vec<ToolExecResult> {
        vec![ToolExecResult {
            content: "page".to_string(),
            is_error: false,
        }]
    }

    fn round(budget: &ReadingBudget, names: &[&str], at: Instant) -> Vec<ToolExecResult> {
        let calls: Vec<ToolCallRequest> = names.iter().map(|name| call(name)).collect();
        let mut finished = result();
        budget.charge_at(&calls, &mut finished, at);
        finished
    }

    #[test]
    fn reading_rounds_are_told_to_finish_at_150_seconds_and_stop_at_300() {
        let start = Instant::now();
        let budget = ReadingBudget::starting(true, FINISH_AFTER, STOP_AFTER, start);
        let after = |seconds| start + Duration::from_secs(seconds);
        assert!(
            !round(&budget, &["web_search", "web_fetch"], after(100))[0]
                .content
                .contains("almost used up")
        );
        assert_eq!(budget.phase(), Phase::Open);
        assert!(
            round(&budget, &["web_fetch"], after(160))[0]
                .content
                .ends_with(FINISH_NOTE)
        );
        assert_eq!(budget.phase(), Phase::Finish);
        assert!(budget.refusal(&call("web_fetch")).is_none());
        round(&budget, &["web_search"], after(310));
        assert_eq!(budget.phase(), Phase::Spent);
        let refused = budget.refusal(&call("web_search")).unwrap();
        assert!(refused.content.contains("used up") && !refused.is_error);
        assert!(budget.refusal(&call("workspace_bash")).is_none());
        assert!(budget.refusal(&call("browser")).is_none());
    }

    #[test]
    fn a_round_with_any_other_tool_never_counts_so_a_mixed_job_is_not_cut() {
        let start = Instant::now();
        let budget = ReadingBudget::starting(true, FINISH_AFTER, STOP_AFTER, start);
        let mut at = start;
        for _ in 0..10 {
            at += Duration::from_secs(120);
            round(&budget, &["web_search", "workspace_bash"], at);
            at += Duration::from_secs(120);
            round(&budget, &["workspace_write"], at);
        }
        assert_eq!(budget.phase(), Phase::Open);
        assert!(budget.refusal(&call("web_fetch")).is_none());
    }

    #[test]
    fn long_research_doubles_the_limits_and_background_work_has_none() {
        for request in [
            "Do a deep research on hackathons",
            "Take your time and be thorough",
            "\u{639}\u{627}\u{64a}\u{632} \u{628}\u{62d}\u{62b} \u{639}\u{645}\u{64a}\u{642} \u{639}\u{646} \u{627}\u{644}\u{647}\u{627}\u{643}\u{627}\u{62b}\u{648}\u{646}\u{627}\u{62a}",
            "\u{62f}\u{648}\u{631} \u{643}\u{648}\u{64a}\u{633} \u{648}\u{62e}\u{62f} \u{648}\u{642}\u{62a}\u{643}",
        ] {
            let long = ReadingBudget::new(true, request);
            assert_eq!(long.finish_after, FINISH_AFTER * 2, "{request}");
            assert_eq!(long.stop_after, STOP_AFTER * 2, "{request}");
        }
        let plain = ReadingBudget::new(true, "find hackathons");
        assert_eq!(plain.stop_after, STOP_AFTER);
        let start = Instant::now();
        let background = ReadingBudget::starting(false, FINISH_AFTER, STOP_AFTER, start);
        round(
            &background,
            &["web_fetch"],
            start + Duration::from_secs(1_000),
        );
        assert_eq!(background.phase(), Phase::Open);
        assert!(background.refusal(&call("web_fetch")).is_none());
    }
}
