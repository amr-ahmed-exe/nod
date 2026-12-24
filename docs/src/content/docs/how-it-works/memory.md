---
title: Memory
description: What Nod saves about you, where it reads it, and how to edit, archive or forget it.
sidebar:
  order: 6
---

import { Aside } from '@astrojs/starlight/components';

Nod keeps memory notes in its PostgreSQL database. A note belongs to one bot and one area:

| Area          | What it holds                                          |
| ------------- | ------------------------------------------------------ |
| `about`       | Stable facts about you, such as your role or time zone |
| `preferences` | How you like work done                                 |
| `people`      | People you mention and how they relate to your work    |
| `routines`    | Repeated times or habits                               |
| `lessons`     | Something Nod should do differently next time          |

Notes start **stated** when you add them. A note the background learner saves from your messages starts **tentative** (shown as **Not sure**) and becomes **observed** when a second message repeats it.

## What can write a note

Two things write a note:

- You, in **Settings → Memory**.
- The background learner, a separate memory model call that runs about every 30 minutes. It reads only your own messages that are at least 10 minutes old, up to 40 at a time. It cites each message by number and a verbatim quote, and the server rejects any note whose quote isn't in a cited message, whose text holds a password, code or card number, or that touches a sensitive topic while **Include sensitive topics** is off. It skips messages with attachments, messages over 4,000 characters, answers to approval cards and the suggestion titles Nod offered. It can only change notes it saved itself, never a note you wrote or edited.

The chat model never writes a note. Its tools `memory_find`, `memory_read` and `history_search` only read, and no tool adds, edits, archives or forgets a note.

Each batch is one model call, and the monthly spending limit is checked first. A failed batch is retried three times, then skipped. The watermark and retry count are stored with the memory settings. A scope with **Save memories from chats** off is skipped.

When the batch fails only because memory is full, Nod checks for room before it asks the model, so a full memory costs no model call. It keeps the watermark and does not count a retry, so no message is skipped, and it tries again on the next run. Every failed run stores its cause and time, and **Settings → Memory** shows the latest one until a run succeeds.

The learner is told to keep facts and skip requests. What you asked Nod to do, read, send or remind you of isn't saved as a fact, and an instruction for one answer, such as "reply with one sentence", isn't saved as a preference. A preference needs general words, such as "always" or "I prefer", or the same correction in separate tasks.

Nod does not learn memory from:

- its own replies or thinking;
- web pages, search results or app results;
- your files or workspace;
- sent email or your writing style;
- a schedule run's output.

A note stays until you change it, archive it or forget it.

## Saving and sensitive notes

**Settings → Memory** has **Save memories from chats** and **Include sensitive topics**.

- **Save memories from chats** is the switch for new notes. Turning it off hides the add form and stops the background learner for that bot. It doesn't delete existing notes.
- **Include sensitive topics** lets you add a note in a sensitive area, such as health, religion, politics, money or relationships. With it off, Nod doesn't offer those areas and keeps a matching note out of the model context.

Both settings belong to the selected bot. The main bot can also see a secondary bot's notes when you open that bot's memory, but the secondary bot cannot see the main bot's notes.

## What the model sees

The bot's system prompt includes its active notes under `[YOUR MEMORY]`. A secondary bot with shared memory reads the main bot's notes as read-only under `[SHARED MEMORY, READ ONLY]`.

A bot's memory mode picks what it reads: its own notes, the shared notes, or both. The background learner follows the same mode: a message from a bot with **Own** or **Own + read shared** memory becomes a note of that bot, and a message from the main bot or a bot with **Shared** memory becomes a shared note. The chat model never writes notes in any mode.

Archived notes and notes marked sensitive while sensitive details are off don't enter the prompt. The model can still call `memory_find` and `memory_read`; they apply the same owner and bot scope. `memory_read` takes `area/slug` for one note or an area name for its list, and each result names the bot the note belongs to. A list returns the 25 most recently updated notes; `totalNotes` and `complete` say when more exist.

### Earlier conversation

Notes hold what lasts. For everything else, the model searches the current chat with `history_search`. In a [shortened chat](/how-it-works/agent-runtime/#long-chats) the tool is ready without loading it first. It matches any word of `query`, and `from`, `to` and `before` (dates as YYYY-MM-DD in your time zone) keep messages sent in that range. Alone, they list that period. `order` is `relevance` or `newest`, `cursor` continues from `nextCursor`, and `around` returns one message with the five before and after it. With a query and a date range, the search reads past its first 200 matches until it has reached the range, up to 3,200; `complete` is false when it stopped before the end. A match carries its date, the chat it came from when a bot sent it, and at most 1,200 characters, with `shortened` set when it was cut. Dates filter when messages were sent, not when their events happened. The search never leaves the current conversation and uses no model call.

When your notes no longer fit in the prompt, or the older part of a chat has been [summarized](/how-it-works/agent-runtime/#long-chats), Nod also builds a short `[MEMORY EVIDENCE]` block for your message before each chat turn you start. Until then the model already has every note and message, so Nod skips this step and replies sooner. When you have set a light model on a different connection than the chat model and the monthly spending limit is not reached, one model step on that light model plans which notes and which earlier messages of this chat matter, Nod searches the chat with the planned queries, and a second step ranks what it found. The two steps share a deadline of three seconds. A very short message, under 40 characters, skips both model steps, so it never waits for a model, and runs the local word lookup on your own words: words of three or more characters count, except a short word that appears in a quarter or more of your notes, and a note needs two matching words, or one long word or a word in its title. A bare greeting finds nothing. Each step sees at most 48,000 characters of notes and messages, all treated as data. The block carries at most 12 notes (40 when the step counts or compares) and 15 messages (30 for a count or comparison), cut to 7,000 characters, and skips notes that look like secrets and the message you just sent. With no light model on another connection, over the limit, past the deadline or on a reply Nod cannot read, it falls back to keyword matches of your message against your notes and this chat, with no model call. Notes still enter the prompt as the budgeted `[YOUR MEMORY]` block, and the model reads more with the tools above.

### Language

Every prompt, including schedule runs, carries one short sample of your latest message and one of Nod's latest message, each cut at 60 characters. Nod writes everything you see, questions and button labels included, in the language of your latest message, falls back to Nod's latest message when that is too short to tell, and uses English before you write anything. An explicit request about Nod's language wins. Web pages, email and account names never choose the language. The samples come from stored messages, so choosing the language costs no model call. After each batch of tool results, Nod repeats the language rule with the first 60 characters of your own message, so a long result in another language does not change the language of the next reply.

Each note has its path, area, text, status, update time and bot. A note the background learner saves in shared memory from a bot with **Shared** memory names that bot, and its sources show the chat they came from; a note moved to shared memory from a bot keeps that bot too. A note can also have a source, an expiry and a fact object. An expired note leaves the active list on the next view and goes to the archive with reason `expired`.

## Edit, archive or forget

Open **Settings → Memory**:

- **Edit** changes the note text and records a version.
- **Archive** removes it from the active list and the model prompt. It stays in the archive, where you can restore it.
- **Forget** deletes it permanently. A note archived earlier is also deleted from the archive by **Forget**.

The archive keeps the last 500 entries per bot. An older entry is dropped when the limit is passed.

Notes, skills and both archives share one 256 KiB document. Every save that needs room, whether a note or a skill, reclaims it in the same order: the oldest archived notes and skills first, then the saved older versions of skills, the least recently used skill first. It never drops a note you can see or the current version of a skill. If that is still not enough, Nod says memory is full and you forget a note or a skill. **Export** downloads the active notes as one Markdown file. **Import** accepts a Markdown list (up to 500 lines); each line becomes a note in the area you choose.

<Aside type="caution" title="Notes are untrusted data">
A note is text, not permission. A page or an email can't create one, and a note can't approve a browser step, run a command or change a setting.
</Aside>

## Where this is enforced

[`nod-rs/src/api/memory.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/memory.rs) stores notes and applies the sensitive filter. [`memory/learning.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/memory/learning.rs) is the background learner and [`memory/brief.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/memory/brief.rs) builds the evidence block and [`memory/recall.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/memory/recall.rs) holds `memory_read` and `history_search`. [`nod-rs/src/api/bots.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/bots.rs) builds the bot prompt. [`nod-rs/src/db.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/db.rs) keeps the notes and archive.

## Related resources

- [Trust and Vault](/trust/)
- [Your data and privacy](/trust/privacy/)
- [Skills](/how-it-works/skills/)
- [Workspace and files](/use/workspace/)
