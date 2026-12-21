---
title: Threads and turns
description: How a message, schedule and reply become a turn in the Rust server.
sidebar:
  order: 2
---

This page explains how Nod turns your messages and schedules into work, and what a turn can and can't do.

The short version: one thread holds the chat for one bot or room. Sending a message stores it and starts one turn in a worker thread. A turn calls the model, runs tools, saves its reply and ends. A scheduled run starts a turn with the schedule's saved instruction. Turns in one thread run one at a time, and nothing is retried automatically.

## One thread per bot

The active thread ID is a setting in PostgreSQL. Each bot, and each group room, has its own ID. The web client and the desktop app use the same bot record, so they reach the same thread.

A thread holds:

- its messages, each with a `threadId`, role, sender and time;
- its turns, each with a status and an optional error;
- the bot's name, description and owner instructions;
- the bot's memory notes and allowed apps.

The thread ID is also the workspace folder: `/workspace/<thread ID>`. The browser bridge receives the same ID. Files and page state stay with the thread, not the channel.

## Every send is a turn

A turn is one run of the Rust agent loop. The server creates a `turns` row with status `queued` and a source of `user`, then starts a worker thread.

| Source     | Created by                                                                                     | What the turn does                                                                    |
| ---------- | ---------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- |
| `user`     | A message in chat, a message from your paired Telegram or WhatsApp, or a choice answered there | Builds the system prompt from the bot and its memory, then runs the model and tools.  |
| `schedule` | A due schedule                                                                                 | Uses the schedule's saved prompt as the question, with the schedule's chat and model. |

There is no separate task, observer or event turn in this build.

A message from your paired Telegram or WhatsApp is a turn in the main thread. `channels/turn.rs` in [`nod-rs/src/api/channels.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/channels.rs) first runs a command (`/clear`, `/stop`, `/tasks`, `/help`) or checks whether the text answers a waiting approval. Otherwise it queues the message, in order, and a worker sends it through the same path as a chat message, with `channel` set on the message and the turn. A phone turn has no commands in the private computer, local files, own Chrome, saved sign-in, handoff or upload, and it can't change a bot or a rule without a card. A forwarded message runs with none of your words and is marked as outside content. The reply is saved in the main thread and sent to the phone, split into parts when it is long. After a restart, a message that hadn't started runs once, in order; a started or old one is reported as missed.

Before it loads the history or calls the model, every turn takes its thread's lease: a chat message, a Telegram or WhatsApp card answer, a brief from another bot, a scheduled run and a task turn alike. While another turn holds the lease, the new turn stays `queued` for up to 30 minutes, then fails with that cause. At most 8 turns can wait on one thread, and one more fails at once. A turn can't start a second turn on its own thread. A turn refused by the lease is never run again.

A schedule fires only while Nod runs. With the Windows app, Nod must be open and the computer awake. On a server, the schedule runner runs with the server process. Its result is saved in the schedule's run history; the schedule doesn't write into the bot's chat. If a recurring run comes due after Nod was stopped for longer than the late window (15 minutes), the run is saved as **skipped** and the next time runs. A one-time run that comes due late runs once. Nod never retries a failed model request as a new turn.

## The turn loop

```mermaid
flowchart TD
  send[Owner message or due schedule] --> row[Save message and turn<br/>status queued]:::accent
  row --> lease[Take the thread lease<br/>status running]
  lease --> prompt[Build the bot system prompt]
  prompt --> history[Load the thread messages]
  history --> model[Ask the selected model]
  model --> call{{Tool calls?}}
  call -- yes --> tool[Run one tool and save its result]
  tool --> model
  call -- no --> save[Save the reply]
  save --> endTurn[Turn succeeded]:::go
  model -- error --> fail[Turn failed<br/>keep the specific error]
```

A turn runs at most eight model rounds. After a round with no tool call, the reply is saved and the turn succeeds. A model error, a tool error that the model doesn't recover from, or a Stop ends it. The error keeps the provider's specific reason and status; Nod doesn't replace it with a generic message.

The worker writes the turn status and the reply to PostgreSQL. The web client reads that state through `/api/chat` and an SSE refresh; it doesn't receive the model session itself.

## Stop and failures

**Stop** marks the thread's queued and running turns `cancelled` in the `stopped-turns` collection and clears the live activity line. The running turn checks that marker before each model round, before each tool call and before it saves a reply, so no further tool runs once you press Stop. A model request already in flight can still finish, and an outside action that already started can still complete.

Stop does not retry a model request or a tool. The next message starts a new turn with the saved messages as history.

A failed model request is posted as a normal assistant message with the provider and model, the service's reason, its HTTP status when present, and useful details after known secrets are removed. The turn is `failed`. The next message can try again.

When a turn fails or is stopped after it made tool calls, or is stopped at all, the chat state carries a ready-made request for the newest turn. The **Continue** button sends it as an ordinary owner message, one short sentence that reads the same in any chat: continue where you left off without repeating what finished, and check first anything that failed partway or whose result is uncertain. It names no step, address or command, so it counts as no one's permission for an action. What failed or is uncertain reaches the model in its notes for the next request, marked as untrusted data from the earlier turn.

A tool result that arrives after Stop is not added to the reply. A browser step that may have run becomes **uncertain**; Nod doesn't retry it. See [One use, one result](/trust/outcomes/).

## Reset

`/clear` in chat starts a fresh history in the same thread: running turns are cancelled, older messages are hidden from the chat but stay in search, results of earlier tasks stay visible but are no longer sent to the model, and the workspace folder and browser state stay. Schedules stay configured.

`POST /api/thread/reset` starts a new thread for the bot and archives the previous one. `/api/thread/stop` stops the current thread's active work.

## Related resources

- [Architecture](/how-it-works/architecture/)
- [The agent runtime](/how-it-works/agent-runtime/)
- [Schedules](/use/schedules/)
- [One use, one result](/trust/outcomes/)
- [Chat with Nod](/use/chat/)
