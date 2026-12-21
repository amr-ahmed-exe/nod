---
title: Workspace and files
description: What Nod's own Linux computer can do, what it can't reach, and how files move between you and Nod.
sidebar:
  order: 4
---

Nod has its own Linux computer, called the workspace, where it runs commands and keeps files for your conversation.

Nod reads, writes, finds and searches files in the workspace with its file tools, and it can run shell commands there. A command runs at once only when your latest message gives that exact command, such as **run `ls -la`** or a fenced code block. Any other command waits on a card for you to allow, unless you turned on **Run commands without asking** in the desktop app. A scheduled run cannot use the shell. Commands run as the unprivileged `node` user and stop after 55 seconds. In the desktop app, a build, a test run or an install that takes longer can run in the background for up to 15 minutes, and Nod adds a note to the chat when it ends. The self-hosted server has no background commands. A **Stop** ends a background command.

The workspace is separate from your computer. Nod can write documents, convert files, run code and keep notes there without touching your own files.

When Nod finishes a file you should keep, it publishes it with **share_file**. The file appears in the chat and in **Artifacts**, grouped by artifact: publishing the same workspace path again adds a new version instead of a second entry, and publishing identical content again changes nothing. Nod can also add a version to an existing artifact, but only one of the same kind: a spreadsheet can't replace a document. Only files inside this chat's workspace can be published, up to 6 MB each and 10 per turn, and a Stop refuses a publication that has not been saved yet. Deleting an artifact removes all its versions, their attachments in the chat and the links to them; a message left empty is hidden. A file named `.pdf`, `.docx`, `.xlsx` or `.pptx` whose content does not match that format cannot be shared. A PDF has `%PDF-` within its first 1,024 bytes. An Office file starts as a zip archive, or with the older Office container that password-protected files use. A file that does not match is refused when Nod publishes it, attaches it to an app or uploads it to a web page, with a message that tells Nod to write it with `workspace_write` or offer a Word file. Contact cards and location files are not artifacts. Downloads always arrive as attachments that the browser does not run.

## What Nod can use

| For                     | The workspace has                                                                                     |
| ----------------------- | ----------------------------------------------------------------------------------------------------- |
| Office files            | LibreOffice, to convert, render and recalculate documents and sheets                                  |
| PDFs                    | qpdf, Ghostscript and pypdf, to fill forms and repair files                                           |
| Text in any language    | Noto fonts for other scripts and emoji                                                                |
| Scanned text            | Tesseract, with Arabic and English, to read the text in a scanned page or a picture                   |
| Video from a link       | `save-video`, which saves a video as an MP4 of 50 MB or less to send, or the full video with `--full` |
| Anything else in Python | A virtual environment (`python3 -m venv .venv`), because the system Python refuses `pip install`      |

`save-video` refuses live streams and videos too long to fit at a watchable quality. `save-video --full` keeps the whole video at full quality in the workspace instead, for example to transcribe or cut it.

## What the workspace can't reach

```mermaid
flowchart LR
  you([You]):::accent
  home[(Your home folder)]:::muted
  server[Nod server<br/>keys stay here]
  subgraph Nod ["Nod's computer"]
    ws[Workspace]
    br[Browser]
  end
  you -- attach files --> server
  server -- copies files in --> ws
  ws -- shared files --> server
  server -- attachments in chat --> you
  server -- drives --> br
```

- **Your files.** The workspace doesn't see your home folder. It only gets the files you attach or that Nod fetches.
- **Keys.** Model provider keys and Nod's access key never enter the workspace.
- **The browser.** Nod's browser runs in its own container. The workspace can't read its saved sign-ins.

Every command has one of three internet settings, and its card says which. **No internet** is the default. **Package registries only** lets a command install packages from the official registries for npm, PyPI, crates.io, RubyGems, Maven Central, NuGet, Packagist, Hex and pub.dev over HTTPS, with install scripts turned off, and reaches nothing else; Go modules need **the internet**, because their proxy fetches from any host. **The internet** reaches any public address and always waits on a card. Nod asks to install a compiler or another toolchain when a project needs one; the workspace doesn't carry them.

When a job takes several steps, Nod can show up to 8 commands on one card. You allow the plan once. It runs the commands in order and stops at the first failure.

:::caution
A command set to **the internet** can reach any public address. Code that Nod runs there can download files and call websites, and a command can send files that are in the workspace to an outside site. That is why it waits on a card. Commands run without a [trust check](/trust/approvals/) of their own, because the workspace holds no keys or sign-ins.
:::

## Watch Nod's commands

You can watch the commands a task runs in the workspace. On **Scheduled**, open the task's preview and select **Show commands**.

Each row shows the command and its status. Select a row to open the command and its saved output.

| Status                | What it means                                                               |
| --------------------- | --------------------------------------------------------------------------- |
| **Exit 0**            | The command finished without an error                                       |
| **Exit** and a number | The command finished with that exit code. A nonzero code indicates an error |
| **Finished**          | The command finished, but Nod did not record an exit code                   |
| **Running**           | The command has not reported back, and its turn is still running            |
| **Failed**            | The command failed before Nod could record an exit code                     |
| **Interrupted**       | The turn ended before Nod could record the command's result                 |

Commands from a task's helpers have a **Helper** label. The task shows the latest 200 commands. Each output keeps at most the last 16,000 characters of the redacted command output. The exit code is saved when available. Output is saved when a command ends or fails. It does not stream while the command runs.

The view is read-only. Commands run in Nod's isolated workspace. To stop a running command, stop the task.

You can also open **Settings > Usage** and select a request to see its commands in the [step log](/use/spending/#see-your-spending). Select a command to open the same detail view. **Export** includes the recorded command, exit code, status and saved output in the CSV file. Older commands without a saved command record still appear as a Bash step.

Before Nod saves an entry, it removes known secrets from the command and output. This includes provider keys, tokens and values assigned to names such as `password`. Nod cannot identify every secret. Private file content can remain in the saved output and the CSV export.

The display limits do not delete older records. The command records remain in your local or self-hosted database until you [remove all data](/trust/privacy/#delete-your-data).

## Give Nod files

- **Attach them in chat.** Each file can be 16 MB or smaller. Nod stores a copy under `/workspace/<thread>/attachments/` and adds the file name and workspace path to the message. An attached image also goes to the model as a picture when the model can see pictures, and `workspace_read` on an image file in the workspace shows it the same way. See [Images](/connect/models/#images).
- **Download from a page.** Nod's browser can save a file it downloads (up to 32 MiB) under the same `attachments/` folder. It counts as outside content and private data, and a download never gets execute permission. The model can put one workspace file (up to 32 MiB) into a page's file field after a card names it. See [Nod's browser](/use/browser/#download-and-upload-files).
- **From your apps or the web.** These are not copied into the Rust build's workspace yet.

## Get files from Nod

When Nod shares a file, it appears as an attachment in the Nod app, up to 90 MB. Select it to open a panel next to the chat. Press Left or Right to move through the conversation's files and visuals. Drag the panel's edge to resize it, and press **Escape** to close it. Arrow keys keep their usual behavior in inputs, media controls, selected text, or a zoomed preview. Select **Download** to save a file.

File actions appear over previews in chat and in the panel's toolbar. Videos play directly in chat when your browser supports the format, with a preview frame when available. Playback starts when you select Play and pauses when the video leaves view. Use the expand control to open the larger player.

The panel remembers reading state for up to eight recently viewed files, with a total retention limit of 90 MB. Use the filename selector to jump between files during this conversation visit.

- **Use in message** adds an existing file to your draft.
- **Copy image** copies raster image data where the clipboard supports it. **Download** keeps the original file format.
- In the desktop app, drag a file card, image, or preview file icon to a folder to copy the file. **Save to Downloads** shows **Open** and **Show in folder** after the save completes. The file menu uses the system menu. Right-click a file card, a preview in chat, or an image, video or PDF in the panel to show the file menu. Links, fields and selected text keep their own menu.

Desktop file actions prepare private copies in the system temporary folder, up to eight files. They're removed when the cache needs room or the app quits. A forced stop can leave one behind. Saving creates a separate file in Downloads.

Native opening is limited to supported document and raster image types. Save other formats and open them from your file manager.

| File                                    | How it opens                                                                                                                               |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| Images, video and audio                 | At full size. Select an image to zoom; audio shows its waveform                                                                            |
| PDF                                     | Every page, with zoom                                                                                                                      |
| Word (`.docx`) and PowerPoint (`.pptx`) | As a page or slides. The layout is close to, not exactly, Office's                                                                         |
| Excel, CSV and TSV                      | As a table with its sheets, up to the first 200 rows. CSV, TSV and `.xlsx` artifacts can be edited in the panel and saved as a new version |
| Markdown, HTML and SVG                  | Rendered, with a **Code** view                                                                                                             |
| n8n workflows (`.n8n.json`)             | As a canvas of nodes and connections, with a **Code** view                                                                                 |
| Code, JSON and text                     | With syntax highlighting                                                                                                                   |
| ZIP                                     | The list of files inside                                                                                                                   |

HTML files run in a sandbox, apart from Nod. Their scripts work, but they can't reach Nod or your accounts, load anything from the internet, send forms or open windows. If a page navigates to a website, its preview closes. Other files open without running any code.

Previews have size limits: 4 MB for text, Markdown, HTML and spreadsheets, 25 MB for Word documents and 60 MB for presentations. Download larger files to open them.

When Nod puts a full workspace file path in a link or inline code in a reply, the server checks the file and attaches it. The link opens the attachment. A path the server can't attach, such as a folder, a missing file or a location outside this conversation's workspace, stays as plain text and the rest of the reply still arrives. File paths in code blocks remain examples.

Files Nod saves along the way stay private in the workspace until it shares them. Ask for one by name if you want it. Telegram and WhatsApp receive text only, so open Nod to get files. See [Telegram and WhatsApp](/use/channels/).

## Edit a spreadsheet

Open a CSV, TSV or `.xlsx` file from **Artifacts** or a chat and select a cell to change it. **Enter** moves down, **Tab** moves across and **Escape** cancels the cell. **Row** and **Column** add to the end. **Save version** writes the changes as a new version of the same artifact and keeps the older ones, which open read-only. Saving a file that did not change adds nothing.

Only you can edit a file, and only in the panel: the model has no way to save a version this way. A version saves only from the newest one. If a newer version exists, for example because Nod published one while the panel was open, saving fails with "A newer version of this file exists. Open the latest version before saving." Your changes stay on screen, marked as not saved, until you select **Open latest version** or **Discard**. A sheet that is mostly right-to-left text, such as Arabic or Hebrew, opens right to left, with the first column on the right.

An `.xlsx` file opens read-only when it has charts, images, drawings, pivot tables, comments, macros, conditional formatting, data validation or links to other workbooks, because saving would lose or change them. An `.xlsx` file with colors, borders or other formatting still opens for editing, but a note beside the change count warns that the formatting may be lost when you save. A cell you type that starts with `=` and a formula character, such as `=A1+A2`, is saved as a formula. A CSV that isn't UTF-8 text opens read-only. A file over 6 MB, with more than 100,000 rows, or with a data connection, query table, pivot cache or web add-in, or with a formula (or a CSV cell starting with `=`, `+`, `-` or `@`) that calls a web address, another workbook or a program is refused with the reason. The new version is added to Artifacts, and Nod also writes the saved file back to the workspace file it came from, so Nod reads your edit there. When there is no workspace file to write to, Nod is told on its next turn that the newest version is your edit and that its own copy is out of date.

## One workspace for all tasks

The main chat and all saved tasks use the same conversation workspace. Each task has a folder under `tasks/`, with `drafts/` for working files and `outputs/` for results. `shared/` holds common files.

A task can read files from another task's output folder. These folders organize work; they do not create separate computers or file access boundaries. Each task keeps its own saved conversation history. Sharing a file does not automatically add its content to every active task's context.

See [Task sessions](/how-it-works/task-sessions/) for how files, memory and owner updates keep the work connected.

## How long files stay

Files stay in the workspace for the whole conversation. Nod can come back to them days later.

## Related resources

- [Chat with Nod](/use/chat/)
- [Nod's browser](/use/browser/)
- [Your data and privacy](/trust/privacy/)
- [Sandbox and browser](/how-it-works/sandbox-and-browser/)
