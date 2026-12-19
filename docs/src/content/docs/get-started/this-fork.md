---
title: This fork
description: What this community fork of Nod changes, which features it adds, and where each one is documented.
sidebar:
  order: 2
---

This is a community fork of [Nod by n8n](https://github.com/n8n-io/nod). The React interface, the app catalog and the trust rules come from upstream. The server and the desktop shell were rewritten in Rust so Nod runs in very little memory on a laptop or a small server. The code stays under the Apache License 2.0, and [NOTICE](https://github.com/amr-ahmed-exe/nod/blob/main/NOTICE) lists upstream's copyright and the fork's changes.

It also includes work from [mohamed0s/nod](https://github.com/mohamed0s/nod), another fork of Nod.

## What changed under the hood

| Part          | Upstream Nod                | This fork                                                          |
| ------------- | --------------------------- | ------------------------------------------------------------------ |
| Server        | TypeScript on Node.js       | One Rust binary, `nod-rs/`                                         |
| Desktop shell | Electron, Windows and macOS | A Rust window on WebView2 or WebKitGTK, Windows 11 and Linux x64   |
| Database      | PostgreSQL                  | PostgreSQL, started by the desktop app or run as a Compose service |
| Updates       | Upstream's releases         | This repository's GitHub releases, checked by SHA-256              |
| Analytics     | PostHog usage events        | None. Feedback and traces are off or local                         |

Nothing is measured against upstream for speed or quality. For the memory figures taken on one machine, and for what they do not show, read [Measurements and evaluations](/how-it-works/benchmarks/).

## Features and where to read about them

| Feature                                                                                    | Read                                                                                                         |
| ------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------ |
| Bots, rooms, per-bot apps, skills and memory modes                                         | [Bots](/use/bots/)                                                                                           |
| One browser profile for each bot, a window for each session                                | [Sandbox and browser isolation](/how-it-works/sandbox-and-browser/#one-browser-per-bot-a-window-per-session) |
| Browser handoff, sign-in with a saved login, and file download and upload in Nod's browser | [Nod's browser](/use/browser/), [Vault](/trust/vault/#sign-in-with-a-saved-login)                            |
| Learned and added skills                                                                   | [Skills](/use/skills/), [How skills work](/how-it-works/skills/)                                             |
| Memory notes, background learning and the recall brief                                     | [Memory](/use/memory/), [How memory works](/how-it-works/memory/)                                            |
| First ideas after setup                                                                    | [Your first conversation](/get-started/first-conversation/)                                                  |
| Schedules, one schedule model and task hand-off                                            | [Schedules](/use/schedules/), [Task sessions](/how-it-works/task-sessions/)                                  |
| Claude plan through the local Claude Code program                                          | [Connect a model](/connect/models/)                                                                          |
| Presentation cards, such as compare, draft, chart, map and flights                         | [Workspace and files](/use/workspace/)                                                                       |
| Approvals you answer by typing in chat, Telegram or WhatsApp                               | [Approvals](/trust/approvals/)                                                                               |
| One trust module for apps, browser and Nod's own settings                                  | [Approvals](/trust/approvals/), [Security model](/trust/security-model/)                                     |
| Channel outbox with retry states                                                           | [Telegram and WhatsApp](/use/channels/)                                                                      |
| Job search: postings, companies, CVs, LinkedIn helper, automatic apply, weekly report      | [Job search](/use/job-search/)                                                                               |
| Artifacts and pages                                                                        | [Pages](/use/pages/)                                                                                         |
| Light, dark, AMOLED, semi-AMOLED and Catppuccin Mocha themes                               | [Chat](/use/chat/)                                                                                           |

## What is not here

- No macOS app and no Flatpak. See [Install the desktop app](/get-started/install-desktop/).
- No WhatsApp QR or linked-device connection. WhatsApp uses Meta's Cloud API only.
- No shared conversation, tools, commands, formatting, files or progress in Telegram and WhatsApp. Nod answers each message there on its own. See [Telegram and WhatsApp](/use/channels/).
- No image input. Models get an attached image's name and path, not the picture. See [Images](/connect/models/#images).
- No provider keys or channel settings read from `.env`. Connect models and channels in the app.
- No eval harness and no published task or memory scores. See [Capability evals](/contribute/evals/).
- No agents page. Work for a bot lives in [Bots](/use/bots/), and background work in [Schedules](/use/schedules/).

## Services this build contacts

Nod contacts the model provider you connect, the apps and sites you ask it to use, and GitHub for update checks and the desktop runtime download. Managed apps go through a connection service that n8n hosts at `composio.n8n.cloud` by default, and through Composio. That covers the app list, sign-in and every call Nod makes to a connected managed app. You can [change it](/deploy/configuration/#apps-and-composio). Links in the app to Nod's docs and community open this repository on GitHub. No analytics, feedback or trace endpoint is set by default. See [Your data and privacy](/trust/privacy/).

## Related resources

- [What is Nod](/get-started/what-is-nod/)
- [Install the desktop app](/get-started/install-desktop/)
- [How Nod works](/how-it-works/architecture/)
