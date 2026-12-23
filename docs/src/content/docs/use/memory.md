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

After a task that took several steps or a workaround, Nod writes down how it did it: the steps on that site or app, the gotchas and what to check at the end. The next time the same job comes up, it follows its own skill instead of working it out again. When a site changes, Nod fixes the skill. Nod saves skills only while **Save memories from chats** is on, and not for a task you ask it not to remember.

Before a skill is saved, the memory model replaces names, addresses, contact details, order or account numbers, amounts and message content with placeholders. It's a model, so it can miss something; every skill is under **Settings → Skills** for you to check. Because Nod writes them from what it did and read, a web page can shape a skill. A skill never lets Nod act: sending, paying or deleting still goes through the [trust check](/trust/approvals/). See [Skills](/use/skills/) to write, import or fix them.

## How a memory grows

Something Nod picks up from one message is marked **Not sure**: Nod uses it, but as less certain. It becomes **Learned** when a second message repeats it.

Nod reads your notes in every turn and can look up one note or search the earlier messages of the current chat, with the date you said it. The search matches words, not meaning, and uses no model call. Before a chat turn you start, Nod can also pick the notes and earlier messages that matter for your message and attach them as a short brief; see [How memory works](/how-it-works/memory/#what-the-model-sees).

```mermaid
stateDiagram-v2
  state "Not sure" as once
  state "Archived" as gone
  [*] --> once: heard once
  once --> Learned: said again
  once --> Confirmed: you confirm
  Learned --> Confirmed: you confirm or edit
  once --> gone: older guess, 60 days quiet
  Learned --> gone: replaced or expired
  Confirmed --> gone: replaced or expired
  gone --> Confirmed: you bring it back
```

Replaced and expired notes move to **Archived** instead of being deleted. You can also open a note and select **Archive** to stop using it while keeping it available to restore. When you change a note’s text, the earlier version moves to **Archived** too, so **Bring back** can undo the edit. A plan or an older guess without fact details also moves there if Nod learned it automatically from only one message and it was not repeated for 60 days. Completed events and other notes with fact details stay until corrected or expired. When memory reaches its size limit, the oldest archived notes drop off first. To delete a note right away, select **Forget** or ask Nod to clear its memory.

## Sensitive topics

Nod doesn't learn about health, religion, politics, sexuality, gender identity, ethnicity, immigration status or criminal history unless you ask it to. To let Nod learn them, turn on **Include sensitive topics** in **Settings → Memory**.

## Bring memory from another assistant

1. In **Settings → Memory**, select **Import**, then **Copy prompt**.
2. Paste the prompt into ChatGPT, Claude, Gemini or any other assistant, and copy its answer.
3. Paste the answer into Nod. Nod lists the notes it found under **About you**, **Preferences**, **People** and **Routines**.
4. Remove anything you don't want Nod to keep, then select **Import**.

![Import memory with the notes found in a pasted answer, grouped under About you and Preferences, above Back and Import 14 notes.](../../../assets/screens/memory-import.png)

Each note is saved as written and marked **Confirmed**. Nod skips notes you already have and lines that look like a password, code or card number.

Imported notes are like notes you add yourself: they help Nod understand you and never let it act.

## Review and change memory

Open **Settings → Memory**. The **Save memories from chats** and **Include sensitive topics** switches are at the top. Select **Open** next to **Nod’s memory** to see your notes, grouped by kind, and search them. When a bot keeps its own memory, **Memory of** switches between the shared memory and that bot's.

Notes Nod isn't sure about are marked **Not sure**. Nod asks about them one at a time above the list: select **Yes, keep it**, **Edit**, **Forget** or **Later**. **Later** skips a note until you open Memory again. When Nod has archived notes, the **Archived** row at the bottom lists them. Skills are under **Settings → Skills**.

Open a note to see its status, when it was last updated and its source. Going back, on the page or in your browser, returns you to the same place in the list. **View message** opens a note’s source in the current chat. A source from a reset conversation remains an excerpt instead of a link. Missing messages are marked unavailable. A skill that was learned during a task shows that task's title as its original task.

Note and skill edits appear in the Settings save review. Save or discard them before selecting another memory item. Saving preserves any further edits you make while the request finishes.

| To                           | Do this                                                           |
| ---------------------------- | ----------------------------------------------------------------- |
| Fix a note                   | Open the note, then **Edit**                                      |
| Tell Nod a guess is right    | Select **Yes, keep it**, or open the note, then **Confirm**       |
| Keep a note only for a while | Open the note, select **Edit**, then set **Keep until**           |
| Stop using a note for now    | Open the note, then **Archive**                                   |
| Move a bot's note to shared  | Open that bot's note, then **Move to shared**                     |
| Remove a note for good       | Open the note, then **Forget**                                    |
| Fix or remove a skill        | Open it in **Settings → Skills**, then **Edit** or **Forget**     |
| Restore an older note        | Open it under **Archived**, then **Bring back**                   |
| Add something yourself       | Select **Add**                                                    |
| Bring notes from ChatGPT     | Select **Import**                                                 |
| Download everything          | Select **Download** next to **Export memory** for a Markdown file |
| Stop saving new notes        | Turn off **Save memories from chats**                             |

Changes to notes happen in Settings: Nod can't add, edit or forget a note from chat.

## Memory in Telegram and WhatsApp

Nod uses your saved notes when it answers in [Telegram or WhatsApp](/use/channels/). It doesn't learn new notes from plain messages you send there, and those apps have no memory commands. To read or export your notes, open **Settings → Memory** in Nod.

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
