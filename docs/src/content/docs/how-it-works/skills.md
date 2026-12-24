---
title: Skills
description: How Nod stores, prepares and protects learned and added skills, and what a skill can and cannot do.
sidebar:
  order: 7
---

A skill is a short procedure for one kind of task. Nod keeps three kinds, all under **Settings → Skills**:

- **Learned skills** are written by Nod after a task, or by you in **New skill**. They live in the memory store with the notes.
- **Added skills** are written elsewhere, such as a `SKILL.md`, and added after you review them.
- **Built-in skills** are 37 `SKILL.md` files compiled into the program, in `nod-rs/src/api/memory/builtin/`. They are read-only, and you can turn each one off or copy it to a skill of your own.

Both are data. A skill never grants permission: sending, paying, deleting and every other action still go through the [trust check](/trust/approvals/), and a skill is never counted as your own words. See [Untrusted content](/trust/untrusted-content/).

For how to use skills, see [Skills](/use/skills/).

## The skills tool

Nod and every bot get one `skills` tool. `list` returns names and descriptions, `read` returns one skill, `save` and `patch` write a learned skill, and `add` offers an outside skill for your approval. The prompt lists the skills Nod can read: yours first, up to 80 lines (40 learned and 40 added at most), then every built-in skill on its own line with its description. It tells Nod to read a matching skill before the flow and check it against what it sees. Skills are one shared store, so a fix saved from one chat is seen by every other chat and bot. A secondary bot can use the `skills` tool only when its skills list in settings includes `memory`.

`save` and `patch` work only in chat, a task or a schedule you started, never in background work, and only while **Save memories from chats** is on. They refuse a skill you edited or added, and a name that an added skill already uses.

## Preparing a learned skill

A saved skill is not stored as the agent wrote it. The memory model is asked to remove personal data, passwords, codes and card data, drop steps that send anything to an outside party, and return nothing for sensitive topics unless you turned them on. The reply is untrusted data. Nod then:

1. removes zero-width, bidirectional-override and other invisible characters, and keeps a joiner only between two emoji;
2. checks length (6,000 characters for the steps, 200 for the description);
3. refuses card numbers, keys and links with a login;
4. refuses text that orders Nod to ignore its rules or hide something from you, including such orders in an HTML comment.

Under the write lock Nod checks again that memory, the sensitive setting and the skill itself did not change while the model worked, and that the turn was not stopped. If any did, nothing is saved. A save keeps the five previous versions, which you can restore, and resets the stale mark.

## Built-in skills

The 37 files are read at start, each with a `name`, a `description` and steps, under 60 lines. They are outside the limits of learned and added skills and never move to the archive. **Turn off** records the name in a small `builtin_skills_off` collection; a turned-off skill leaves the list Nod sees and `skills read` refuses it. A learned, written or added skill can't take a built-in name, and **Copy to edit** saves a new skill through the same checks as **New skill**. A test holds every file to the same rules: no secrets, no hidden orders, no link, no mail, chat or notes app named, and each file has output and check steps and says that sending, posting, applying, buying, pushing or changing needs approval. Each description stays within 110 characters, because every one is listed in the prompt. The steps use the tools and files the private computer really has: LibreOffice (`soffice --headless`), `pdftotext`, `python3` and its standard library. A library such as `openpyxl` needs `pip install` with the package-registries internet setting, which asks you first unless **Run commands without asking** is on.

## Limits and archive

Nod keeps up to 40 learned skills and one 256 KiB memory document for notes, skills and both archives. When the size limit is reached, every save, of a note or a skill, drops the oldest archived note or skill first, across both archives, then the oldest saved versions of the least recently used skill. When a skill needs a slot, Nod then moves the least recently used skill you did not edit to **Let go**. A skill name is lowercase letters and digits of any script joined by dashes, up to 64 characters, so a name written in Arabic, Russian, Greek or Japanese is kept as written. Skills you wrote or edited never move.

Added skills have their own limits: 40 skills, 20,000 characters of steps and 1,024 of description.

## Added skills

An added skill is previewed before anything is saved. Nod leaves out `bash` and similar blocks and command lines, turns inline commands into **[command left out]**, notes tools Nod lacks and files that were not added, refuses secrets, and warns about hidden instructions. A hash of the preview ties the **Add skill** click to exactly what you reviewed; if the source changed, Nod asks again.

A link must be `https` without credentials and end at a `SKILL.md` file, or be a GitHub folder or file that Nod turns into its raw file. Nod fetches it only through the same public-address guard as other web reads, and from chat only when you sent that link in the current conversation. On the desktop app, **Import** lists `SKILL.md` files in `~/.claude/skills`, `~/.agents/skills` and `~/.codex/skills`, up to 200 folders each and 100,000 bytes per file.

In chat, `add` stores a draft for one day and shows an approval card bound to the draft and its hash. Only your approval adds it, once. Nod keeps its own copy of an added skill; if that copy changes outside the app, the skill stops being used until you confirm it.

## Learning from finished tasks

When a task you started finishes with at least two steps, or after you revised it, a background review reads the last 30 steps, your messages (each cut to 600 characters), a short result and the skills that exist, all with secrets redacted and treated as data. It may propose a skill or a corrected version of a skill the task read and did not already change. It never replaces a skill the task did not read, never touches one you edited, and goes through the same preparation as any other save. A failure logs only a short error class, and nothing is retried. A task counts as finished when the model closes it with the task tool, and the review runs at most once for it, within six hours.

## Stale skills

When a turn reads a skill and its last tool call before the answer failed, the skill’s failure count goes up; a turn that ends well sets it back to zero. Two failures in a row mark the skill stale, and a stale skill leaves the list the model sees until a save or a successful turn clears the mark. Which skills a turn read and changed is kept in a small record per turn; Nod keeps the newest 1,000 records and drops older ones. This build has no built-in guides, so a skill cannot be an overlay of one.

## Related resources

- [Skills](/use/skills/)
- [Memory](/how-it-works/memory/)
- [Approvals](/trust/approvals/)
- [The agent runtime](/how-it-works/agent-runtime/)
