---
title: Scheduled work
description: See schedules, their runs and the work selected in chat.
sidebar:
  order: 2
---

import { Aside } from '@astrojs/starlight/components';

The **Scheduled** page holds the schedules you made and their recent runs. Open tasks that Nod started from chat appear in their own list, and a finished task has a **Jump to finish** control that scrolls to its result. See [Task sessions](/how-it-works/task-sessions/).

When a task needs you, open it on the **Scheduled** page and answer there: type a reply, pick one of the choices or allow or deny a card, without leaving the page. Your answer is posted in the chat the question was asked in, so the task continues. A browser handoff still opens its chat.

## What the page shows

- **Schedules:** each row has a name, timing, next run, model and pause switch.
- **Runs:** select a schedule's name to read its runs, newest first. A run shows its time, status, the start of its result and its cost when pricing is known.
- **Run now:** the play button starts one extra run with the saved prompt. It doesn't change the next scheduled time.
- **Edit:** change the name, prompt or timings. A name or timing change keeps the prompt and model.
- **Delete:** stops future runs and keeps past runs in [Usage](/use/spending/).

## What has no card

A task is for long read-only work only; it can't change an app, send or book. A schedule is the work that starts later. A task also starts when you tag a bot in the main chat, see [Bots](/use/bots/#tag-a-bot-in-the-main-chat).

If a message asks Nod to keep watch on something, it can create a schedule. The schedule's run appears in chat where you set it up.

:::caution[No background observer]
Nod doesn't read your apps on its own, prepare private drafts in the background or send a nudge when something arrives. A schedule runs only at its saved time, and only while Nod is running.
:::

## Stop and reset

**Stop** in chat ends the running turn and helps cancel queued or running turns in the thread. A schedule stays enabled unless you pause it.

A stopped task's card says why: you stopped it, Nod stopped it from chat, or its bot was removed. When the task already had a result, the card shows the result, with the reason next to the time it stopped.

`/clear` starts a fresh chat and workspace for the same bot. Schedules stay configured and appear on the same page. Previous runs stay in Usage and chat search.

Reset the whole profile with **Remove all data** in **Settings → Privacy & data**. See [Your data and privacy](/trust/privacy/).

## Related resources

- [Schedules](/use/schedules/)
- [Threads and turns](/how-it-works/threads-and-turns/)
- [Spending and usage](/use/spending/)
- [Chat with Nod](/use/chat/)
