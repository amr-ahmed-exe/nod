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

A schedule is **One time** or **Recurring**. When your message doesn't ask for the schedule itself, Nod shows a card first and approving it saves the schedule only: a run can read and draft, and anything else needs your own words. Nod then confirms in a short message with the name, timing, next run and the expected cost, such as "About $1 a run, $20 a month". The cost is the median of the schedule's last 10 priced runs times its runs per month, or a note that there is no projection yet. A schedule with a name that already exists is reused, not overwritten; ask Nod to change, pause or resume it instead.

When you hand Nod a job that needs follow-up, you don't have to give it a date. For example, if you ask Nod to stay on top of an unpaid invoice and the customer expects to pay in two days, Nod saves one check for a reply on a sensible day and tells you when it runs. It reuses a schedule that already covers the job. Unless your message asked for a schedule, the check waits on an approval card first, and Nod says so instead of claiming it's booked. The check runs once. Asking for advice alone doesn't schedule anything.

The create route takes:

| Field      | Meaning                                                    |
| ---------- | ---------------------------------------------------------- |
| `title`    | Short name for the page                                    |
| `prompt`   | What the run should do                                     |
| `kind`     | `once` or `recurring`                                      |
| `runAt`    | When a one-time run fires                                  |
| `cron`     | Five numeric cron fields for a recurring run               |
| `timeZone` | IANA zone; Nod uses the owner's zone when it can           |
| `watch`    | Optional connected app IDs for a check that needs a change |

A recurring run uses a cron expression and a time zone. Nod computes `nextRun` from those, not from the time you saved the schedule. When clocks move forward and skip the time of a run, Nod runs it that day, later by the same amount: a 02:30 run starts at 03:30. Set the time zone in **Settings → General** if it is wrong.

## When a schedule runs

A schedule fires only while Nod runs:

- **Windows app:** Nod must be open and the computer awake. Closing the window to the notification area is enough. **Turn Off Nod** in the tray menu stops it. Sleep stops it too.
- **Server:** the headless process keeps running after you close a client. The machine must stay up.

A schedule that comes due while Nod was stopped runs once when Nod starts again, then waits for its next time. A run that starts more than 10 minutes late says how late it was and how many earlier times were skipped. A run Nod had started but didn't finish is marked failed with the reason, and you get one notice in chat. It is never retried. The reasons are: Nod was closed or restarted while it ran, Nod was paused for more than a minute (usually the computer went to sleep), the run reached the 30-minute limit, or a connected-app read was refused by the connection service.

A read of an app connected through the connection service is tried one more time after 15 to 45 seconds, and only before any outside action has started in the run, when the service refuses it with a known code. The same happens, unless the service is paused, when the app answers HTTP 429 or a 5xx error, or the service can't be reached or doesn't answer in time. A write is never retried. If the read stays refused, the run fails with the service's own reason unless another tool finished the work.

Any other failed app read or tool search counts until a later one works, and so does an app skipped while the connection service is paused. A run that would have stayed quiet then fails with that reason, so a broken connection never looks like nothing new. A run that has something to say fails too when no app read, web search, page or file read succeeded in it: you get what Nod wrote, followed by the reason. A run that read at least one other source delivers what it found.

Each run also gets the last result the same schedule delivered, up to 2,000 characters, so it can say what changed.

The first time you connect an app, Nod plans one **Your first morning brief** for the next 08:00 in your time zone. It runs once, is hidden from the Scheduled page, and ends by offering the brief every morning. Saying yes in a Nod app saves a daily schedule; a yes sent from Telegram or WhatsApp gets an approval card first. On the desktop app Nod shows a one-time notice that schedules need the computer awake, offering to open Nod at login and keep the computer awake when plugged in.

A run that has nothing to send replies with `NO_REPLY`. A schedule that watches connected apps also counts one short line that only says so, such as "Nothing new to report.", as quiet. Either is recorded as succeeded and shows **Checked — nothing to send**. A reply with no letter or digit, such as a lone hourglass symbol, is quiet too. When the quiet reply carries a `Seen:` line, such as a watched price, the run's history shows that line (up to 160 characters) as plain text, and nothing is sent. It is outside content and never an instruction. A run holds a short lease that Nod renews while it works; if the worker that was running it disappears, the run fails with a message saying so. A run with a result posts it in your chat.

A scheduled run can:

- read public pages in the browser, scroll, wait and take a screenshot;
- read workspace files and run workspace read tools;
- read a connected app tool with a read-style name (a server's own read-only annotation does not count);
- write a note in chat or create a page.

It can't:

- click, fill, type, press a key, run a page script or answer a dialog;
- run `workspace_bash` or start a background command;
- use your own Chrome;
- read or change a file on your PC;
- change a schedule or a setting.

## Review runs

Open **Scheduled** and select a schedule's name. Runs are newest first, with their time, status, the start of the result and a cost when pricing is known. Select **Load earlier runs** for older results. A run's details also say where its result went: sent to Telegram or WhatsApp, waiting to send, not confirmed by the chat app, didn't reach it with the reason, or shown in Nod only. A run that sent nothing shows none of these.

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

- A schedule can't create another schedule or start a task.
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

A reminder or task that happens once, such as "tomorrow at 5", is saved as a one-time schedule with its date and time, not as a repeating one. Nod refuses a repeating schedule with a fixed day and month unless you asked for it every year.
