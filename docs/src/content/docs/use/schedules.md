---
title: Schedules
description: Ask Nod to do something later or regularly, and review each run.
sidebar:
  order: 3
---

Ask Nod to do something later or regularly, and it saves a schedule. A schedule runs while Nod is open and the computer or server is awake.

## Create a schedule

Ask in chat:

- "Every weekday at 8:00, summarize my calendar and anything urgent in my inbox."
- "Tomorrow at 15:00, remind me to call the landlord."

A schedule is **One time** or **Recurring**. Nod tells you when it is saved and when it runs next. If the same name, prompt, time and chat already exist, Nod keeps that schedule instead of adding a copy.

The create route takes:

| Field      | Meaning                                                    |
| ---------- | ---------------------------------------------------------- |
| `title`    | Short name for the page                                    |
| `prompt`   | What the run should do                                     |
| `kind`     | `once` or `recurring`                                      |
| `runAt`    | When a one-time run fires                                  |
| `cron`     | Five-field cron for a recurring run                        |
| `timeZone` | IANA zone; Nod uses the owner's zone when it can           |
| `watch`    | Optional connected app IDs for a check that needs a change |

A recurring run uses a cron expression and a time zone. Nod computes `nextRun` from those, not from the time you saved the schedule. Set the time zone in **Settings → General** if it is wrong.

## When a schedule runs

A schedule fires only while Nod runs:

- **Windows app:** Nod must be open and the computer awake. Closing the window to the notification area is enough. **Quit Nod** stops it. Sleep stops it too.
- **Server:** the headless process keeps running after you close a client. The machine must stay up.

A one-time run that comes due while Nod was stopped runs once when Nod starts again. A recurring run that is more than 15 minutes late is saved as **skipped** and waits for its next time. A run Nod had started but didn't finish before a restart is marked failed and is not retried.

A scheduled run can:

- read public pages in the browser, scroll, wait and take a screenshot;
- read workspace files and run workspace read tools;
- read a connected app tool that declares itself read-only;
- write a note in chat or create a page.

It can't:

- click, fill, type, press a key, run a page script or answer a dialog;
- run `workspace_bash`;
- read or change a file on your PC;
- change a schedule or a setting.

## Review runs

Open **Scheduled** and select a schedule's name. Runs are newest first, with their time, status, the start of the result and a cost when pricing is known. Select **Load earlier runs** for older results.

The page shows:

- **Skipped:** a run that came due while Nod was stopped and was then skipped.
- **Failed:** the model or a tool stopped the run. The error keeps the provider's specific reason.
- **Succeeded:** the reply was saved.
- **Run now:** starts one extra run with the saved prompt. It doesn't change the next scheduled time, and it works while the schedule is paused.
- **Pause:** keeps the row and its history but stops timed runs.
- **Delete schedule:** stops future runs. A chat request to delete asks for an approval card unless your latest message already names the schedule and asks to delete it.
- **Edit schedule:** changes the name, prompt or timing.

The schedule's model is the one chosen for **Schedules** in **Settings → Models**, unless you picked one on its row.

## Limits

- A schedule can't create another schedule or start task sessions.
- A scheduled run can't approve a browser mutation. A change it needs waits for you in chat.
- A scheduled run can't read Desktop, Documents or Downloads, even with local files on.
- Nod doesn't watch app activity between runs. A schedule runs only at its saved time.
- A missed run isn't retried automatically; use **Run now** after you check it.

## Where this is enforced

[`nod-rs/src/api/schedules.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/schedules.rs) stores and edits a schedule. [`nod-rs/src/api/schedule_runner.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/schedule_runner.rs) decides when a run is due, records a skipped run session and starts the turn.

## Related resources

- [Scheduled work](/use/tasks/)
- [Threads and turns](/how-it-works/threads-and-turns/)
- [Approvals and browser steps](/trust/approvals/)
- [Spending and usage](/use/spending/)
