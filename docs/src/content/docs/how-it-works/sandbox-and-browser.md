---
title: Sandbox and browser isolation
description: How Nod's workspace and browser containers are locked down, what each part can reach, and where the limits are.
sidebar:
  order: 4
---

This page explains how Nod isolates the commands it runs and the websites it visits, and what each part of the system can and can't reach.

The short version: commands run as an unprivileged user in a workspace container. The browser runs in a separate container. Provider keys and the owner access key stay in the server process.

## Trust boundaries

```mermaid
flowchart LR
  server[Nod server<br/>provider keys and Vault]:::accent
  subgraph workspace[Workspace container]
    sandbox[Unprivileged user<br/>runs model commands]
  end
  browser[Browser container<br/>Chromium and profiles]:::muted
  net([Public internet])
  server -- restricted Docker proxy --> workspace
  server -- framed stdin bridge --> browser
  server -- restricted Docker proxy --> browser
  workspace --> net
  browser --> net
```

## What each part can and can't reach

|                  | Server                           | Workspace user          | Browser container     |
| ---------------- | -------------------------------- | ----------------------- | --------------------- |
| Provider keys    | Yes                              | No                      | No                    |
| Owner access key | Yes                              | No                      | No                    |
| Vault values     | Yes                              | No                      | No                    |
| Docker control   | Local socket or restricted proxy | No                      | No                    |
| Workspace files  | Through a guarded reader         | Yes, for its own thread | No shared mounts      |
| Browser profiles | Through the bridge               | No                      | Yes                   |
| Internet         | Yes                              | Public addresses only   | Public addresses only |

The workspace and browser cannot reach the host, the local network, another container, a private address, a link-local address or a cloud metadata service.

## The workspace container

The workspace tools (`workspace_ls`, `workspace_read`, `workspace_find`, `workspace_grep`, `workspace_write`, `workspace_edit` and `workspace_bash`) run inside the workspace through the restricted Docker proxy. Each thread works in `/workspace/<thread ID>`. The self-hosted server mounts the `workspace-data` volume there and keeps installed tools in `workspace-tools` at `/home/node`; the Windows runtime does the same in its private computer. The workspace image has Tesseract with Arabic and English data, so Nod can read scanned Arabic and English text with `pdftoppm` and `tesseract -l ara+eng`. It also holds the [job scanners](/use/job-search/#job-scanners) of career-ops at `/opt/career-ops`, pinned by commit, hash and npm lock, owned by root and read-only for the workspace user, without a browser. The `career-ops` command runs only its two scans.

When a step in the private computer fails, the error keeps the step's own output and drops the container engine's warning lines, such as the swap-limit notice, so a warning never stands in for the cause. A long error is cut at a word.

- Commands run as the unprivileged `node` user, without sudo.
- Bash gets no host environment.
- No workspace file is loaded as instructions.
- A connected app gets a workspace file only when the owner approves that exact file by size and hash, and a file an app returns is saved only in the thread's workspace, under `attachments/`. Neither path uses a link the model can see.
- `workspace_bash` runs a command the owner's latest message gives exactly, or one the owner allows on a card, and never in a scheduled run. The model sets `internet` to `none` (the default), `registries` or `full`, and the card says which and whether the command may remove files. A command with `none` or `registries` runs in a separate container that mounts only this chat's folder (when the engine supports volume subpaths, otherwise the whole workspace), has a writable temporary home so LibreOffice works, and keeps a separate protective copy of that folder per run. A file the command removes is put back; a file changed in place is not, because that cannot be told apart from the command's own work. The self-hosted server cannot start that container, so there every command needs a card, can use the internet, and says so on the card. A foreground command stops after 55 seconds. A failed command returns its exit code and output. With [**Run commands without asking**](/trust/approvals/#what-needs-your-words-first) on, a command with `none` or `registries` also runs alone in work you start, until the request reads outside content.
- `commands` takes a plan of up to 8 commands, 8,000 bytes in all, on one card. The server runs them one after the other, each exactly as shown and each through the same checks as a single command, stops at the first failure or unknown outcome, and gives every command in the plan the one internet setting on the card. A plan always waits on its card. Allowing the card returns at once: the server runs the plan in the background, records each step's state and output on the approval as it goes, and continues the chat when the plan ends. It gives up on the remaining commands after 5 minutes, and **Stop**, **Clear** or a reset ends it: the running step is killed when it runs in a separate container, and the steps after it do not start.
- `background: true` starts one command that keeps running after the call returns. See [Background commands](#background-commands).
- `workspace_write` also makes Word, PDF and Excel files. A path ending `.docx` or `.pdf` takes Markdown (headings, paragraphs, lists, bold, links and tables) and a path ending `.xlsx` takes CSV or several named sheets, and a cell that starts with `=` is a formula. A fixed converter the server writes, never a command from the model, builds the file: in the desktop app it runs in a throwaway container with no internet and a time limit of 95 seconds, with an input limit of 200,000 bytes, 20,000 rows and 20 sheets. A PDF is made through LibreOffice from the Word file. Text written right to left is set right to left. When the private computer has no Arabic or Hebrew font, a PDF of that text is refused, the refusal tells Nod to make the Word file and not to try other ways, and the owner is offered the Word file. The result names the pages or rows and the size. A `.csv` that holds non-ASCII text is saved with a UTF-8 byte order mark, once, so Excel shows it correctly; Nod's own readers ignore the mark. An existing `.xlsx` is replaced only when Nod made it and nothing has been added to it: Nod reads it with `workspace_read`, which shows formulas as `=...`, and writes every sheet again with the change. Any other workbook, or one that holds charts, images, macros or other formatting, or a line break or tab in a cell, is refused with that reason so nothing in it is lost, and the new workbook goes under another name. A numeric-looking cell with a leading zero or more than 15 digits is written as text.
- `workspace_read` numbers the lines and says when a file goes on. It also reads a PDF, Word (`.docx`), Excel (`.xlsx`) or PowerPoint (`.pptx`) file as text through a fixed extraction the server writes, never a command from the model: in the desktop app it runs in a throwaway container with no internet and a read-only view of the chat's folder, with a time limit, an output limit of about 3 million characters and limits on unpacked size, parts and XML declarations. A PDF with no text layer, a damaged or password-protected file is reported as such. `workspace_find` and `workspace_grep` say how many results they left out.
- File and folder names can use any letters and symbols except a slash, a backslash and control characters. A name can't start with a dash, and `..` is refused.

Both containers drop all capabilities, set `no-new-privileges` and have a process limit. These are the defaults:

| Container | Windows private computer                           | Self-hosted server                           |
| --------- | -------------------------------------------------- | -------------------------------------------- |
| Workspace | 1 GB memory, 2 CPUs, 512 processes                 | 1 GB memory, 512 processes, no CPU cap       |
| Browser   | 1 GB memory, 2 CPUs, 512 processes, read-only root | 1 GB memory, 1,024 processes, read-only root |

The self-hosted stack sets memory in `compose.yaml` through `NOD_SERVER_MEMORY` (256 MB), `NOD_WORKSPACE_MEMORY` (1 GB) and `NOD_BROWSER_MEMORY` (1 GB). It does not set a CPU limit. Lower a memory limit in `.env` when the Docker VM is small. The Windows runtime reads `NOD_WORKSPACE_MEMORY` and `NOD_BROWSER_MEMORY`; the CPU values are fixed.

A container's memory limit counts memory and swap together only when the engine can limit swap. The private computer's engine cannot detect that in its own setup, so a container could exceed its limit by swapping. At every start, Nod writes `0` to the swap limit of its own `docker` control group inside the private computer, which stops every container there from using swap. It changes nothing else: no Windows or WSL setting, no `.wslconfig`. The runtime health reports `memoryLimit` with `enforced` and, when false, the reason: no memory controller in the kernel, or the swap limit could not be written. On the self-hosted server, health reports only whether the workspace container has a memory limit set, because the server's Docker access cannot ask the host more than that.

On a Windows host with 8 GB of memory or less, the workspace gets 512 MB and the browser 768 MB. A browser container under 2 GB keeps at most two live browser sessions, closes a session's browser after 15 idle seconds, and gives the browser a 256 MB scratch disk instead of 512 MB. A closed session reopens its last page on its next step. When every live session is in use, a new page does not open and the error says the browser sessions are busy.

When the Docker daemon briefly stops answering during shutdown, Nod retries stopping the containers for up to 15 seconds instead of leaving them running. Workspace file tools refuse a Windows path such as `C:\Users\...` and say to use the files tool, and a failed file write names its reason, such as `no_space` or `read_only`. Public hosts resolve to an IPv4 address first when both families answer, and every answer must still be public.

## Package registries only

A command with `internet: registries` can install packages without opening the whole internet. The server starts it in a container on a private Docker network that has no route out. Beside it runs one small proxy container, named `nod-registry-proxy-<identity>`, which joins that network and the workspace network. The command gets `HTTPS_PROXY` and the proxy's name, and nothing else.

The proxy accepts only `CONNECT <name>:443` for a fixed list of registry names. It resolves the name itself, refuses an answer that is not a public address, connects to it and passes the bytes through, so TLS stays between the command and the registry. It refuses every other name, every other port, plain HTTP and a name that merely contains a listed one. A redirect to another host is a new request and is refused the same way. A command that ignores the proxy settings finds no route and no DNS, because the network is internal.

| Registry         | Names                                              |
| ---------------- | -------------------------------------------------- |
| npm and Yarn     | `registry.npmjs.org`, `registry.yarnpkg.com`       |
| PyPI             | `pypi.org`, `files.pythonhosted.org`               |
| Rust             | `crates.io`, `index.crates.io`, `static.crates.io` |
| Ruby             | `rubygems.org`, `index.rubygems.org`               |
| Java             | `repo.maven.apache.org`, `repo1.maven.org`         |
| .NET             | `api.nuget.org`                                    |
| PHP              | `repo.packagist.org`                               |
| Elixir           | `repo.hex.pm`, `hex.pm`                            |
| Dart and Flutter | `pub.dev`                                          |

The list is in `nod-rs/src/runtime/registries.rs`. It holds no host that serves arbitrary user content or fetches a path from any host the caller names, so Go modules (their proxy fetches from any host), a package that Composer or Cargo fetches from GitHub, or a toolchain download needs a command with `internet: full` and a card. The proxy also caps open connections at 12 per command and 64 in all, so one command cannot hold the proxy against another chat.

Install scripts are turned off with `NPM_CONFIG_IGNORE_SCRIPTS`, `YARN_ENABLE_SCRIPTS`, `PIP_ONLY_BINARY` and `UV_NO_BUILD`, so npm runs no `postinstall`, and pip installs wheels only. A command can still pass its own flag to turn this back on; the network limit is what holds then. Other tools run their own build steps, such as a Rust `build.rs`, only when a later command asks them to.

The workspace image carries no compiler or toolchain. When a project needs one, Nod asks for a command with `internet: full` to install it, on a card.

## Background commands

`workspace_bash` with `background: true` returns at once with an id. The command runs in its own container, with the same network setting, the same chat folder, the same protective copy and the same memory and process limits as a foreground command. A fixed supervisor, written by the server, runs it for at most 15 minutes, keeps at most 4 MiB of output, and puts back files the command removed when it ends or is stopped. A chat can have two running at once. They need the desktop app's private computer: the self-hosted server refuses them.

`workspace_job` is read-only. With an id it returns whether the command is running or finished, its exit code, how long it ran and the last 8,000 characters of output. With an id and `wait`, it holds the call for up to 30 seconds until the command ends, so one call replaces a polling loop. The start result tells the model to stop polling and answer; when the command ends after the turn, Nod adds a short note to the chat. Without an id it lists the chat's commands. A chat can read only its own. The container is labelled with its chat, and a status call for another chat's id fails. A **Stop** of the chat, a reset or **Clear** stops the chat's running commands, and a finished one is removed an hour later, when the next background command starts.

## Command permission

Every model-issued workspace command passes the same turn checks as the other tools. The runtime supplies the exact command, its folder and its time limit. It waits behind an earlier approval and checks Stop and application shutdown again before dispatch. A command that the owner's latest message does not give exactly becomes a card in work the owner started: it shows the whole command, runs once when the owner allows it, and expires after 10 minutes. A command with hidden characters is refused, so the card can't show something else. A task or a scheduled run cannot start or ask for one.

The check cannot read a script from its filename. A refusal names that reason rather than retrying a variant. Generated file helpers and command wrappers use an absolute shell and a fixed path of system programs. Python helpers run `/usr/bin/python3 -I`, so workspace modules and user startup files cannot replace them.

The check is a fixed rule and can be wrong. Mutable scripts, imports and program settings can have indirect effects. This check does not inspect each network connection or prevent all data transfer. Public internet access remains available.

## Command output

Up to 1 MiB of output returns to the model per command. Larger output keeps its first and last 512 KiB and names the complete log in the workspace; the model sees the tail.

## Browser scripts

The `browser_run` tool takes JavaScript the model wrote and runs it apart from your computer, the browser and the workspace. In the desktop app, the server starts a new container from the workspace image for each script and removes it afterwards:

- no network, no mounted folder or volume, a read-only root and no environment from the server;
- an unprivileged user with no capabilities and `no-new-privileges`;
- 256 MB of memory, 1 CPU, 64 processes, and a hard stop after 75 seconds;
- Node with its permission model on (no files, child processes or workers) and code generation from strings off.

The script cannot reach cookies, page sessions, provider keys, the owner key, workspace files or any address. It can only send `page` requests to the server over its standard input and output. The server treats each request as one `browser` call: the same trust check, the same address rules and the same exact-argument card. A card ends the script. The container is not the boundary for what a step does; that check is.

A script holds at most 20 actions and 60 seconds, its output is cut at 40,000 characters and 100 console lines, and **Stop** kills it. A step that fails reports its number, what already ran and whether it may have taken effect. Nod does not retry a step or a script.

### On a self-hosted server

The server's Docker proxy can't create containers. Instead, the `scripts` service in the Compose file runs one long-lived container from the workspace image, and every script runs in it:

- the same limits: no network, no volume, a read-only root, an unprivileged user with no capabilities, `no-new-privileges`, 256 MB of memory with no swap, 1 CPU and 64 processes;
- no `/dev/shm`, so no place a script can leave data;
- the proxy runs one exact command in it, the server's Node command and script runner, as that user, with no environment and no other option.

Because the container stays up, these rules keep one script away from the next:

- The server runs one script at a time.
- A script starts by killing every other process in the container, so nothing from an earlier script is still running.
- The container's first process ends any script after 75 seconds, even one that loops, and any process a script forked. A script cannot stop or kill that process.
- **Stop** ends a waiting script at once. A script busy in a loop ends when the next script starts, or after 75 seconds. It can't act in the meantime, because the server no longer answers it.

A throwaway container protects more than this in one case. If a script broke out of both the script runner and Node's permission model, it could stay in the shared container and interfere with later scripts until the container restarts. Restart it with `docker compose restart scripts`.

Nod offers `browser_run` only while that container is running. An installation whose Compose file has no `scripts` service takes one step at a time.

## The browser container

The browser is a separate container. It doesn't share mounts or a network namespace with the workspace. The server drives it through a fixed stdin bridge: it runs `bridge.mjs` inside the browser container over the restricted Docker proxy, sends JSON request frames on stdin, and reads one framed answer on stdout.

```mermaid
sequenceDiagram
  participant Server
  participant Bridge as bridge.mjs
  participant Chromium
  Server->>Bridge: request frame with namespace and thread
  Bridge->>Chromium: one browser action
  Chromium-->>Bridge: result
  Bridge-->>Server: answer frame with the same id
  Note over Server: a chunk or frame line is skipped<br/>a missing or different id is uncertain
```

The bridge accepts a fixed list of methods: `act`, `currentPage`, `screenshot`, `control`, `typedLogin`, `clear` and `retire`, plus `hold`, `download`, `upload`, `injectCredentials` and `hello`. It uses a namespace derived from the data folder and a thread ID. Answers are capped at 20 MB. A download comes back as a series of base64 chunk lines that the server joins in order and stops at 32 MiB; an upload goes the other way as ordered 3 MiB data frames after the request. A request and its secret-bearing frames go on the bridge's input only, never on a command line or in the environment, and the server never logs a frame. The server and the browser image already speak these methods, so using them needs no new image, except that a saved sign-in needs the entry check described below. If an older image doesn't answer one, the error says the private browser may be older and how to update it. Each call has a deadline: 30 seconds for an action, 10 for reading the page and 12 for a screenshot. A call that does not answer in time is cancelled with an error naming the method and the seconds, and the server never repeats an uncertain action.

An app update does not replace the private browser image, so a new Nod can run with an older image. The server accepts only what both can do safely: a click, a type or a key press is bound to what the owner approved, and a key press or dismissed dialog that an older image cannot bind to its page is refused with a message that says the private browser may be older and how to update it. The identity check on clicks is the same for both.

The private entry check lives only in the browser image, so the server asks for it before a saved login is used. `hello` takes no page and no thread, and the worker answers with a protocol number that it builds in; `injectCredentials` runs only when that number reaches the one this server needs. An older image rejects `hello`, answers without a number or answers with a lower one, and the server then refuses `sign_in` before it decrypts the saved login or claims its single use, and before an approval card is shown. The number is read only from the answer to `hello`, never from page content or another answer, so a page cannot raise it. The refusal says in the owner's language how to update the browser, and tells the model to offer the owner the browser. A browser that cannot be reached gives its own error instead. Handoff, download and upload need no such number: the image has had them, unchanged, since the previous release. `src/shared/browser-protocol.json` holds two numbers: `entryCheck`, the lowest answer that may type a saved login, and `image`, the answer of the image this Nod was released with, which the desktop notice compares against.

When the browser misses a deadline, is interrupted or doesn't close within five seconds, Nod stops waiting and treats the result as uncertain. A later attempt is a new action that needs a new snapshot and, for a mutation, a new approval.

Chromium runs headed on a private virtual display. A snapshot returns the page as accessible text with `@eN` references, up to 40,000 characters, and an offset reads the rest. A snapshot can be narrowed with a CSS selector; when the selector can't be used, Nod returns the whole page and says why. A page that shows nothing yet is read once more after it loads. The model treats all page text as untrusted data.

The browser reaches public HTTP and HTTPS addresses. It refuses a URL with embedded credentials and does not open a local or private address. Saved browser sessions are not available in this build, so the browser container receives no login cookie from Vault. Its only cookies are the ones pages set in the bot's own profile.

The browser proxy checks all the addresses for a website. It blocks the connection if any address is private or reserved. If one public address does not respond, the proxy can connect to another address from the same lookup. It sends the request only once.

If navigation fails, Nod checks that the tab shows the requested address before it reads a partial page. For known network errors, Nod reports the Chromium error code and omits the address from the error.

A handoff starts when the model calls the `handoff` browser action in work you started in the app. The server checks that a page is open, writes the model's short instruction (links removed) as the assistant's message, holds the page open for 30 minutes and pauses the turn. The view accepts input only while the turn is waiting on that handoff, after the first image loads and the server confirms it. **Return to Nod** moves the handoff from pending to completed in one step, so a second click resumes nothing; the server then releases the hold and starts a new turn with a note of its own that is not the owner's words. **Cancel**, Stop, a new message, a new chat and the 30-minute limit end the handoff without that turn. The panel's input goes to the page only; it is not stored in a message or shown to the model. An open view keeps the session active even when the page does not change. A late click or keystroke cannot reopen a closed browser.

When a page opens a popup, such as a sign-in window, the session follows the new tab for its actions and for the handoff view, and returns to the page that opened it when the popup closes. A `tab_switch` by the model stays in force until that tab closes. The handoff view streams JPEG frames of the active tab in place of PNG; a screenshot attached to the chat stays PNG.

## One browser per bot, a window per session

The browser container runs one Chromium for each bot, and the main Nod counts as its own bot. Each Chromium has its own profile folder under the container's data folder, named by a short key derived from the bot's ID. Every conversation, task, scheduled or background run and subagent of a bot gets its own window in that bot's Chromium, so its page stays painted for screenshots and the handoff view. The server sends the bot's ID with every browser request, and the first request of a session fixes its bot; a request with no bot uses the main Nod's browser. Each session has its own agent-browser driver, attached to that Chromium over the DevTools protocol and pinned to the session's window. A driver is started with an attach-only browser path, so it cannot launch a Chromium of its own, and sessions act in parallel without touching each other's pages. All windows follow the same public-address guard, but each bot's Chromium has its own proxy instance, DevTools connection, driver and restart state. Nod keeps one DevTools connection per Chromium to place each window, track the tabs each session opened and route downloads.

A Chromium per bot replaces one per session, which is where most of the container's memory went: a session of a bot that is already running costs a window and a small driver.

- **A bot's browser starts on demand.** It starts on the first browser call of one of the bot's sessions and stops with its driver and proxy when the bot's last session is closed or evicted, so an idle bot uses no memory. Its profile folder stays, so its cookies survive. All Chromium processes are stopped when the service stops. The first start after the service starts also removes the per-session and shared profile folders of earlier versions and keeps every bot's profile.
- **Bots do not share cookies; a bot's sessions do.** Each bot's profile keeps its own cookies, local storage and carts, so a site one bot signed in to during a handoff is not signed in for another bot. Sessions of the same bot on one website share them until the bot is removed. The sessions' state is otherwise separate: each has its own window, driver, saved last page, screen and download folder. Nod types a saved login only through the sign-in step and enters no saved card, and the trust check in `nod-rs/src/api/trust.rs` decides every non-read step for the bot that takes it. A sign-in in a bot's profile is not an approval for a step.
- **Few live sessions on small hosts.** When the container has less than 2 GB of memory, Nod keeps up to 2 live sessions across all bots and closes an unheld, idle session after 15 seconds when a new one opens; its last page reopens on its next step. Held and busy sessions and credential entry are never closed this way. A session that cannot get a slot in time fails with `browser_sessions_busy`.
- **Tabs a page opens belong to its session.** A popup or new tab is followed and the session returns to its opener when it closes. `tab_list` and `tab_switch` list and accept only the session's own tabs, and a tab keeps the same ID while it is open.
- **Closing a session closes its windows and driver**, not its bot's browser while another session of the bot is open, and never the profile. Removing a bot closes its sessions and its Chromium and deletes its downloads, saved screen and browser profile, so its cookies are gone.
- **Downloads stay with their session.** The browser saves each download to one private folder and Nod moves the finished file to the session whose tab started it. A file no session started is deleted.
- **A lost session recovers on its next step.** Before each step Nod asks the browser which of the session's tabs are still open and checks the driver with one small read. If either is gone, it starts a new driver, or the browser first when it crashed, and reopens the session's last page without its query string, read-only: if the reopen fails, the session is closed and nothing is retried. A session that stopped during an action does not reopen on its own, because the action may have happened; the model opens the website again, checks the result and never repeats the action.
- **A browser that stops answering is restarted.** When the browser cannot give a session a blank window, Nod waits up to 60 seconds for the bot's other sessions' steps to finish, then stops that bot's Chromium and its owner driver. Other bots' browsers are not touched. It never does this while a session is held or entering a value, and at most once in 10 minutes. The model gets `browser_restarted` (no page opened) and opens the website again. The bot's other sessions reopen their last page on their next step, and text typed but not submitted is lost.

## Browser mutations

Reading runs directly: `open`, `snapshot`, `scroll`, `back`, `forward`, `reload`, `tab_list`, `tab_switch`, `wait` and `screenshot`. A screenshot becomes a chat attachment, and the model sees it as a picture when its model can see pictures. See [Images](/connect/models/#images).

The screenshot is taken with agent-browser's numbered labels, where label `[N]` is the ref `@eN`, and the answer carries the picture size and the address, window size and scroll position it was taken at. Nod keeps that one picture for the thread so `click_at` can name a position in its pixels, and compares the four values again before the card. The click itself is the same point click as any other, bound to the control under the point. An image that does not know labelled screenshots answers with a plain one and no positions.

A `wait` takes one condition (text to appear, a URL to match or a page load state, with `waitMs` as its timeout) or `waitMs` alone for a pause of up to 10 seconds. A failed browser step returns its code and the specific reason from `src/shared/browser-errors.json`, which the server and the browser container share.

Changing a page becomes an approval card: `click`, `click_at`, `fill`, `type`, `press`, `select`, `check`, `uncheck`, `hover`, `drag`, `evaluate`, `accept_dialog` and `dismiss_dialog`. The card names the page and exact text, key, script or points, with the control's role and name, the focused control for a key press, the message of a dialog and where a form would be sent. When Nod can't identify the control, it asks for a new snapshot instead of showing a card. **Allow once** runs that one step with those arguments, and only while the page and control still match. If the page, frame or control changed, Nod refuses it and does not retry.

Two steps run without a card in work you start: `hover`, and `click` on a plain link. The same rule serves the `browser` tool, `browser_run` and a direct OpenCode chat, and it doesn't apply to your own Chrome or ego lite. A click runs without a card only when all of this is true:

- the browser itself reports that the link leads to an `http` or `https` address other than the page's own;
- the link sends no form, and no dialog is open;
- every named element Nod sees around it is a plain area, such as a region, group or form;
- neither the link nor what is clicked inside it has an inline click handler, a `download` mark or a framework's method or confirm mark, such as `data-method`, `data-confirm` or `hx-post`;
- no private data was read in this request. After an earlier request read private data, these steps count toward the [five page links](/trust/approvals/#what-needs-your-words-first).

Buttons, tabs, menus, options, fields, checkboxes, script links and anything Nod can't identify still get a card. The step is bound to the same page and control as a card would be, so a page that changed is refused. Two limits remain. When Nod picks a control by its reference, it sees the control without the areas around it. And a script that a page attaches to a real link without marking it can still act on the click. A private browser from an older version doesn't report where a link leads, so every click gets a card until it is updated.

A scheduled or background run may open pages, read, scroll, wait and take a screenshot. It cannot approve or perform a mutation. A mutation from that run waits for the owner in chat.

## Vault and secrets

The server leaves page reading to the model and the browser driver. The one exception beside the reads named above is private entry. Before it types a saved login into a page, it checks the live element in the browser container: the element's type and visibility, the form or small sign-in step it belongs to, the submit control's form, and the address the form sends to. It decides nothing else about the page, and it refuses with the specific reason and fills nothing when a check fails. It then clears any box it had started to fill.

Your [ego lite browser](/connect/ego-lite/) is not the browser container. Its fixed driver reads the control a card names, to check it again before the step, and looks for password, code and card fields so their values and pictures never reach the model.

The browser tool refuses selectors that look like a password, one-time code, card number or security code. It has no saved-login, saved-session or card entry action, and the model is told never to ask for a secret in chat. A website with a separate sign-in flow needs you to use your own browser.

Known secret values are removed from tool output and masked in screenshots when the host recorded them, such as a value just revealed in Vault. An arbitrary secret the model never received is not known to that filter. Do not paste one into chat.

## Related resources

- [Nod's browser](/use/browser/)
- [Workspace and files](/use/workspace/)
- [Local files](/connect/local-files/)
- [Security model and limits](/trust/security-model/)
