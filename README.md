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

|                    | Upstream Nod                      | This fork                                                      |
| ------------------ | --------------------------------- | -------------------------------------------------------------- |
| Server             | TypeScript on Node.js and Fastify | Rust, one binary in `nod-rs/`                                  |
| Desktop shell      | Electron                          | Rust window: `tao` + `wry`, WebView2 or WebKitGTK              |
| Database           | PostgreSQL                        | PostgreSQL (bundled on desktop; Compose service for self-host) |
| Database container | One per stack                     | None on desktop; `postgres:17-alpine` in self-host Compose     |
| Private computer   | Linux guest in WSL 2 or a VM      | Alpine 3.21 guest, imported into WSL 2 as `nod-<id>`           |
| macOS              | Built                             | Not built, not supported                                       |

- **Bundled PostgreSQL on desktop, Compose service for self-host.** The desktop app starts its own PostgreSQL server in the data folder with no database container, image, volume or external port. The self-hosted Compose stack runs a `postgres:17-alpine` service backed by the `postgres-data` volume.
- **The private computer is an imported guest.** Setup installs WSL if it is missing, verifies the runtime archive, and imports it with `wsl --import` as a distro named `nod-<12 hex>`. It is not a Store distribution, so `wsl --install -d Alpine` is not the route.
- **Small memory budgets.** The workspace and browser containers default to `1g` each, through `NOD_WORKSPACE_MEMORY` and `NOD_BROWSER_MEMORY`.
- **Tray and background mode.** On Windows, closing the window hides it to the notification area while schedules keep running. **Open Nod** restores it; **Turn Off Nod** stops the app and its containers.
- **Signed updates.** Nod checks this repository's GitHub releases and installs a download only when its SHA-256 matches a `SHA256SUMS.txt` signed by the release key built into the app. It stages the file and applies it on restart. A second launch brings back the running window instead of starting another copy.
- **Bots and rooms.** Run more than one bot, each with its own name, instructions, memory mode and allowed apps and skills. A direct room keeps one thread per bot, and a group room shares one thread across the bots addressed in it. Nod can hand work to a bot, and removing a bot deletes its data. See [Bots](docs/src/content/docs/use/bots.md).
- **One browser profile for each bot.** The browser container runs one Chromium per bot with its own cookies, and a window per session. Bots do not share sign-ins, and a bot that isn't browsing has no Chromium. See [Sandbox and browser isolation](docs/src/content/docs/how-it-works/sandbox-and-browser.md).
- **Skills, memory and first ideas.** Nod learns skills from multi-step tasks and accepts ones you add. A background learner proposes memory notes from your own messages, and a short recall brief goes with each chat turn. After setup, it suggests first tasks from your connected mail and calendar. See [Skills](docs/src/content/docs/use/skills.md) and [Memory](docs/src/content/docs/use/memory.md).
- **Schedules and tasks.** One schedule model for one-time and recurring runs, with task hand-off from chat. See [Schedules](docs/src/content/docs/use/schedules.md).
- **Claude plan through Claude Code.** An Anthropic connection can run through your own signed-in Claude Code program on the same computer. Nod never reads the login. See [Connect a model](docs/src/content/docs/connect/models.mdx).
- **Presentation cards and typed approvals.** Replies can carry compare, draft, chart, map, booking and flights cards. You can answer an approval by typing in chat, Telegram or WhatsApp. Telegram and WhatsApp replies go through an outbox with retry states.
- **Job search.** A Jobs page for postings, companies, CVs and your profile, with a LinkedIn browser helper, automatic apply with approval for each careers site, job-mail screening, an Automation tab and a weekly report. See [Job search](docs/src/content/docs/use/job-search.md).
- **Themes.** System, Light, Dark, AMOLED, Semi-AMOLED and Catppuccin Mocha.
- **Artifacts and pages.** Files and HTML pages Nod publishes, with versions, listed under Artifacts. Pages come from the mohamed0s fork. See [Pages](docs/src/content/docs/use/pages.md).
- **No analytics.** The server sends no usage data. Feedback has no default recipient and stays off until an operator configures one, and conversation traces stay in the local database. Managed app sign-in still goes through a connection service that n8n hosts by default; see [Configuration](docs/src/content/docs/deploy/configuration.md#apps-and-composio).

Full list and links: [This fork](docs/src/content/docs/get-started/this-fork.md).

### Memory use

These figures come from one Windows machine running this branch. Each is a single reading, not an average.

| What was measured                       | Result                  |
| --------------------------------------- | ----------------------- |
| Release server binary                   | About 24 MB             |
| Server process, idle                    | About 17 MB working set |
| Browser container, idle                 | About 26 MiB            |
| Browser container, one bot browsing     | About 360 MiB           |
| Browser container, each additional bot  | About 307 MiB more      |
| Browser container, after sessions close | About 43 MiB            |

This is not a full benchmark. It does not measure task quality or speed, and it was not compared with upstream. See [Measurements and evaluations](docs/src/content/docs/how-it-works/benchmarks.mdx).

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

<p align="center">One Rust binary, a PostgreSQL data folder and a few Docker containers, all on the machine that runs Nod.</p>

```mermaid
flowchart TB
  you(["You<br/>app · Telegram · WhatsApp"]):::pink

  subgraph machine["Your machine"]
    server["Nod server<br/>Rust binary · trust check<br/>Vault · memory · schedules"]:::pink
    db[("PostgreSQL<br/>chats · memory · usage")]:::muted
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
- **Built with** Rust, PostgreSQL, Alpine Linux 3.21, Docker, and React with TypeScript for the interface.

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
2. At Welcome, choose **Get started**. To use Nod on a server, open the server in a browser instead; see [Host your own server](#host-your-own-server).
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

You need current stable Rust, Node.js 24.21 or newer with pnpm 10.34.5 through Corepack, and Docker.

```sh
git clone https://github.com/amr-ahmed-exe/nod.git
cd nod
pnpm install --frozen-lockfile
pnpm run build
```

`pnpm run build` writes the interface to `dist/web` and the setup screen to `dist/desktop-ui`. The Rust build embeds the generated `nod-rs/web` bundle, so assemble it before building Rust, the same way CI does:

```sh
pnpm run build:rust
```

Or run each step explicitly:

```sh
pnpm run build
pnpm run assemble:rust-web
cargo build --manifest-path nod-rs/Cargo.toml --release
```

The desktop app is `nod-rs/target/release/nod.exe`. The headless server is `nod-rs/target/release/nod`:

```sh
pnpm run build:headless
./nod-rs/target/release/nod --headless --host 127.0.0.1 --port 4310
```

To run the Rust test suite against a disposable PostgreSQL schema (never your normal local database):

```sh
NOD_TEST_DATABASE_URL="postgres://postgres:postgres@127.0.0.1:5432/postgres" cargo test --manifest-path nod-rs/Cargo.toml --locked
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

State lives in five named volumes: `server-data`, `postgres-data`, `workspace-data`, `workspace-tools` and `browser-data`. PostgreSQL runs as a Compose service backed by `postgres-data`. Backups use the `nod-self-host-backup-v2` format:

```sh
sh backup.sh
sh restore.sh
```

Read [Host your own server](docs/src/content/docs/deploy/self-host.mdx) and [Back up and update a server](docs/src/content/docs/deploy/server-operations.md) before exposing it to another machine.

<br />

<a name="where-this-is-verified"></a>

## Where this is verified

These checks ran on the Windows machine that built this tree. Nothing here is a promise about another machine.

| Check                                                       | Result                                                |
| ----------------------------------------------------------- | ----------------------------------------------------- |
| `pnpm run check` (types, lint, emoji, clippy `-D warnings`) | Run before each change                                |
| `cargo test` against a disposable PostgreSQL schema         | Run before each change                                |
| GitHub Actions CI on each pull request                      | Frontend, visual, docs, and Rust on Windows and Linux |
| `pnpm --dir docs build`                                     | Passes with every internal link valid                 |
| Windows end to end                                          | Ready on Windows 11 with an Alpine 3.21 WSL 2 guest   |
| Browser smoke test                                          | Open, approved click, refused secret fill             |
| Linux self-host Compose                                     | Not run; this Windows host has no Docker daemon       |

CI in `.github/workflows` runs once on each pull request. A desktop release reuses that run for the same code instead of testing again, then builds, signs and publishes the release. See [Desktop releases](docs/src/content/docs/contribute/desktop-releases.mdx).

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
<summary><strong>Does it send data to n8n?</strong></summary>
<br />

Not by default, except one thing. Managed app sign-in (Gmail, Outlook and other Composio apps) goes through a connection service that n8n hosts, and through Composio. Set `NOD_COMPOSIO_PROXY_URL` or `COMPOSIO_API_KEY` to use your own. Nod sends no usage analytics, feedback and traces have no default destination, and update checks go to this repository's GitHub releases. See [Your data and privacy](docs/src/content/docs/trust/privacy.md).

</details>

<details>
<summary><strong>Does it need Docker Desktop, Node.js or PostgreSQL?</strong></summary>
<br />

The installed desktop app needs none of them on Windows. It uses WSL 2 and its own Alpine guest, and it starts its own PostgreSQL server in the data folder. Running from source needs Rust, Node.js with pnpm, and Docker to build the workspace and browser images. The self-hosted server needs Docker with Compose v2 on Linux.

</details>

<details>
<summary><strong>Where is my data?</strong></summary>
<br />

In `NOD_DATA_DIR`: the `database` folder for chats, memory and usage, plus the workspace folder and the logs. On Windows the app encrypts a saved Vault value with Windows DPAPI for your account. On Linux, saved values rely on file ownership and permissions, so run the server as a dedicated account, keep the data folder out of Git, and restrict the volume and its backups.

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

Yes. The trust check is a set of fixed rules, and a rule can be wrong, and this is an early preview. That is why it asks before anything you didn't ask for, why a failed or interrupted action is never re-run on its own, and why every action is on record. Read the approvals and keep a backup of the data folder.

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
  <a href="SECURITY.md">Report a security problem</a> · <a href="CONTRIBUTING.md">Contribute</a> · <a href="LICENSE">Apache License 2.0</a> · <a href="NOTICE">Notice</a>
</p>

<p align="center">
  <sub>Nod is by <a href="https://n8n.io">n8n</a> · <a href="LICENSE">Apache License 2.0</a> · <a href="NOTICE">This fork's notice</a><br />Bundled third-party assets keep their own terms: <a href="public/fonts/Inter-OFL.txt">Inter</a>, <a href="public/fonts/GeistMono-OFL.txt">Geist Mono</a> and <a href="public/logos/SOURCES.md">provider logos</a>.</sub>
</p>
