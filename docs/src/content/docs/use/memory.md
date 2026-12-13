---
title: Memory
description: What Nod remembers about you, where it learns it, and how to review, change or forget it in Settings.
sidebar:
  order: 6
---

Nod remembers lasting facts and preferences about you, so you don't have to repeat yourself.

You can see everything Nod remembers, where it learned it, and change or forget it in **Settings → Memory**.

## What Nod remembers

| Kind            | For example                                  |
| --------------- | -------------------------------------------- |
| **About you**   | Where you work, your city, your languages    |
| **Preferences** | Window seats, short replies, metric units    |
| **People**      | Who your manager is, your partner's birthday |
| **Routines**    | You review invoices on Mondays               |
| **Lessons**     | Never send invoices from your personal email |

## Where Nod learns from

Notes come only from your own messages and what you write or paste in **Settings → Memory**. Nod never takes a note from its own replies, web pages, emails or tool results. Text from the web gets in only if you paste it yourself, into a short message or **Settings → Memory**.

- **In the background.** About every 30 minutes, Nod looks through your messages that are at least 10 minutes old for what you said about your life: people, places, plans, things you bought, events with their dates and what you like. It skips messages with attachments, messages over 4,000 characters, answers to approval cards and ideas Nod offered you. A bot's chat feeds that bot's own notes, or the shared notes when the bot uses shared memory.
- **When you write it.** Add a note in **Settings → Memory** or import a list. Nod's chat model can read notes but never saves one, so when you ask it to remember something, it tells you the fact will be picked up from your message, or that you can add it yourself.

Background saves are silent: Nod doesn't post a notice in chat. Each note keeps a reference to its source message.

## Skills Nod learns

After a task that took several steps or a workaround, Nod writes down how it did it: the steps on that site or app, the gotchas and what to check at the end. The next time the same job comes up, it follows its own skill instead of working it out again. When a site changes, Nod fixes the skill. Nod saves skills only while **Save new notes** is on, and not for a task you ask it not to remember.

Before a skill is saved, the memory model replaces names, addresses, contact details, order or account numbers, amounts and message content with placeholders. It's a model, so it can miss something; every skill is under **Settings → Skills** for you to check. Because Nod writes them from what it did and read, a web page can shape a skill. A skill never lets Nod act: sending, paying or deleting still goes through the [trust check](/trust/approvals/). See [Skills](/use/skills/) to write, import or fix them.

## How a memory grows

Something Nod picks up from one message is **Mentioned once**: Nod uses it, but as less certain. It becomes **Learned** when a second message repeats it.

Nod reads your notes in every turn and can look up one note or search the earlier messages of the current chat, with the date you said it. The search matches words, not meaning, and uses no model call.

```mermaid
stateDiagram-v2
  state "Mentioned once" as once
  state "Let go" as gone
  [*] --> once: heard once
  once --> Learned: said again
  once --> Confirmed: you confirm
  Learned --> Confirmed: you confirm or edit
  once --> gone: older guess, 60 days quiet
  Learned --> gone: replaced or expired
  Confirmed --> gone: replaced or expired
  gone --> Confirmed: you bring it back
```

Replaced and expired notes move to **Let go** instead of being deleted. You can also select **Archive note** in a note’s options menu to stop using it while keeping it available to restore. When you change a note’s text, the earlier version moves to **Let go** too, so **Bring back** can undo the edit. A plan or an older guess without fact details also moves there if Nod learned it automatically from only one message and it was not repeated for 60 days. Completed events and other notes with fact details stay until corrected or expired. When memory reaches its size limit, the oldest notes in **Let go** drop off first. To delete a note right away, select **Forget** or ask Nod to clear its memory.

## Sensitive topics

Nod doesn't learn about health, religion, politics, sexuality, gender identity, ethnicity, immigration status or criminal history unless you ask it to. To let Nod learn them, turn on **Include sensitive details** in **Settings → Memory**.

## Your writing style from Gmail

When you connect Gmail, Nod reads your own text from recent sent emails. If you connect email before choosing a model during setup, this waits until you finish setup with a model connected. Turning off memory saving prevents this learning. It removes quoted, forwarded and automated mail first. It saves only how you write, with no facts, names or quotes, as one **Preferences** note labelled **Learned from your sent email**. A newer version replaces the old one.

## Bring memory from another assistant

1. In **Settings → Memory**, select **Import**, then **Copy prompt**.
2. Paste the prompt into ChatGPT, Claude, Gemini or any other assistant, and copy its answer.
3. Paste the answer into Nod. Nod lists the notes it found under **About you**, **Preferences**, **People** and **Routines**.
4. Remove anything you don't want Nod to keep, then select **Import**.

![Import memory with the notes found in a pasted answer, grouped under About you and Preferences, above Back and Import 14 notes.](../../../assets/screens/memory-import.png)

Each note is saved as written and marked **Confirmed**. Nod skips notes you already have and lines that look like a password, code or card number.

Imported notes are like notes you add yourself: they help Nod understand you and never let it act.

## Review and change memory

Open **Settings → Memory**. The saving and sensitive-details switches sit above your notes. Filter by **All**, **Mentioned once**, **Learned**, **Confirmed**, **Let go** or **Skills**, or search.

Open **Details** on a note or skill to see its updated date and source. **View message** opens a note’s source in the current chat. **Back to Memory** restores the selected note, filters, search and open Details. A source from a reset conversation remains an excerpt instead of a link. Missing messages are marked unavailable. A skill that was learned during a task shows that task's title as its original task.

Note and skill edits appear in the Settings save review. Save or discard them before selecting another memory item. Saving preserves any further edits you make while the request finishes.

| To                           | Do this                                               |
| ---------------------------- | ----------------------------------------------------- |
| Fix a note                   | Select **Edit**                                       |
| Tell Nod a guess is right    | Open note options, then **Confirm note**              |
| Keep a note only for a while | Open note options, then **Set end date**              |
| Stop using a note for now    | Open note options, then **Archive note**              |
| Move a bot's note to shared  | Open that bot's note options, then **Move to shared** |
| Remove a note for good       | Open note options, then **Forget note**               |
| Fix or remove a skill        | Open it under **Skills**, then **Edit** or **Forget** |
| Restore an older note        | Open it under **Let go**, then **Bring back**         |
| Add something yourself       | Select **Add note**                                   |
| Bring notes from ChatGPT     | Select **Import**                                     |
| Download everything          | Select **Export** for a Markdown file                 |
| Stop saving new notes        | Turn off **Save new notes**                           |

Changes to notes happen in Settings: Nod can't add, edit or forget a note from chat.

## Check memory from Telegram or WhatsApp

Send `/memory` (or `/context`) for a short summary written by your selected model. That model call counts toward usage. Telegram and the WhatsApp QR connection also receive the full export as a document. With the WhatsApp Cloud API, open Nod to get it.

## Memory is context, not permission

:::caution
A note helps Nod understand you. It never lets Nod act. Sending, paying or deleting still goes through the [trust check](/trust/approvals/), whatever memory says.
:::

While editing a note, press Command/Ctrl+Enter to save. Escape keeps unsaved edits open; use **Cancel** to discard them. A failed save keeps the draft available.

## Related resources

- [Chat with Nod](/use/chat/)
- [Telegram and WhatsApp](/use/channels/)
- [Your data and privacy](/trust/privacy/)
- [How memory works](/how-it-works/memory/)
