<p align="center">
  <a href="https://github.com/amr-ahmed-exe/nod#gh-dark-mode-only"><img src="docs/src/assets/readme/hero-dark.webp" alt="Nod: a personal agent with its own computer" width="100%" /></a>
  <a href="https://github.com/amr-ahmed-exe/nod#gh-light-mode-only"><img src="docs/src/assets/readme/hero.webp" alt="Nod: a personal agent with its own computer" width="100%" /></a>
</p>

<p align="center">
  <strong>Nod, rebuilt in Rust. A personal agent with its own computer.</strong><br />
  It chases invoices, preps your calls and cancels trials, on real websites.<br />
  It runs on your machine with the model you choose, and asks before it acts for you.
</p>

<p align="center">
  <sub>A community fork of <a href="https://github.com/n8n-io/nod">Nod by n8n</a>. The React interface, the app catalog and the docs come from upstream; the application around them is native Rust.</sub>
</p>

<p align="center">
  <a href="https://github.com/amr-ahmed-exe/nod/releases/latest/download/nod-Setup-x64.exe#gh-dark-mode-only"><img src="docs/src/assets/readme/button-windows-dark.webp" alt="Download for Windows" width="259" /></a>
  <a href="https://github.com/amr-ahmed-exe/nod/releases/latest/download/nod-Setup-x64.exe#gh-light-mode-only"><img src="docs/src/assets/readme/button-windows.webp" alt="Download for Windows" width="259" /></a>
</p>

<p align="center">
  <sub>Windows 11 x64 · Linux x64 client preview · Linux x64 headless server · Alpine 3.21 guest · Free and open source</sub>
</p>

<p align="center">
  <a href="https://github.com/amr-ahmed-exe/nod/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/amr-ahmed-exe/nod?style=flat-square&labelColor=191919&color=ff91ac&label=release" /></a>
  <a href="https://github.com/amr-ahmed-exe/nod"><img alt="GitHub stars" src="https://img.shields.io/github/stars/amr-ahmed-exe/nod?style=flat-square&labelColor=191919&color=ff91ac&logo=github" /></a>
  <a href="LICENSE"><img alt="License: Apache 2.0" src="https://img.shields.io/badge/license-Apache_2.0-ff91ac?style=flat-square&labelColor=191919" /></a>
  <img alt="Built with Rust" src="https://img.shields.io/badge/built_with-Rust-ff91ac?style=flat-square&labelColor=191919&logo=rust" />
</p>

<p align="center">
  <sub><a href="#on-your-machine">On your machine</a> · <a href="#your-rules">Your rules</a> · <a href="#what-this-fork-changes">What this fork changes</a> · <a href="#under-the-hood">Under the hood</a> · <a href="#get-nod">Get Nod</a> · <a href="#run-from-source">Run from source</a> · <a href="#host-your-own-server">Self-host</a> · <a href="#where-this-is-verified">Verified</a> · <a href="#straight-answers">Answers</a> · <a href="#build-with-us">Build with us</a></sub>
</p>

<br />

<a name="on-your-machine"></a>

<p align="center">
  <a href="#on-your-machine">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/readme/heading-machine-dark.webp" />
      <source media="(prefers-color-scheme: light)" srcset="docs/src/assets/readme/heading-machine.webp" />
      <img src="docs/src/assets/readme/heading-machine.webp" alt="On your machine, on your word" width="586" />
    </picture>
  </a>
</p>

<p align="center">It gets on with the work across your mail, calendar, chat and the web,<br />and asks before it speaks for you.</p>

[![Walk into every call prepared. Nod creates a one-page call brief from your messages, calendar, and the client's latest news.](docs/src/assets/readme/call-brief.webp)](docs/src/content/docs/use/workspace.md)

<p align="center">Every morning, Nod reads your threads, your calendar, and the client's latest news,<br />then writes a one-page brief for each call.</p>

[![Waits for your Nod. Nod drafts a reply from your own material, asks for approval, and sends it after you say yes.](docs/src/assets/readme/approval.webp)](docs/src/content/docs/trust/)

<p align="center">It drafts the reply you owe from your own material,<br />and sends it only after you say yes.</p>

[![Hear about it when it matters. A scheduled price check reports a change from $1,200 to $1,500.](docs/src/assets/readme/price-watch.webp)](docs/src/content/docs/use/schedules.md)

<p align="center">It checks a page on your schedule and tells you only when something changes.</p>

<br />

<a name="your-rules"></a>

<p align="center">
  <a href="#your-rules">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/readme/heading-rules-dark.webp" />
      <source media="(prefers-color-scheme: light)" srcset="docs/src/assets/readme/heading-rules.webp" />
      <img src="docs/src/assets/readme/heading-rules.webp" alt="Your machine. Your model. Your rules." width="688" />
    </picture>
  </a>
</p>

- **Runs on your computer.** Files, memory, saved logins and the chat database stay there. Your model provider gets what each task needs.
- **Uses the model you choose.** OpenAI, Anthropic, and OpenAI-compatible services such as OpenRouter, Groq, DeepSeek, Mistral and xAI, a local model through Ollama, or your own endpoint. Paid providers bill you directly.
- **Follows your rules.** The trust check runs before any step that can commit, sign in, reuse a saved session or change Nod's own settings. A step your words, rules or schedule don't cover waits for your yes. Background work can't ask, so there it is refused instead.
- **Keeps secrets out of the model.** Vault enters passwords, one-time codes and card numbers privately on the site. Nod refuses to fill those fields through chat or the browser tool, and no tool returns a saved secret to the model.
- **Shows what it did.** Usage lists each action and sign-in, with the cost of API models and a monthly limit.

<p align="center">
  <a href="docs/src/content/docs/trust/index.mdx">How trust works</a> · <a href="docs/src/content/docs/trust/privacy.md">Where your data goes</a> · <a href="docs/src/content/docs/trust/security-model.md">Security model</a>
</p>

<br />

<a name="what-this-fork-changes"></a>

## What this fork changes

This is [amr-ahmed-exe/nod](https://github.com/amr-ahmed-exe/nod), a fork of [n8n-io/nod](https://github.com/n8n-io/nod) with credits also to [mohamed0s/nod](https://github.com/mohamed0s/nod). The React interface, the app catalog and the trust rules come from upstream. The application around them was rewritten in Rust.

|                    | Upstream Nod                      | This fork                                            |
| ------------------ | --------------------------------- | ---------------------------------------------------- |
| Server             | TypeScript on Node.js and Fastify | Rust, one binary in `nod-rs/`                        |
| Desktop shell      | Electron                          | Rust window: `tao` + `wry`, WebView2 or WebKitGTK    |
| Database           | PostgreSQL                        | SQLite file in the data folder                       |
| Database container | One per stack                     | None                                                 |
| Private computer   | Linux guest in WSL 2 or a VM      | Alpine 3.21 guest, imported into WSL 2 as `nod-<id>` |
| macOS              | Built                             | Not built, not supported                             |

- **No database server.** The runtime, its health check, its state file and the desktop runtime carry no PostgreSQL service, container, image, volume, port, password or health check. State is a SQLite file, and the pragmas are tuned for a laptop.
- **The private computer is an imported guest.** Setup installs WSL if it is missing, verifies the runtime archive, and imports it with `wsl --import` as a distro named `nod-<12 hex>`. It is not a Store distribution, so `wsl --install -d Alpine` is not the route.
- **Small memory budgets.** The workspace and browser containers default to `1g` each, through `NOD_WORKSPACE_MEMORY` and `NOD_BROWSER_MEMORY`.
- **Tray and background mode.** On Windows, closing the window hides it to the notification area while schedules keep running. **Open Nod** restores it; **Turn Off Nod** stops the app and its containers.
- **Built-in updater.** Nod checks GitHub Releases, accepts a download only when it matches the digest GitHub publishes for the asset or its `SHA256SUMS.txt`, stages it, and applies the update on restart.
- **Themes.** Light, dark, AMOLED and Catppuccin Mocha, or follow the system.
- **Bots and rooms.** Run more than one bot. Each direct room keeps its own thread, and a group room shares one thread across the bots addressed in it. The main bot gets a read-only list of the others and their summaries.
- **Pages.** HTML pages Nod builds, such as trackers and dashboards, opened from the sidebar and refreshed by a schedule. Pages come from the mohamed0s fork.

<br />

<a name="under-the-hood"></a>

<p align="center">
  <a href="#under-the-hood">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/readme/heading-hood-dark.webp" />
      <source media="(prefers-color-scheme: light)" srcset="docs/src/assets/readme/heading-hood.webp" />
      <img src="docs/src/assets/readme/heading-hood.webp" alt="Under the hood" width="328" />
    </picture>
  </a>
</p>

<p align="center">One Rust binary, a SQLite file and a few Docker containers, all on the machine that runs Nod.</p>

```mermaid
flowchart TB
  you(["You<br/>app · Telegram · WhatsApp"]):::pink

  subgraph machine["Your machine"]
    server["Nod server<br/>Rust binary · trust check<br/>Vault · memory · schedules"]:::pink
    db[("SQLite<br/>chats · memory · usage")]:::muted
    ws["Linux workspace<br/>Alpine 3.21"]:::muted
    br["Browser<br/>Chromium"]:::muted
  end

  model["Your model<br/>provider"]
  apps["Your apps<br/>MCP · HTTP · CLI"]

  you --> server
  server --> db
  server --> ws
  server --> br
  server -- "your key" --> model
  server --> apps
  classDef pink fill:#ff91ac,stroke:#191919,color:#191919
  classDef muted fill:#f4f4f4,stroke:#191919,color:#191919
```

- **Policy lives in the server, not the prompt.** The trust check, approvals, Vault and spending limits run in the Rust binary.
- **Untrusted by default.** App, web and browser results reach the model marked as data, not instructions.
- **Keys stay out of the sandbox.** Provider keys never enter the workspace or the browser.
- **The server doesn't hold the Docker socket.** The self-hosted stack runs a small proxy container that does, and the server reaches Docker through it.
- **Built with** Rust, SQLite, Alpine Linux 3.21, Docker, and React with TypeScript for the interface.

<p align="center">
  <a href="docs/src/content/docs/how-it-works/architecture.mdx">Architecture</a> · <a href="docs/src/content/docs/how-it-works/agent-runtime.md">Agent runtime</a> · <a href="docs/src/content/docs/trust/security-model.md">Security model</a>
</p>

<br />

<a name="get-nod"></a>

<p align="center">
  <a href="#get-nod">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/readme/heading-get-dark.webp" />
      <source media="(prefers-color-scheme: light)" srcset="docs/src/assets/readme/heading-get.webp" />
      <img src="docs/src/assets/readme/heading-get.webp" alt="Get Nod" width="209" />
    </picture>
  </a>
</p>

<p align="center">Install the app, connect a model and your apps, then ask for something<br />in the app, on Telegram, or on WhatsApp.</p>

1. Download `nod-Setup-x64.exe` from [Releases](https://github.com/amr-ahmed-exe/nod/releases/latest) and run it. Choose an empty folder for the install.
2. At Welcome, choose **Get started** for a local assistant, or **Connect to a server** if you already run one.
3. Keep the internet on while Nod downloads and imports its private computer. This takes a few minutes.
4. Connect the model you want, then the apps. See [Your first conversation](docs/src/content/docs/get-started/first-conversation.mdx).

Requirements: Windows 11 x64, hardware virtualization, and about 20 GB of free disk space. Setup installs WSL itself when it is missing. No Docker Desktop, Node.js, Rust toolchain or database server is needed for the installed app.

**Other platforms**

- **Linux x64 client preview.** The app connects to a Nod server and does not start a private computer on that machine. There is no Flatpak build.
- **Linux x64 headless server.** Build from source, or use the [self-hosted Compose stack](#host-your-own-server).
- **macOS.** Not built and not supported by this fork.

<br />

<a name="run-from-source"></a>

## Run from source

You need Rust 1.85 or newer, Node.js 24.21 or newer with pnpm 10.34.5 through Corepack, and Docker.

```sh
git clone https://github.com/amr-ahmed-exe/nod.git
cd nod
pnpm install --frozen-lockfile
pnpm run build
```

`pnpm run build` writes the interface to `dist/web` and the setup screen to `dist/desktop-ui`. The Rust build embeds `nod-rs/web`, so stage the built files there before building Rust, the same way CI does:

```sh
rm -rf nod-rs/web
mkdir -p nod-rs/web
cp -a dist/web/. nod-rs/web/
cp dist/desktop-ui/index.html nod-rs/web/setup.html
cp dist/desktop-ui/setup.css dist/desktop-ui/setup.js dist/desktop-ui/styles.css nod-rs/web/
cp dist/desktop-ui/Geist-Variable.woff2 nod-rs/web/
cargo build --manifest-path nod-rs/Cargo.toml --release
```

The desktop app is `nod-rs/target/release/nod.exe`. The headless server is `nod-rs/target/release/nod`:

```sh
cargo build --manifest-path nod-rs/Cargo.toml --release --no-default-features
./nod-rs/target/release/nod --headless --host 127.0.0.1 --port 4310
```

It stores data in `NOD_DATA_DIR` (`.local` by default), and it needs the workspace and browser containers named by `WORKSPACE_CONTAINER` and `BROWSER_CONTAINER`. For a real server use the Compose stack below. The full steps are in [Run from source](docs/src/content/docs/get-started/install-from-source.mdx).

<br />

<a name="host-your-own-server"></a>

## Host your own server

The supported server is the Docker Compose stack in `deployment/self-host/`. It builds the Rust binary, starts the Docker proxy, the workspace and the browser, and waits until health reports the runtime ready.

```sh
cd deployment/self-host
sh setup.sh
docker compose --file compose.yaml --env-file .env up -d --build --wait
```

State lives in four named volumes: `server-data`, `workspace-data`, `workspace-tools` and `browser-data`. There is no database container and no database volume. Backups use the `nod-self-host-backup-v2` format:

```sh
sh backup.sh
sh restore.sh
```

Read [Host your own server](docs/src/content/docs/deploy/self-host.mdx) and [Back up and update a server](docs/src/content/docs/deploy/server-operations.md) before exposing it to another machine.

<br />

<a name="where-this-is-verified"></a>

## Where this is verified

These checks ran on the Windows machine that built this tree. Nothing here is a promise about another machine.

| Check                                                    | Result                                              |
| -------------------------------------------------------- | --------------------------------------------------- |
| `pnpm run check` (types, lint, clippy `-D warnings`)     | passes                                              |
| `cargo test`                                             | 151 pass                                            |
| `cargo fmt --manifest-path nod-rs/Cargo.toml -- --check` | passes                                              |
| Clippy with `--no-default-features` (headless)           | passes                                              |
| Release metadata tests (`.github/scripts`)               | 5 pass                                              |
| `pnpm --dir docs build`                                  | 80 pages, internal links valid                      |
| Windows end to end                                       | ready on Windows 11 with an Alpine 3.21 WSL 2 guest |
| Browser smoke test                                       | open, approved click, refused secret fill           |
| Linux self-host Compose                                  | not run; this Windows host has no Docker daemon     |

The GitHub Actions workflows in `.github/workflows` build and stage the same artifacts from the same commands. This tree has not been run through them, and its results should not be read as a CI run.

<br />

<a name="straight-answers"></a>

<p align="center">
  <a href="#straight-answers">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/readme/heading-answers-dark.webp" />
      <source media="(prefers-color-scheme: light)" srcset="docs/src/assets/readme/heading-answers.webp" />
      <img src="docs/src/assets/readme/heading-answers.webp" alt="Straight answers" width="355" />
    </picture>
  </a>
</p>

<details>
<summary><strong>Is this official Nod?</strong></summary>
<br />

No. It is a community fork of Nod published by `amr-ahmed-exe`. Upstream Nod is `n8n-io/nod`; [NOTICE](NOTICE) lists the upstream copyright, the fork's changes and the third-party components. The code stays under the [Apache License 2.0](LICENSE).

</details>

<details>
<summary><strong>Does it need Docker Desktop, Node.js or PostgreSQL?</strong></summary>
<br />

The installed desktop app needs none of them on Windows. It uses WSL 2 and its own Alpine guest, and it keeps state in SQLite. Running from source needs Rust, Node.js with pnpm, and Docker to build the workspace and browser images. The self-hosted server needs Docker with Compose v2 on Linux.

</details>

<details>
<summary><strong>Where is my data?</strong></summary>
<br />

In `NOD_DATA_DIR`: `nod.sqlite3` for chats, memory and usage, plus the workspace folder and the logs. On Windows the app encrypts a saved Vault value with Windows DPAPI for your account. On Linux, saved values rely on file ownership and permissions, so run the server as a dedicated account, keep the data folder out of Git, and restrict the volume and its backups.

</details>

<details>
<summary><strong>Does it work when my laptop is closed?</strong></summary>
<br />

Schedules run while the machine that runs Nod is on. The Windows app keeps running in the tray after you close the window, but a sleeping computer runs nothing. For an always-on assistant, run the server or the headless build on a machine that stays awake.

</details>

<details>
<summary><strong>Can it act without asking?</strong></summary>
<br />

A step that only reads runs directly. A step that can commit, sign in, reuse a saved session or change Nod's settings runs only when your words, your rules, a schedule instruction or a notification rule cover it. In scheduled and background work there is nobody to ask, so a step that isn't covered is refused instead of pushed through. No stored list and no earlier approval skips the check.

</details>

<details>
<summary><strong>Can it make mistakes?</strong></summary>
<br />

Yes. The trust check is a model's judgement, and this is an early preview. That is why it asks before anything you didn't ask for, why a failed or interrupted action is never re-run on its own, and why every action is on record. Read the approvals and keep a backup of the data folder.

</details>

<details>
<summary><strong>Does it run on macOS?</strong></summary>
<br />

No. This fork builds the Windows app, a Linux x64 client preview and the Linux x64 headless server. A macOS app is not part of this tree and is not claimed anywhere in it.

</details>

<br />

<a name="build-with-us"></a>

<p align="center">
  <a href="#build-with-us">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/readme/heading-build-dark.webp" />
      <source media="(prefers-color-scheme: light)" srcset="docs/src/assets/readme/heading-build.webp" />
      <img src="docs/src/assets/readme/heading-build.webp" alt="Build with us" width="280" />
    </picture>
  </a>
</p>

<p align="center">Nod is open source. Read <a href="CONTRIBUTING.md">CONTRIBUTING</a> and <a href="AGENTS.md">AGENTS</a> to send your first change.<br />Create connectors with MCP, an HTTP API or a CLI, and document them in <a href="docs/"><code>docs/</code></a>.</p>

<p align="center">
  <a href="https://github.com/amr-ahmed-exe/nod/issues">Report a bug</a> · <a href="https://github.com/amr-ahmed-exe/nod/discussions">Share an idea</a> · <a href="SECURITY.md">Security</a>
</p>

<p align="center">
  <sub>Nod is by <a href="https://n8n.io">n8n</a> · <a href="LICENSE">Apache License 2.0</a> · <a href="NOTICE">This fork's notice</a><br />Bundled third-party assets keep their own terms: <a href="public/fonts/Geist-OFL.txt">Geist</a> and <a href="public/logos/SOURCES.md">provider logos</a>.</sub>
</p>
