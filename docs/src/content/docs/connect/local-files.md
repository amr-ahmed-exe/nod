---
title: Local files
description: Let Nod list, read, copy, move, trash, save, write and edit files on your computer in work you start, with secrets and folders you keep it out of always refused.
sidebar:
  order: 5
---

Local files lets Nod work with files on your computer. For example, ask it to list Downloads, read a CSV and summarize it, pull the action items out of a note, move an old export to the trash, save a report from chat to Documents, or write a short note and change one line in it. It works in the desktop app. A source install or a self-hosted server does not offer it.

## Start with a request

Open chat in the desktop app and tell Nod what to do. Local file access is controlled by **Local file access** in **Settings → Privacy & data**, and it is on by default.

:::caution[This native build]
Nod can reach Desktop, Documents and Downloads in your home folder. It can list a folder, read a UTF-8 text file of up to 256 KB there, copy a document, image, audio, video or text file of up to 16 MB into Nod and attach it to the reply, move a file into another of those folders, put a file in Nod's own trash, save a file from the chat into one of those folders, create one folder, write a short UTF-8 text file, or edit a UTF-8 text file of up to 1 MB. To read or copy a file, your latest message must name it with its extension, as in "read invoice.csv"; otherwise Nod refuses. A save or a new folder runs when your message asks for it and names it. A move runs when your message asks for it and names both the file and the destination folder. Otherwise a card appears. Trashing, writing and editing always ask on a card.

Every write and edit asks on a card that shows the complete text or every change; the card runs once. A replaced version goes to Nod's own trash first. Writing binary files, creating nested folders at once and emptying the whole trash at once are not available yet. A copy, move, trash or save never changes the file's contents, and a move or a save never overwrites another file. Trashing doesn't delete the file: Nod keeps it in its data folder until you restore it or delete it forever in **Settings**, and it isn't your system Recycle Bin. You can add a kept-out folder from chat or in **Settings → Privacy & data**, **Kept out of local files**, and you can remove one there. Nod can't remove one.
:::

- "List the files in my Downloads folder."
- "Read invoice.csv in Downloads and summarize it."
- "Read notes.md on my Desktop and pull out the action items."
- "What columns are in budget.csv in Documents?"
- "Move last month's export to Archive."
- "Trash the old draft, draft-final.txt."
- "Save report.pdf to Downloads."
- "Create a folder Taxes in Documents."
- "Write a short note to notes.txt."
- "Change the meeting time in plan.md to 10:00."

Work Nod starts on its own cannot open local files. A schedule, or a message from one bot to another, is refused.

## Only work you started

Nod lists, reads, copies, moves, trashes, saves, creates folders, writes and edits your files only in work you started: a message you sent it in chat, in the desktop app or from a [paired phone](/connect/phone/#work-from-a-paired-phone). Scheduled runs and bot-to-bot messages can't use local files at all.

Nod also never opens a file just because a page, an email attachment or another tool result mentions it. Your own message must name the file.

## Where Nod can work

Nod can work in three folders under your home folder:

- Desktop
- Documents
- Downloads

It refuses, for every action:

- anything outside those three folders, and Nod's own data;
- a network or device path, such as `\\server\share`, or a path with `..`, which it refuses before touching it;
- hidden files and folders, and any folder whose name starts with a dot, such as `.ssh`, `.config` or `.env`;
- files that usually hold secrets: keys and certificates (`.key`, `.pem`, `.pfx`, `.p12`, `.crt` and similar), password databases (`.kdbx`), `.env` files, `.ovpn` files, `.gpg` and `.asc` files, `wallet.dat`, and names such as `credentials.json`, `secrets.json`, `passwords.txt`, `logins.json` or `cookies.sqlite`;
- a link that resolves outside those folders or into a kept-out one, because Nod checks the real path;
- any folder you keep Nod out of.

On Windows, `desktop.ini`, `Thumbs.db` and the Recycle Bin are not read.

## Keep Nod out of a folder

In **Settings → Privacy & data**, **Kept out of local files**, enter the full path of a folder, such as `C:\Users\you\Documents\Taxes`, and select **Keep out**. Nod adds it to a list of up to 100 folders it always refuses, without any judgment call: it doesn't list, open or change anything there. You can also tell Nod in chat, for example "never touch my Taxes folder". Nod needs your message to name the folder and say to keep it out, and it can't remove one. Only you can take a folder off the list again, in Settings.

## What Nod can do

| Action | What it does                                                                                                                            |
| ------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| List   | Lists a folder, up to 500 entries, folders first and then by name. Hides secret names and links.                                        |
| Read   | Reads a UTF-8 text file of up to 256 KB, up to 60,000 characters in one go, and reports the total line count and whether it clipped.    |
| Copy   | Copies a document, image, audio, video or text file of up to 16 MB into Nod and attaches it to the reply. Three files per turn at most. |
| Move   | Moves one file into an existing folder on the same drive, and never overwrites a file with that name.                                   |
| Trash  | Moves one file into Nod's own trash, on the same drive. You can restore it or delete it forever in Settings.                            |
| Save   | Copies a file already in the chat into an existing folder, up to 16 MB, and never overwrites a file with that name.                     |
| Folder | Creates one folder inside an existing folder, and never replaces an existing name.                                                      |
| Write  | Creates a UTF-8 text file, or replaces one after a card. The previous version goes to Trash first; 4,000 characters at most.            |
| Edit   | Replaces exact pieces of text in a UTF-8 file after a card. The previous version goes to Trash first; up to 1 MB and 4,000 characters.  |

Reading is text only. It refuses images, PDFs, Office files, archives, databases, programs and other binary files, and it refuses a read of a file that is not valid UTF-8.

Copying accepts:

- PDF, Word (`.docx`), Excel (`.xlsx`), PowerPoint (`.pptx`), OpenDocument (`.odt`, `.ods`, `.odp`) and RTF;
- images: PNG, JPEG, GIF, WebP, AVIF, HEIC, BMP and TIFF;
- audio: MP3, WAV, M4A, OGG, FLAC and AAC;
- video: MP4, WebM and MOV;
- text: TXT, Markdown, CSV, TSV, JSON, JSONL, YAML, TOML and LOG.

It never copies HTML, SVG, scripts, installers, archives or databases.

## How a file action is allowed

Nod reads, copies, moves, trashes, saves, writes or edits a file only when your latest message names that file with its extension, as in "read invoice.csv". The name is matched without case, and the characters on either side of it must not be letters or digits. Naming the folder alone isn't enough, and a file named in Nod's own reply, a page, an email or a tool result doesn't count.

For a move, the message must also name the destination folder. For a save, it must name both the destination folder and the file name to write there. For a write or an edit, it must name the destination file.

A write or an edit always shows a card, even when the message asks for it directly. The card holds the complete new text or every exact replacement, and you can deny it. The server does not write text the card did not show.

Listing a folder needs no file name; Nod lists only the names it may show and never returns file text.

Copying makes a new private copy for the chat and attaches it to the reply. It never moves, changes, renames or deletes the original.

### Move a file

Ask "move invoice.csv to Taxes", where Taxes is an existing folder in Desktop, Documents or Downloads. If your message names the file with its extension, names the destination folder, and says to move or put it, Nod moves it. Otherwise it doesn't run: Nod asks first with a card under the conversation, and offers **Deny** or **Allow once**. Approving moves that exact file once.

A move never overwrites: if the destination already has a file with that name, Nod stops before changing anything. It moves regular files only, not folders, and both folders must be on the same drive. It doesn't create a missing folder. Nod rechecks the allowed folders, keep-out list, secret names and links when you approve, so a change there can still refuse the move. The file keeps its contents and dates; its old path stops working.

### Trash a file

Ask "trash invoice.csv", or "delete old.log", naming a file with its extension. If your message also says trash, delete or remove, Nod moves that file into its own trash. Otherwise it doesn't run: Nod asks first with a card under the conversation, and offers **Deny** or **Allow once**. Approving moves that exact file once.

The trash is Nod's own folder inside its data folder, not your system Recycle Bin. A file there is out of your folders and out of Nod's reach until you act. In **Settings → Privacy & data**, under **Trash**, select **Restore** to put it back in the folder it came from, or **Delete forever** to remove it for good. Nod doesn't empty the trash on its own.

Nod trashes regular files only, not folders, and keeps the file on the same drive. The trash holds at most 200 files; when it is full, delete one forever first. It doesn't create a missing folder on restore. Nod rechecks the allowed folders, keep-out list, secret names and links when you approve, and again when you restore, so a change there can still refuse the action.

### Save a file from chat

Ask "save report.pdf to Downloads", naming a file that is already attached or was made in this chat. The destination is an existing folder, or an existing folder plus a new file name, as in "save report.pdf to Documents/Archive as final.pdf". If your message names the source and the destination and says save, export, download or copy, Nod writes it. Otherwise it doesn't run: Nod asks first with a card under the conversation, and offers **Deny** or **Allow once**.

A save never overwrites: if the destination already has a file with that name, Nod stops before changing anything. It writes a new file and leaves the source in the chat. The destination folder must exist; Nod doesn't create one. Hidden, secret and executable names are refused.

Nod rechecks the allowed folders, keep-out list, secret names and links when you approve, and hashes the source again. A change there, a changed source or a file that appears at the destination can still refuse the save. The card runs once.

### Create a folder

Ask "create a folder Taxes in Documents". The parent must already be in Desktop, Documents or Downloads, and the name must not exist. If your message names the folder and says create, make or add, Nod makes it directly. Otherwise it asks first with a card under the conversation, and offers **Deny** or **Allow once**.

Nod creates one folder at a time. It doesn't create missing parents, nested folders or a folder with a hidden, secret or executable name. The card runs once.

### Write a file

Ask "write a note to notes.txt", or give the text you want. The path must be in Desktop, Documents or Downloads, and the folder must already exist. Nod shows the complete text on a card. **Allow once** creates the file; if a file with that name is already there, the card says **Replace** and the old file goes to Nod's trash first.

A write holds at most 4,000 characters. It writes UTF-8 text, not binary bytes, and it never creates a folder. Hidden, secret and executable names are refused. If the file changes after the card was made, the write stops rather than overwriting it.

### Edit a file

Ask "change the meeting time in plan.md to 10:00", naming the file and the exact words to replace. The file must be UTF-8 text of up to 1 MB. Each old text must appear exactly once. Nod shows every removal and addition on a card; **Allow once** applies them and puts the previous file in Nod's trash first.

An edit changes at most 4,000 characters in total and at most 20 pieces. If any old text is missing or appears more than once, Nod stops before writing. Spaces, line endings and punctuation must match exactly. If the file changes after the card was made, the edit stops rather than overwriting it.

There is no approval card for a read, a copy, or a move or a save your message already covers. Naming the file and, for a move or a save, the destination is the check, together with the folder limit, hidden and secret names, keep-out, Nod's own data, links and size. A move or a save your message doesn't cover asks with a card instead, and a trash always asks with a card, even when your message names the file. If you want a stronger check, turn **Local file access** off; Nod says so and stops. You can still restore or delete a file in the trash while it is off.

## Limits

- The three folders are fixed. External drives, other home folders and other drives aren't available.
- The secret check is by name, not content. A password in an ordinary file, such as `notes.txt`, isn't recognized; keep such folders out of Nod.
- A link is resolved to its real path before Nod opens the file. A link inside the folders opens its target, and a link to a refused folder, a kept-out folder, Nod's data or outside the three folders is refused. Nod never creates a link. A link you name as the source of a move or a trash is refused; name the real file. A save resolves a destination folder link to its real folder, refuses one outside the three folders, and won't overwrite a file link. A write or edit refuses a file link, including a dangling one.
- A long file is clipped at 60,000 characters when read. `truncated` and the line counts say so; there is no way to ask for the next page other than reading the file again.
- A copy holds the whole file up to 16 MB. Nod refuses a larger file instead of clipping it, and at most three copies are made in one turn. Copying a PDF doesn't give the model its pages, only the file you can open. An image copy is shown to the model when it reads it with `workspace_read` and the model can see pictures.
- A move stays on one drive and moves regular files only. Nod doesn't create the destination folder or move a folder, and it stops if the destination already has that name. Destinations and sources outside Desktop, Documents and Downloads aren't available. Name the real file, not a link to it.
- A save copies the whole file up to 16 MB, and at most three saves are made in one turn. The source must be attached to the chat, the destination folder must exist, and Nod doesn't overwrite a file or create a folder. Hidden, secret, executable and script names are refused, on the source and the destination. Nod hashes the source and checks the destination again when you approve, so a change there can still refuse the save.
- A saved file is an ordinary file on your computer. If it is HTML, SVG or a document that runs scripts, opening it in a browser runs them outside Nod's preview sandbox and can reach the network. Nod checks names, not what the bytes do.
- A folder create makes one folder inside an existing folder under Desktop, Documents or Downloads. It doesn't make missing parents, nested folders or replace an existing name. Hidden, secret and executable folder names are refused.
- A write checks the name, not the bytes. A file named `notes.txt` can still hold a script; Nod writes it as plain text and doesn't make it executable, but another app can.
- A write creates or replaces one UTF-8 text file of at most 4,000 characters, in an existing folder. An existing file it replaces must be 1 MB or smaller. The folder must be under Desktop, Documents or Downloads, and a file link, hidden name, secret name, executable name or folder is refused. A replaced file goes to Trash first, and if the file changes after the card appears, Nod stops.
- An edit changes one UTF-8 text file of up to 1 MB. Each old text must appear exactly once, spaces and line endings must match, and 1 to 20 changes are allowed in total, at most 4,000 characters. The previous file goes to Trash first, and if it changes after the card appears, Nod stops.
- A trashed file stays in Nod's data folder, in Nod's own trash rather than the system Recycle Bin, so a Recycle Bin **Put Back** doesn't apply. Restoring needs its original folder, and refuses if a file with that name is there or the folder is kept out. **Delete forever** can't be undone. The trash holds at most 200 files, and Nod doesn't empty it automatically.
- A hidden folder is blocked by name. On Windows, a folder marked hidden but with an ordinary name is not recognized; Nod doesn't read the hidden attribute.
- When you [share conversation traces](/trust/conversation-traces/), the text of a file Nod reads is part of the local trace, like any other tool result. A copied, moved, trashed or saved file is not read into the trace; only its name and folder names remain on the reply.
- A write's text and an edit's old and new text are part of the local tool call and its approval card. The trace does not read the finished file back from disk.

## Related resources

- [Connect apps](/connect/apps/)
- [Approvals and the trust check](/trust/approvals/)
- [Your data and privacy](/trust/privacy/)
