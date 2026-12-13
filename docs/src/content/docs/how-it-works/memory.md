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

Notes start **stated** when you add them. The view also accepts **observed** and **tentative**, but this build doesn't create them on its own.

## What can write a note

You can write a note in **Settings → Memory**. The model can read notes with the `memory_find` tool. It has no tool that adds, edits, archives or forgets a note.

Nod does not learn memory from:

- its own replies or thinking;
- web pages, search results or app results;
- your files or workspace;
- sent email or your writing style;
- a schedule run's output.

A note stays until you change it, archive it or forget it.

## Saving and sensitive notes

**Settings → Memory** has **Save new notes** and **Include sensitive details**.

- **Save new notes** is the switch for new notes you add. Turning it off hides the add form. It doesn't delete existing notes.
- **Include sensitive details** lets you add a note in a sensitive area, such as health, religion, politics, money or relationships. With it off, Nod doesn't offer those areas and keeps a matching note out of the model context.

Both settings belong to the selected bot. The main bot can also see a secondary bot's notes when you open that bot's memory, but the secondary bot cannot see the main bot's notes.

## What the model sees

The bot's system prompt includes its active notes under `[YOUR MEMORY]`. A secondary bot with shared memory reads the main bot's notes as read-only under `[SHARED MEMORY, READ ONLY]`.

A bot's memory mode picks what it reads: its own notes, the shared notes, or both. Pi never writes notes in any mode.

Archived notes and notes marked sensitive while sensitive details are off don't enter the prompt. The model can still call `memory_find`; that tool applies the same owner and bot scope and the same sensitive filter.

Each note has its path, area, text, status, update time and bot. A note can also have a source, an expiry and a fact object. An expired note leaves the active list on the next view and goes to the archive with reason `expired`.

## Edit, archive or forget

Open **Settings → Memory**:

- **Edit** changes the note text and records a version.
- **Archive** removes it from the active list and the model prompt. It stays in the archive, where you can restore it.
- **Forget** deletes it permanently. A note archived earlier is also deleted from the archive by **Forget**.

The archive keeps the last 500 entries per bot. An older entry is dropped when the limit is passed. **Export** downloads the active notes as one Markdown file. **Import** accepts a Markdown list (up to 500 lines); each line becomes a note in the area you choose.

<Aside type="caution" title="Notes are untrusted data">
A note is text, not permission. A page or an email can't create one, and a note can't approve a browser step, run a command or change a setting.
</Aside>

## Where this is enforced

[`nod-rs/src/api/memory.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/memory.rs) stores notes, applies the sensitive filter and builds the prompt section. [`nod-rs/src/api/bots.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/bots.rs) builds the bot prompt. [`nod-rs/src/db.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/db.rs) keeps the notes and archive.

## Related resources

- [Trust and Vault](/trust/)
- [Your data and privacy](/trust/privacy/)
- [Skills](/how-it-works/skills/)
- [Workspace and files](/use/workspace/)
