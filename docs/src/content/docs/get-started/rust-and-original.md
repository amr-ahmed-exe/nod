---
title: Nod in Rust and the original Nod
description: How this Rust version of Nod relates to the original by n8n, what is different, what it adds, what it still lacks, and its known problems.
sidebar:
  order: 2
---

This is a community version of [Nod by n8n](https://github.com/n8n-io/nod). The interface looks and works the same way, but the server and the desktop shell are written in Rust. It is not official, and n8n doesn't support it.

The short version: it is smaller and stricter than the original, and it is behind the original in several places. This page says where.

:::note[What this page compares]
It compares this repository at version 0.4.9 with the original's `main` branch on 18 December 2026, which is the original's 0.11.1 release plus later fixes. The original moves quickly. If a row is out of date, [open an issue](https://github.com/amr-ahmed-exe/nod/issues/new/choose).
:::

## How it relates to the original

- **Same interface, new server.** The React interface, the app catalog and the shape of the docs come from the original. The server, the database layer, the desktop shell, the updater and the private computer's runtime were rewritten in Rust, in `nod-rs/`.
- **Same licence.** The code stays under the [Apache License 2.0](https://github.com/amr-ahmed-exe/nod/blob/main/LICENSE). The [NOTICE](https://github.com/amr-ahmed-exe/nod/blob/main/NOTICE) keeps n8n GmbH's copyright and lists what this version changed.
- **Credit.** Nod, its interface and its design are n8n's work. The Pages and Jobs ideas come from [mohamed0s/nod](https://github.com/mohamed0s/nod), another fork. This version is maintained at [amr-ahmed-exe/nod](https://github.com/amr-ahmed-exe/nod).
- **Separate history and numbers.** The repository started on 25 November 2026 as a clean tree, with no shared Git history with the original. It caught up with the original's 0.10.16 on 14 December 2026 and has followed its own path since. Version 0.4.9 here and 0.11.x there are unrelated numbers.
- **No data bridge.** Nothing here imports a chat, memory or Vault from the original's database.

## Coming from the original Nod

One Windows account holds one of the two. Both use the same install folder, data folder and private computer name, so this version's Setup and app stop, and change nothing, while the original is installed or its data is still there. Uninstalling the original keeps its data, so you also delete or rename that folder. See [Coming from the original Nod](/get-started/install-desktop/#coming-from-the-original-nod).

## At a glance

| Part                   | Original                                                    | This version                                                                        |
| ---------------------- | ----------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| Server                 | TypeScript on Node.js, Fastify and `pg-boss`                | One Rust binary                                                                     |
| Desktop shell          | Electron                                                    | A Rust window on WebView2 or WebKitGTK                                              |
| Desktop systems        | macOS, Windows and Linux (Flatpak and RPM)                  | Windows 11 x64, and a Linux x64 client that connects to a server                    |
| Server systems         | A Linux server                                              | A Linux x64 headless server, through the Compose stack                              |
| Database               | PostgreSQL tables                                           | PostgreSQL, as documents behind one module (`db.rs`)                                |
| Private computer       | A Linux guest on Ubuntu 24.04, in WSL 2 on Windows          | An Alpine 3.21 guest imported into WSL 2                                            |
| Commands               | Run with internet access                                    | Run offline by default, with two other [internet settings](#the-private-computer)   |
| Who decides permission | One model review, then server checks                        | Fixed rules in the server. No model is asked                                        |
| Browser                | One browser profile, one tab for each job                   | One Chromium and profile for each bot, one window for each session                  |
| Telegram and WhatsApp  | The same conversation as the app. WhatsApp links by QR code | The same conversation as the app. WhatsApp through Meta's Cloud API only            |
| Analytics              | PostHog, with a choice at setup                             | None                                                                                |
| Updates                | The original's releases                                     | This repository's releases, installed only when their SHA-256 matches a signed list |

## Size and speed

These are the only figures this repository has measured. Each is one reading on one Windows machine, taken on the branch that caught up with the original's 0.10.16. None was averaged or compared with the original, and none was measured again for 0.4.9.

| What was measured                           | Reading                                  |
| ------------------------------------------- | ---------------------------------------- |
| Release server binary                       | About 24 MB                              |
| Server process, idle                        | About 17 MB working set                  |
| Browser container, idle                     | About 26 MiB                             |
| Browser container, one bot browsing         | About 360 MiB                            |
| Browser container, each additional bot      | About 307 MiB more, one Chromium per bot |
| Browser container, after the sessions close | About 43 MiB                             |

The container limits are settings, not measurements. This version gives the workspace and the browser 1 GB each by default. The original's desktop runtime gives each 2 GB, or less on a computer with 8 GB of memory or less.

No figure here says this version is faster or gives better answers than the original. How fast a first reply arrives depends mostly on the model provider you connect. See [Measurements and evaluations](/how-it-works/benchmarks/) for what was and wasn't measured.

## What is different

### The private computer

- **Offline by default.** A command the model runs has no internet unless its card says otherwise. **Package registries only** reaches the official registries for npm, PyPI, crates.io, RubyGems, Maven Central, NuGet, Packagist, Hex and pub.dev, and nothing else, with install scripts off. **The internet** always waits on a card.
- **A plan on one card.** Up to eight commands wait on one card, run in order and stop at the first failure.
- **Background commands.** In the desktop app, a long build or install runs in the background for up to 15 minutes, and Nod adds a note to the chat when it ends. A self-hosted server has none.
- **Files put back.** If a command Nod ran without being asked removes, moves or renames a file, Nod puts the file back.
- **Fewer tools preinstalled.** The original's workspace carries Python libraries such as `python-docx` and `openpyxl`. This version carries LibreOffice, qpdf and Ghostscript, and installs a library when you allow it. Nod reads PDF and Office files, and makes Word, PDF and Excel files from text, with fixed programs that need no command.

See [Workspace and files](/use/workspace/) and [Sandbox and browser isolation](/how-it-works/sandbox-and-browser/).

### Approval cards and trust rules

- **Rules, not a model's opinion.** The original asks one model whether you asked for an action. This version decides from the tool, the run type and the exact arguments, with no model call by default. A rule can still be wrong, and it can't understand a request the way a model does. **Fewer approval cards**, off by default, adds a much narrower form of the original's check: only some connected-app actions, only from your own typed words, and every address and amount must be in them.
- **More cards for browser work.** The original runs the steps that lead to what you asked for without asking. Here, every click, text entry, key press, drag or script in Nod's browser waits on a card for that exact page and control, except hovering and clicking a plain link to another address.
- **Addresses after outside content.** After Nod reads a web page, an email or a file in a request, it opens only an address you wrote whole or a search returned, and it limits the links it follows. The original has no such rule.
- **Phone answers.** You can answer a card by typing in chat, Telegram or WhatsApp. A card for a connected app needs its button or a direct reply, never a bare yes. A card for a command in the private computer, for a change to a file on your computer, for your own Chrome, for a file upload, a page script or a download in the private browser, for an added skill or for a connected app that runs on your own computer is decided only in a Nod client, never from the phone, and payment, sign-in and Vault cards stay in the app.

See [Approvals](/trust/approvals/) and [Security model](/trust/security-model/).

### Handoff, saved sign-in, downloads and uploads

Both versions can hand the private browser to you, sign in with a saved login, and move files in the browser. The differences are on purpose:

|                                  | Original                                                              | This version                                                                                                                                                                                       |
| -------------------------------- | --------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Handoff text                     | The model's own words, links included                                 | One short plain instruction, 600 characters at most, with links and addresses removed                                                                                                              |
| After you return the browser     | A new turn that continues under your earlier words                    | A new turn with a note from Nod that is not your words, so a later step that needs your say-so asks again on a card                                                                                |
| Handoff limits                   | Not documented                                                        | 30 minutes. **Cancel**, Stop, a new message or a new chat ends it, and **Return to Nod** twice resumes once                                                                                        |
| Saved sign-in, who decides       | A model reviews the request, then a card if your words don't cover it | A fixed rule. A card every time, unless your own message names the website                                                                                                                         |
| Saved sign-in in background work | A schedule may sign in automatically                                  | Refused in schedules, tasks, other bots and Telegram or WhatsApp                                                                                                                                   |
| Saved sign-in, which page        | The login's origin                                                    | The exact origin only, once for each turn, website and step. A frame from another origin is refused                                                                                                |
| One-time codes                   | Made on the server from the saved key                                 | The same, made on the server and never shown                                                                                                                                                       |
| Download size                    | Up to 90 MiB, and the file is attached to the chat                    | Up to 32 MiB, saved in the workspace under `attachments/` as outside content                                                                                                                       |
| Download and upload cards        | A click on a download control is checked first                        | A download control and every upload wait on a card. An upload card names the file, its size, type and workspace path, keeps its SHA-256 under **Details**, and nothing is sent if the file changed |

See [Nod's browser](/use/browser/) and [Vault](/trust/vault/#sign-in-with-a-saved-login).

### Your own Chrome

Both versions have a Nod for Chrome extension. They work differently.

|                 | Original                             | This version                                                               |
| --------------- | ------------------------------------ | -------------------------------------------------------------------------- |
| Which tabs      | Any open public tab                  | Only tabs Nod opened, or tabs you shared on a card                         |
| Before a change | The same trust review as other steps | Every open, navigate, click, typing and key press waits on a card          |
| Tab scope       | Not documented                       | A tab belongs to one chat and the one site you approved                    |
| Systems         | macOS, Windows and Linux             | Windows only                                                               |
| Installing      | From a store address                 | You load the extension yourself, so Chrome shows its developer-mode notice |

See [Your Chrome browser](/connect/personal-chrome/).

### Channels, connectors and the database

- **Telegram and WhatsApp.** Both treat them as the same conversation as the app. Here a message from your paired phone is your own message in the main chat, with its history and most tools, and the reply shows in both places. A forwarded, quoted or edited message is never your words, a phone message never changes a bot or a rule without a card, and commands in the private computer, local files, your Chrome, saved sign-in, uploads and connecting an app stay in the app. `/clear`, `/stop`, `/tasks` and `/help` run at once, and Telegram lists them under `/`. See [Telegram and WhatsApp](/use/channels/).
- **Approving from a phone.** Here a command in the private computer, a plan or background job, any change to a file on your computer (moving, writing, editing, exporting or trashing it), a step in your own Chrome, an added skill and an action of a connected app on your own computer or network are allowed only in a Nod client, never from Telegram or WhatsApp, and an unknown card kind counts the same. Declining from the phone still works. See [Approvals](/trust/approvals/).
- **The Vault key.** Both seal saved secrets with AES-256-GCM under `NOD_VAULT_KEY`, check the key at start, and rotate it with the server stopped. Here the key lives in the environment only, the Windows desktop app keeps DPAPI, and the first start with a key checks every sealed value against its source before it saves, and writes no plain copy. See [Vault](/trust/vault/#how-vault-stores-secrets).
- **Connected apps.** Both use Composio, through a connection service that n8n hosts by default. This version lets you point it at your own with `NOD_COMPOSIO_PROXY_URL`, and it no longer has a mode that takes a Composio key directly. See [Apps](/connect/apps/).
- **The database.** Both use PostgreSQL. This version started on SQLite on 1 December 2026 and moved to PostgreSQL on 2 December 2026. It keeps data as documents in one module, and the desktop app starts its own PostgreSQL server in the data folder. See [Architecture](/how-it-works/architecture/).

### What runs where

| Part              | On Windows desktop                         | On a self-hosted server         |
| ----------------- | ------------------------------------------ | ------------------------------- |
| Server and window | One Rust program, `nod.exe`                | One Rust container              |
| Database          | PostgreSQL started in the data folder      | A PostgreSQL service in Compose |
| Workspace         | A container in the WSL 2 guest             | A sibling container             |
| Browser           | A container in the WSL 2 guest             | A sibling container             |
| Your own Chrome   | Your Windows account, through an extension | Not available                   |

## What this version adds

Each row was checked against the original's code and docs on 18 December 2026. "Not found" means a search of its `src` folder and docs for the feature found nothing.

| Added here                                                                                                                                                                                                                                                                                                         | In the original                                                                                                                                                                        |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Offline commands by default, package-registries-only installs                                                                                                                                                                                                                                                      | Not found. Commands run with internet                                                                                                                                                  |
| Plan cards of up to eight commands, and background commands                                                                                                                                                                                                                                                        | Not found                                                                                                                                                                              |
| The exact-address rule after Nod reads outside content                                                                                                                                                                                                                                                             | Not found                                                                                                                                                                              |
| A card for every browser change, bound to the page and control it showed                                                                                                                                                                                                                                           | Not found. Steps toward your request run without asking                                                                                                                                |
| Word, PDF and Excel files made from text without a command                                                                                                                                                                                                                                                         | Not found. The model runs library code instead                                                                                                                                         |
| A plan checklist that shows while Nod works and a receipt line, with the steps inside, under replies that used tools                                                                                                                                                                                               | Not found                                                                                                                                                                              |
| A mail check that skips mail that can't hold a secret and remembers a verdict for 30 days                                                                                                                                                                                                                          | The check exists. Neither shortcut was found                                                                                                                                           |
| A `/` menu in the message box for commands and skills, and files in the `@` menu                                                                                                                                                                                                                                   | Not found. Its `@` menu lists bots only                                                                                                                                                |
| A Jobs page: postings, companies, CVs, a LinkedIn helper, automatic apply with approval, job-mail screening and a weekly report                                                                                                                                                                                    | Not found                                                                                                                                                                              |
| Themes: AMOLED, Semi-AMOLED and Catppuccin Mocha                                                                                                                                                                                                                                                                   | Not found                                                                                                                                                                              |
| A Chrome tool whose tabs are tied to one chat and one site                                                                                                                                                                                                                                                         | The extension exists, with other limits (see above)                                                                                                                                    |
| Model health: a failure is told apart (capacity, rate limit, used-up quota, refused key, slow start), a model that just failed rests, one with no first word in its limit gives way to the backup, **Settings > Models** shows each model with **Check now**, and a line under the reply says who answered and why | The original also moves to a backup when a request fails before the answer starts. The resting time, the first-word limit, the health list and the line under the reply were not found |
| Model abilities and load: what a model can do comes from the provider's own list, then from what the model did before, then from one small test picture. Models that can't chat are hidden and refused. **Settings > Models** marks pictures and, where the provider publishes it, how busy a model is             | The original skips a backup that can't see pictures. Reading the provider's list, the test picture, hiding non-chat models and the load marks were not found                           |
| Nod's own fixed texts (the `/clear` reply, status steps, cards, receipts, phone messages) in the language you write, Arabic or English                                                                                                                                                                             | Not found. Its fixed texts are English only                                                                                                                                            |

Both versions also have bots, artifacts, a Claude plan through Claude Code, built-in skills, `@` tags for bots, backup models, and editing of CSV and Excel files in the file panel. Both send pictures you attach to a model that can see them and skip a backup that can't. This version never calls a model blind from its name. This version reads PNG, JPEG, WebP, GIF and BMP, not HEIC, and it also reads photos sent from Telegram and WhatsApp and a screenshot of its private browser. The original ships 31 task guides. This version ships 37 task recipes that you can turn off one by one. The two sets and the two sheet editors were built separately and differ in detail.

## What the original has that this version doesn't

| The original has                                                                           | This version                                                               | Status                                                                                                                                                           |
| ------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Computer use: native apps on your computer                                                 | Not available. **Settings → Computer use** shows no switch for native apps | Planned for a later version                                                                                                                                      |
| A saved card paid in the browser (`pay`)                                                   | Nod's browser never enters a saved card                                    | Left out for now. No plan yet                                                                                                                                    |
| Background work Nod starts on its own: reading apps on a timer, prepared drafts and nudges | Only your schedules start work without a message                           | No plan yet                                                                                                                                                      |
| A WhatsApp QR link (linked device), with its retry and resume rules                        | Cloud API only                                                             | Left out: it needs an unofficial WhatsApp client, and WhatsApp can ban the number that uses it. The original's retry and resume fixes don't apply without a link |
| Analytics and a usage-data choice at setup                                                 | Sends none                                                                 | Left out on purpose. This version sends no analytics                                                                                                             |
| The email-updates step in setup                                                            | The step's route answers that it isn't available                           | Left out                                                                                                                                                         |
| A landing page and website                                                                 | Docs only, built from `docs/`                                              | No plan yet                                                                                                                                                      |
| An evaluation harness with published task, safety and memory scores                        | Not included. See [Capability evals](/contribute/evals/)                   | No plan yet                                                                                                                                                      |
| macOS, Flatpak and RPM builds                                                              | Not built and not supported                                                | No plan yet                                                                                                                                                      |
| Dragging a file out of Nod into a folder or another program                                | Not available. Save to Downloads, then Show in folder                      | No plan yet                                                                                                                                                      |
| Private repository access with a stored key                                                | The connected GitHub app only                                              | Planned, later                                                                                                                                                   |

## Known problems

This list is current for 0.4.9. Items marked _live test_ are watched in the live runs before a release.

- **Load is shown only where the provider publishes it.** Radeon Cloud documents a public load endpoint, so Nod shows **Busy 90 %** or **At capacity** for its models. Other providers give no load figure, so Nod shows none and doesn't guess. A figure older than five minutes is dropped. Nod never waits for it: the first turn after a start, or after a figure went stale, runs without it.
- **A model with no listed picture support is tested once.** If the test picture gets no answer within 15 seconds, or fails for any reason other than "pictures are not supported", the model stays unknown, Nod sends your picture anyway, and it tries the test again at most every five minutes. Ollama lists no picture support through its OpenAI-compatible list, so its models are tested too.
- **The private browser updates when you choose to.** An app update or a new Setup keeps the private browser image you already have. Nod offers to update it inside your private computer, keeping your files and sign-ins; see [Updating the private browser](/deploy/desktop-app/#updating-the-private-browser). Until then, some steps fail on the old image. A key press with nothing focused is one, and Nod explains why in the chat. The Arabic font for web pages is part of this image; the Arabic PDF fonts are in the workspace image.
- **Saved sign-in on an older browser image.** The check that decides whether a box is safe to type into runs inside the private browser image. Before Nod decrypts or sends a saved login, it asks the browser which checks it has. An older image does not have the sign-in check, so Nod refuses, types nothing and says in your language how to update it. The model is told the same and offers you the browser to sign in yourself.
- **A handoff, a download or an upload on an older image.** These use methods the private browser has had since the previous release, with the same checks, so they keep working. If an older image doesn't answer one, Nod says so and points to **Setup**, and never fails silently.
- **Your own Chrome is Windows only.** Chrome shows a developer-mode notice each time it starts, because the extension isn't in the Chrome Web Store yet.
- **Redaction in pages is best effort.** Nod removes card numbers, passwords and codes from a page before the model sees it, and it can miss one. Close a tab with private content.
- **Some app tools look like reads.** Nod treats a connected-app tool as a read from its name. A small number of tools have read-like names and can still change something. Six were known at the last check.
- **A self-hosted server has fewer command features.** It has no background commands, every command waits on a card and can use the internet, and **Run commands without asking** isn't offered.
- **Browser work asks more often than the original.** That is the price of fixed rules.
- **Replies can mix languages.** Nod's own fixed texts follow the language you write, but the model's reply does not always. When you ask in English about mail written in Arabic, the reply can mix both languages. _Live test._
- **Replies can be slow.** The wait depends mostly on the model provider. In the latest live run a greeting took 4 seconds, summarising three mails 31 seconds, the mail reply card 41 seconds and a Word report 57 seconds, which showed no approval card. One provider earlier took 20 to 45 seconds for a greeting. The line under a slow reply says how long the model took to start and how long Nod's own part took. _Live test._
- **Nod's private Chromium runs without its own sandbox.** The private browser always starts Chromium with `--no-sandbox`, on the desktop and on a self-hosted server: its container settings (`src/providers/container-browser/config.ts`) turn the sandbox off and nothing turns it on. The container is the boundary. It runs as a non-root user with every Linux capability dropped, no new privileges, a read-only file system, a process limit, a memory limit and a private network, so an escape from Chromium would land in that container, not on the host. The original does the same, with the same flag and the same container settings. Your own Chrome is not affected, because Nod's extension runs inside Chrome's own sandbox.
- **The Linux stack hasn't been run end to end.** CI runs the Rust tests on Linux, but nobody has run the whole self-hosted Compose stack with a real workspace and browser yet.
- **A key file and an OS key store aren't supported.** Linux saved values are sealed with `NOD_VAULT_KEY` from the environment only, and a server without that key stores them as entered. The original can also keep a key in a private file, the macOS Keychain or the Secret Service. See [Vault](/trust/vault/).
- **Some work stays in the app.** From Telegram or WhatsApp, Nod can't run commands in the private computer, use your local files or your Chrome, sign in with a saved login, hand you the browser, upload a file or connect an app, and files other than pictures don't come in. It says so, and you open the app.

## What is planned

- **An Android app in 0.5.0.** It connects to your own computer at home and away, or to a self-hosted server by its public address and a token, and its phone layout works like a chat app. The work is on separate branches and isn't in this version yet.
- **Private repository access with a stored key**, later. For now, Nod reaches code through the connected GitHub app.
- **A Chrome Web Store listing** for Nod for Chrome, which would remove the developer-mode notice.

Nothing else here has a date.

## How this page was checked

The original was read from its Git history with `git show` at commit `0e04b9c6`. This version was read from its code and docs. Where a row says "Not found", the search covered the original's `src`, `desktop` and `docs` folders. A feature can still exist under a name that search missed.

## Related resources

- [What is Nod](/get-started/what-is-nod/)
- [Architecture](/how-it-works/architecture/)
- [How Nod compares](/trust/compare/)
- [Measurements and evaluations](/how-it-works/benchmarks/)
