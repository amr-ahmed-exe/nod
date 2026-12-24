---
title: Task sessions
description: How chat hands long read-only work to a task with its own session.
sidebar:
  order: 5
---

Chat can hand long read-only work to a task with the `task` tool. A task has its own session, keyed by the task's ID, separate from the chat thread and from every schedule.

## How a hand-off works

- `start` needs a title, what done looks like and one short acknowledgement for you. It saves the task, posts that acknowledgement in chat and queues the task's first turn together. An open task with the same `key` is reused instead of started again. If its last turn failed, starting it from chat queues a new turn.
- `update` changes the title, steps, what is being waited for (each as who and via), the current step or `nextCheck`, an ISO time with an offset. A task whose `nextCheck` has passed and that has no turn queued or running gets one planned-check turn, once per check, and `nextCheck` is cleared. A planned check is not asked for a result when it ends silently, and it grants no permission. A task can call `update` and `finish` for itself from its own turn. `finish` closes the task with a short result that is posted in chat, and the Scheduled page's done list jumps to it. If you wrote again after the task began, the first `finish` is held once and returns a 60-character sample of your latest message, so the model can write the result in the language you now use; the next `finish` closes the task. `list` shows open tasks. `reply` forwards your own message to the chosen open tasks. `reply` with `retry` reopens one finished task, only when it was started from chat within the last day, its result is the latest message and you asked to try it again; Nod never reopens a task by itself. `stop` with an ID stops one task, and with no ID stops all open tasks. Schedules are kept.
- After a start, the rest of that chat turn may only reply, ask, use memory or skills, search tools or start another task. Anything else is refused with a note that the task does this work, so the work isn't done twice.
- A task ends with plain text, which becomes its result. A task that ends with nothing is asked once for its result; if it is still empty the turn is marked failed.
- While a task has a turn queued or running, the chat message that started it, the messages forwarded to it and its first message stay out of the conversation context that schedules and other tasks load. They return when the task's turn ends.
- A task result, a progress message and a failure notice also go to the chat app you wrote from last, like schedule results.
- When the request that hands over the work has already read private or outside content, such as a mail or a web page, the task starts with the same marks, so it doesn't follow links it finds on pages. A reply you send to a task carries the marks the same way. What earlier requests read isn't carried.
- Up to 12 tasks can be open and 3 run at once. A turn left queued or running when Nod closed is marked failed on the next start and never re-run on its own.
- A reply you send to a task is added to its brief. When the brief passes 8,000 characters, the middle is left out with a note, and the start and the newest replies stay.

## Work from a tag

A message in the main chat that tags a bot (see [Bots](/use/bots/#tag-a-bot-in-the-main-chat)) starts a task without the `task` tool, one per tagged bot. The server checks every tag first: the bot must exist, its name must match, and each tag must sit on an `@` in the text. A bad tag refuses the whole message and saves nothing.

- The task is saved in the bot's own thread with the bot's model, instructions and app list. Its brief is your message with a note that it grants no permission, so the same read-and-draft limits apply as for any task. Attached files are copied into the task's own workspace under `attachments/`, where its write tools cannot change them; a failed copy is named in the brief with its reason.
- A short line under your message in the main chat carries the task's card. A quiet starter message marks the task in the bot's chat.
- The task's finish, failure and pause messages are saved quietly in the bot's chat and copied once into the main chat under the bot's name. The copy reaches Nod's next turn marked as a message from a bot, never as your words.
- `stop` with a `botId`, from the main chat only, stops every open task of that bot. `stop` with an ID stops one task.

## Work for your bots

In the main chat you can also say it in plain words, such as "let Scout look for jobs and Max check the prices". Nod then calls `task` `start` with `botId` for one bot, or `assignments` (up to 5, each with a bot, a title, what done looks like and an optional brief) for several. It works only in the main chat, in a turn you started. Bot names are matched against your own list of bots; a bot that is unknown or removed refuses the whole call with the reason, and nothing is saved.

- Each bot gets a task like a tagged one, with the bot's model, instructions, skills and app list. Its brief holds Nod's brief and your message, both marked as context that grants no permission.
- With one bot, its result comes back to the main chat the same way a tagged bot's does.
- With `assignments`, one line under your message carries a parent task, and each bot's task names it as `parentId`. Each result, failure or pause is copied into the main chat as it happens.
- When every part is finished, failed or stopped, the parent gets one turn that reads the results as untrusted data and writes one summary. A part that paused for you keeps the parent waiting until you answer or stop it.
- **Stop** on the parent stops every part. Removing a bot stops its tasks. A part cut off by a restart counts as failed, so the parent still gets its summary. Nothing is retried.
- Neither a part nor the parent can plan a later check.

## Limits

- One run of a bot's task stops after 30 minutes, and the same spend check-in as other tasks applies. The parent of several parts counts toward the 12 open tasks.
- A task can read and draft only. It can't change an app, send, book or ask for an approval card, so anything of that kind stays in chat. The brief grants no permission.
- A task can't start tasks, give a bot work or change schedules, so bots can't pass work to each other in a loop.
- A schedule run can't start a task.

## Related resources

- [Threads and turns](/how-it-works/threads-and-turns/)
- [Schedules](/use/schedules/)
- [Workspace and files](/use/workspace/)
- [Architecture](/how-it-works/architecture/)
