---
title: Troubleshooting
description: Fix common problems with a source install, the desktop app, model and app connections, channels and scheduled tasks.
sidebar:
  order: 5
---

This page lists common problems, why they happen and how to fix them. Headings match the error message where Nod shows one.

If your problem isn't here, [report a bug with a diagnostic report](#report-a-bug-with-a-diagnostic-report).

## Build from source

### Use Node.js 24.21.0 or newer.

The web build needs Node.js 24.21.0 or newer. Install it, then run `pnpm install --frozen-lockfile` again.

### Use Rust 1.85 or newer.

The Rust crate uses the 2024 edition and needs a stable toolchain. Install Rust from [rustup.rs](https://rustup.rs/), then run `cargo --version` and `rustup update stable`.

### pnpm is not found

Enable Corepack with `corepack enable`, then run `pnpm install --frozen-lockfile`. This repository pins pnpm 10.34.5 in `package.json`.

### Docker errors on start

Docker isn't running, or Compose is too old. Start Docker Engine (on Windows, start Docker Desktop or the Docker engine in WSL) and check that `docker compose version` reports v2. The self-hosted stack needs Docker Engine 25 or newer.

### the --chmod option requires BuildKit

Docker cannot build the workspace and browser images when BuildKit is unavailable or disabled. A missing Buildx plugin can cause this error. Docker Desktop includes it. A Linux package without `docker-buildx-plugin` needs it installed separately. [Install Buildx](https://github.com/docker/buildx#installing) and check that `docker buildx version` prints a version.

If `DOCKER_BUILDKIT=0` is set in your environment, remove it or set it to `1`, then build again.

### A saved Vault item can't be opened

On Windows, DPAPI is tied to the Windows account that saved the value. Sign in to that account and retry; another account or computer can't decrypt it.

On a Linux source or self-hosted server, check that the server user owns and can read the PostgreSQL database or the `server-data` volume. If the server doesn't start and says `NOD_VAULT_KEY` is not set or is not the key that sealed the saved secrets, set the original key in `.env` and start again. Nod changed nothing. A key lost for good leaves saved logins, cards, model keys, app grants and channel tokens unreadable: reconnect them. See [Vault](/trust/vault/#how-vault-stores-secrets).

### The port is in use

Another program uses the server's port: `4310` in the self-hosting stack, or `3000` for a headless binary started without `--port`. For the stack, set another `PORT` in its `.env` and [apply the configuration](/deploy/configuration/#apply-configuration-changes). For a direct run, pass `--port` or set `PORT`. Update the browser address and any SSH tunnel to match.

### This host is not permitted.

When `NOD_PUBLIC_URL` is set, Nod answers only at that address. The Docker setup always sets it (by default to `http://localhost:4310`). A request for any other host gets this error. That includes `127.0.0.1`, `localhost` after you set an HTTPS address, and a reverse proxy that changes the `Host` header.

Open Nod at that exact address, and make sure a reverse proxy passes the public `Host` header through unchanged. To use another address, change `NOD_PUBLIC_URL` and [apply the configuration](/deploy/configuration/#apply-configuration-changes). Nod accepts one address at a time.

### Nod doesn't accept the server token

Use `NOD_AUTH_TOKEN` from the server's private `.env`, without surrounding quotes or spaces. After you change the token on the server, recreate the `server` container. The old token stops working. To issue a new one, follow [Rotate access](/deploy/server-operations/#rotate-access).

## Desktop app

### The 3D avatars do not appear

You can type in chat while Nod prepares the 3D avatars in a separate worker. If the browser or the desktop window cannot start WebGL 2 or a worker, uses a software renderer, cannot draw an avatar, or the worker does not respond for 10 seconds, Nod uses the brand mark or the bot's first letter. Nod remembers a failed start for 7 days so a slow graphics driver does not delay the next start. You do not need to restart Nod.

### Windows blocks the first launch

The release is signed by the publisher chosen for the release, but SmartScreen can still warn about a new version. Select **More info → Run anyway** only when the file came from the official Nod releases page.

A managed PC may need approval from your IT team before it runs an unrecognized app.

### Not enough free space to install the runtime

Setup needs room for the private computer's disk and for the files it downloads and unpacks. On Windows, allow at least 20 GB. If the system drive is too full, select **Choose folder** and pick a folder on another drive. Nod keeps the private computer there and tries again. The download and unpacked files still use system-drive space, so if the same message returns, free space there and select **Try again**. Your profile, keys and settings stay where they are.

### Setup fails or stops partway

Retry first. Don't delete the profile, the WSL distribution, the virtual disk or the runtime cache by hand to fix it. If it still fails, [report a bug](#report-a-bug-with-a-diagnostic-report). If the chat can't open, select **Show startup log** on the error screen. Send that log with a screenshot of the error. When a setup command fails, the message includes the last lines of its output.

Nod records an unfinished import. **Try again** removes only that recorded registration and imports the verified archive into a new, empty disk folder. A failed setup keeps its verified download. A completed computer is kept.

If the saved configuration is missing or invalid, setup stops and keeps the existing computer. Restore the configuration from your backup. Without a backup, keep the files and report the failure with the startup log.

If Windows loses the registration or WSL doesn't report the distribution as ready, restart Windows and try again. Conflicting WSL status reads also stop startup without changing files. If the problem continues, keep the files and report it. Don't run `wsl --unregister` on `nod-<id>`; that deletes the private computer's disk.

### The runtime download fails

Nod shows the failed step and its reason. **Try again** resumes a partial download and reuses files that already passed their size and SHA-256 checks.

If GitHub is blocked, download `nod-Runtime-win32-x64.tar.gz` and `runtime-win32-x64.json` from the same release on another computer, put both next to `nod-Setup-x64.exe`, and run the installer again. You can also select **Choose runtime file** and pick the archive. Nod still verifies the archive, its expanded size and every image identity; a file from another release is refused.

Five minutes without data stops the download. A corrupt file is removed so the next attempt starts that file again.

### Windows says WSL is missing

Nod says it could not start WSL 2 when WSL is missing, when Windows has not turned on its virtual machine feature, or when WSL needs an update. The message ends with the error from Windows, in your language.

Select **Install WSL** in Nod, approve the administrator request, restart the PC and open Nod again. This runs the Windows WSL installer with `--no-distribution --web-download`. It does not install a Store distribution. A device policy can block WSL installation. If the Windows error says virtualization is turned off, turn it on in your PC's firmware settings first.

A recognized WSL location conflict, access error or import error keeps its specific cause. These errors do not offer **Install WSL**.

### The private computer is stopped or unavailable

Open Nod. It starts its own WSL distribution. If setup says the computer is stopped, select **Try again**. If WSL itself is stopped, open PowerShell and run:

```powershell title="PowerShell"
wsl --list --verbose
```

A `nod-<id>` entry should exist. Don't start or stop it with another distribution's commands, and don't change your default WSL distribution: Nod addresses its distribution by name. If the entry is missing, reopen Nod and let setup import the runtime again.

### Nod's private computer started, but its container engine would not start

A computer that stopped uncleanly can leave its container engine failed, for example after a power loss or when Windows ended WSL while it was running. While the computer starts, Nod removes the engine's stale process and socket files and starts the engine again up to five times. If the engine still does not answer, setup stops with `NOD_COMPUTER_DOCKER_UNAVAILABLE` and shows the engine's last log line. Select **Try again** first.

If the same error returns, the computer's disk may be damaged. Select **Show startup log**, then [report a bug](#report-a-bug-with-a-diagnostic-report) and paste the lines around the error into your description. To set up a new private computer, select **Reset private computer…** and confirm. This permanently deletes your workspace files, the tools Nod installed there and the browser profiles in Nod's browser, including the sites you signed in to. Your conversations, memory, settings and connected apps stay, because Nod keeps them outside the private computer.

### Windows keeps offering the same update

Choose **Turn Off Nod** in the tray menu, then download and run the newest installer over the existing app. Don't uninstall or delete your data first. If Windows blocks the installer, check the publisher and the file's signature before allowing it.

## Server

### A request is rejected as too large or too slow

Nod reads a request body only up to a fixed size: 1 MiB for ordinary requests, 4 MiB for feedback and 16 MiB for uploads. A larger body gets HTTP 413 with the limit for that route. A body that keeps arriving but takes longer than five minutes gets HTTP 408, and one that breaks off gets HTTP 400 with the network error. JSON, text, script and SVG replies and the web app's files are compressed with gzip when the client accepts it. The web app's startup files are sent as Brotli copies made at build time when the client accepts Brotli. A proxy in front of Nod must not strip `Accept-Encoding`. The live event stream and replies that carry a file download are never compressed or buffered.

### The server container is unhealthy

Check the four services and their logs:

```sh title="Server"
docker compose --file compose.yaml --env-file .env ps
docker compose --file compose.yaml --env-file .env logs --tail=100 server runtime browser workspace
```

The server needs `runtime`, `browser` and `workspace` healthy or running. `runtime` is the restricted Docker proxy. If it is missing, the server cannot reach either container.

### The server can't reach its private computer

The container names in `.env` must match the Compose project. Use the generated `.env`; don't rename `COMPOSE_PROJECT_NAME` after the first start. If you moved the installation, start it with the same project name and volumes. The server reports a refused Docker operation when the proxy does not allow a container, rather than retrying it.

### The server data volume is not writable

The server runs as an unprivileged user and writes profiles, logs and workspace files to `/var/lib/nod` and its documents to PostgreSQL. Keep the `server-data`, `workspace-data` and `postgres-data` volumes from this stack. Don't replace them with a host folder owned by another user. If you restored a copy by hand, preserve ownership and permissions.

### The database or a saved credential is missing

The PostgreSQL database is in `postgres-data`; saved Vault values are inside it. Restore that volume with the same owner and permissions it had. On Linux the values are not re-encrypted with a separate key, so a database copy is as sensitive as the live server.

There's no tested downgrade. Keep the source revision with the data and [back up both](/deploy/server-operations/#back-up) before updating.

### The desktop app says its database could not start

On Windows, Nod shows a message with the reason when its database can't start. If it says database files are missing from the installation, security software may have quarantined them; restore them or run the installer again. If it says Windows could not load a required library (0xC0000135), install the latest Microsoft Visual C++ Redistributable (x64) or run the installer again. The installer stops when its database files did not install completely.

### A backup or restore command fails

Backups use the v2 format and copy four volumes: `server-data`, `workspace-data`, `workspace-tools` and `browser-data`. The restore command needs the recorded `source-commit`, a fresh checkout with no `.env`, and a Compose project name with no existing containers or volumes. A v1 backup with `postgres.dump` is not supported. See [Back up and update a server](/deploy/server-operations/).

## Models and apps

## Models and apps

### An app connection fails

Return to **Apps** and select **Connect** again. Keep the sign-in page and any window it opens until authorization finishes. A copied, expired or already used link cannot finish a connection. If the system's encrypted storage is locked, unlock it and restart Nod.

If the connection service refuses the request, the sign-in page names its reason and HTTP status, such as `public_budget_exceeded` and `HTTP 429`. If the connection service is unavailable or reports a limit, try again later. If the problem persists, [report a bug with a diagnostic report](/deploy/troubleshooting/#report-a-bug-with-a-diagnostic-report).

A sign-in link expires after 10 minutes. The diagnostic report then records the step where the sign-in stopped: opening the sign-in page, starting the sign-in, pairing the browser with the connection service, or signing in and approving access in the app. On a server you host, the last two are recorded as one step. A sign-in that expires while Nod is running, or returns after its link expired, is recorded once as a timeout.

### An app tool or file upload fails with HTTP 403

If an app tool or file upload error shows `HTTP 403` and a UTC time, [report a bug with a diagnostic report](/deploy/troubleshooting/#report-a-bug-with-a-diagnostic-report). Include that time and any Cloudflare Ray ID in your feedback text. The displayed `0x` is a formatting prefix; support removes it before searching Cloudflare.

### An app tool isn't offered or fails with HTTP 404

Nod checks an action name it hasn't looked up against the connection service's list before it asks you anything or sends a request. If the service doesn't list that name, Nod refuses the call and says the action isn't offered. Nothing reaches the app. This happens when Nod calls an action without searching the app's tools first. Ask Nod to search the app's tools for the exact action and try again.

If the check itself can't run, the call goes ahead, and the service may answer an unknown action with `HTTP 404`. If an action Nod found by searching still returns `HTTP 404`, [report a bug with a diagnostic report](/deploy/troubleshooting/#report-a-bug-with-a-diagnostic-report).

### The connection service refused this request

When the connection service refuses a file for an app, the error shows its HTTP status, and its reason when Nod recognizes it. For example: `The connection service refused this request: file_verification_failed. HTTP 502.` The app action doesn't run, so nothing reaches the recipient.

- For `file_too_large` or `invalid_file_data`, send a smaller or different file.
- For `tool_account_mismatch`, pick the account that belongs to that app.
- For other reasons, try again later.

If it keeps failing, [report a bug with a diagnostic report](/deploy/troubleshooting/#report-a-bug-with-a-diagnostic-report).

### App sign-in opens an unreachable address on a remote server

Update the server to a version with [remote app sign-in](/deploy/self-host/#connect-apps-on-the-server). Set `NOD_PUBLIC_URL` to the exact address you open Nod at, then [apply the configuration](/deploy/configuration/#apply-configuration-changes).

For HTTPS, use your public origin, such as `https://nod.example.com`. For an SSH tunnel, keep the tunnel open and use its local Nod address, such as `http://localhost:4310`. App sign-in uses that same port.

Start a fresh connection from **Apps**. Keep its first page open and select **Continue to sign in**. Allow popups for Nod if no sign-in window opens. A page opened before a server restart or URL change cannot complete the connection.

## Channels

### WhatsApp Cloud API needs a public HTTPS callback

Meta's WhatsApp Cloud API delivers messages to a public HTTPS address. A local desktop assistant has no public callback, and the desktop app doesn't relay webhooks. Expose only the `/api/webhooks/whatsapp` route if you need that mode.

Telegram doesn't need one. Nod polls Telegram for messages.

### This Telegram bot already uses a webhook

The bot was set up with a webhook elsewhere. Remove that webhook, or make a new bot, then connect again. Telegram setup in Nod always uses polling.

## Tasks and actions

### A scheduled task didn't run

For a local desktop assistant, scheduled tasks run only while Nod is open and your computer is awake. Closing the window keeps Nod running in the notification area, but **Turn Off Nod** in the tray menu stops it. **Open at login** is on after setup; keep it on in **Settings → General** if you rely on schedules. After a restart or power cut, Nod starts only once you sign in to your computer. For a self-hosted server, check that the server is running.

A run that starts while the computer has no internet connection, such as right after it wakes, fails with "Nod couldn't reach Anthropic because this computer had no internet connection", naming your model provider, with the code (such as `ENOTFOUND`) beside it. The chat shows when the run was due, which runs were skipped and when Nod tried. OpenAI-compatible and Azure OpenAI connections keep their usual error, because their address may be wrong, and so do providers that report no network code, such as Google. Nod doesn't run it again on its own; select **Run now** once you're online, or wait for the next run. To keep schedules running while your computer sleeps, [run Nod on a server](/deploy/self-host/).

### An action shows as uncertain

An action Nod started failed or was interrupted, so Nod can't tell whether it ran. Nod never runs it again on its own. For a browser step or local file write, **Usage** keeps the uncertain result.

```mermaid
stateDiagram-v2
  direction LR
  [*] --> Running: approved
  Running --> Done: result known
  Running --> Uncertain: failed or interrupted
  Uncertain --> Checked: Nod checks the result
```

Ask Nod to check the result in the app or website before you try again. See [One use, one result](/trust/outcomes/).

## Get help

### Report a bug with a diagnostic report

Feedback has no default recipient in this build. **Report bug** sends a report only when the operator has set `NOD_FEEDBACK_URL` and `NOD_FEEDBACK_RECEIPT_URL_PREFIX`; otherwise the dialog says feedback isn't configured and nothing leaves your computer. To report a problem to the maintainers, open a GitHub issue. When a collector is configured, select **Report bug** in the chat. When something in Nod itself fails, Nod also drafts a bug report in chat that you send with **Send report**. See [Report a bug](/use/chat/#report-a-bug). In the desktop app, **Report bug…** is also in the tray menu. The dialog names the recipient before you send.

If the workspace crashes, use **Report bug** on the error screen before **Reload Nod** to include the captured error.

In the desktop app, if Nod's background service or its window stops, Nod shows its error screen. Select **Report bug** there. A separate report form opens without restarting the failed service. The tray **Report bug…** entry opens the same form while startup has failed.

Describe the failure, then select **Review**. The startup report contains only fixed startup states and steps, error classes and codes, exit codes, versions, counts and event ages. Nod omits startup prose, log text, paths, URLs, account details and message content. It keeps up to 100 technical events and 48 KB in memory. It does not read a log file or earlier disk history for the report. Unknown fields are omitted. The report reads error codes only from structured fields. The Windows runtime puts WSL error codes in a separate field. The report keeps the step that failed, the exit code, and values shaped like error codes or class names, such as `ENOSPC`, `NOD_WSL_REQUIRED`, `ERROR_FILE_EXISTS` or `TimeoutError`. It drops values with spaces, lowercase text, paths or other characters. A runtime command that runs out of time is marked as a timeout. Your description stays exactly as you wrote it. Review the exact attachment, then select **Send report**. You can untick **Include startup report** to send only your description. Keep the form open until you send it; the startup form does not save an unsent draft.

If the send result is unknown, select **Check status** while the startup form is open. An unknown or rejected result shows the collector's HTTP status when it is available. The code alone does not confirm delivery. If Nod restarts into the startup error screen, reopen **Report bug** to check the saved submission instead of sending it again. **Show startup log** still opens the local log when you need it.

If the description was sent without its diagnostic report, select **Send the report again** to add the same reviewed attachment to the same report. This option needs the original bytes, which the helper keeps for up to one hour. After a restart, those bytes are gone. Check the saved status or start a new report; Nod does not rebuild an attachment under the old submission reference.

If Nod cannot read the saved submission status, select **Retry saved status**. Nod keeps sending blocked while that status is unknown. For a corrupt regular file, **Start a new report** warns that the previous report may already have been sent and a new one can be a duplicate. Nod first saves the original bytes in a local `startup-feedback-recovered-*.bin` file. If it cannot preserve them, sending stays blocked. After recovery, review the new report and select **Send report** yourself.

Choose a feedback category and describe what happened. Include what you expected, what actually happened, and the steps that trigger the problem. **Include diagnostic report** starts selected for every category until you change it. Nod remembers your choice for your account on this device after sending or discarding a draft.

Select **Review** to inspect the exact attachment, or untick the checkbox to omit it. The report masks known secrets and recognized personal details, but can miss information. If preparation fails, select **Continue without report**. Your Nod runtime prepares the report from recent messages, logs, and app activity. Only **Send feedback** sends it to the configured feedback recipient.

A new desktop draft includes a screenshot when capture is available. Private screens, embedded browsers, open dialogs, and unsent text or files prevent capture. Review, annotate, or remove the screenshot before sending. Check your feedback text and attachments for personal information. Never add API keys, passwords, or your settings file.

To report a bug, use the [bug report form](https://github.com/amr-ahmed-exe/nod/issues/new/choose). Report a vulnerability privately, as the [security policy](https://github.com/amr-ahmed-exe/nod/blob/main/SECURITY.md) describes.

### Report contents and limits

The `nod-feedback-report-v3` JSON attachment connects the steps before a failure with the affected chat, agent work, app usage, and connections. It helps with support, debugging, and product improvement. It combines technical metadata with recent content after best-effort redaction.

| Section                 | What it shows                                                                                                                                                                                          |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Runtime                 | App version, release, platform, known model provider, model family, selected model ID, reasoning effort, model routes, and the trust check mode.                                                       |
| System                  | The report time, time zone, operating system, CPU count, memory, Nod version, WSL and Alpine versions, runtime uptime, container state, and PostgreSQL database size.                                  |
| Settings                | Locale, time zone, quiet hours, whether automatic preparation, local files, a notification rule or rules are set, spending limits, and each chat app's mode and link state. Rule text isn't included.  |
| Chat                    | Recent user and assistant message text, roles, character and attachment counts, and reply metadata.                                                                                                    |
| Turns and agent work    | Request source, channel, outcome, waiting state, queue and run duration, tool category, parent-child relationships, and whether a background check stopped at screening (its outcome shows the rest).  |
| Model usage             | Request outcomes, duration, token counts, recorded cost and estimates, model IDs, known model categories and operations, and a 24-hour summary by model and operation.                                 |
| Tasks and schedules     | State, progress counts, enabled state, overdue work, and recent run and failure counts.                                                                                                                |
| Connections             | Managed app, browser, direct connection, and model connection state, plus reconnect and event-delivery health.                                                                                         |
| Channels                | Receiving and delivery states, with a permitted failure reason.                                                                                                                                        |
| Runtime logs            | Recent tool inputs and results, and connection activity.                                                                                                                                               |
| Failures                | Application and background failures with error class, message, stack with source file names, status, exit code and process output. A repeated failure appears once with a count.                       |
| Startup log             | Desktop startup, runtime preparation and update steps: versions, update check, download, install and restart results, and exit codes.                                                                  |
| App activity and errors | Recent screen categories, API failure categories and status codes, UI errors, failed requests with the server's reason, live update disconnects, and captured app error messages and stacks.           |
| App window              | Whether the window was online and visible, the live update connection state, the age of the last update, saved and displayed message counts, window size, locale, and clock difference to the runtime. |

Database activity covers the latest 24 hours for your account across its conversations and background work. Each database section includes at most 200 entries, or 400 for agent execution events. Connection and schedule sections show current state. Report-local labels preserve execution relationships without exporting their original IDs. Activity uses relative ages and durations. The report carries one absolute time: when it was prepared.

The runtime journal uses three rotating files of at most 1 MiB each in Nod's private data folder. Data is redacted before it is written and again when it is exported. Failures have their own journal with the same limits, so tool activity can't push them out. Reports include up to 200 runtime log entries from the latest 24 hours. Identical failures are merged into one entry with a count and the age of the first one, and a report includes up to 150 merged failures. A failure that repeats within 10 minutes is counted and written with the next one, so its count can lag by that long. A tool result longer than 6,000 characters keeps its start and end. An entry larger than 64 KiB is replaced with an omission marker. Expired records are removed on startup, report preparation, subsequent journal writes, and a one-minute cleanup timer. Files can remain while Nod is stopped. Dropped entries and unavailable journal data are identified in the report.

The separate app activity buffer holds up to 100 recent entries for 30 minutes in the current runtime and app window. The app window also keeps up to 10 recent error messages and stacks for 30 minutes. These buffers don't depend on usage analytics being enabled. Closing the app window or restarting the runtime clears that source's buffer. Dropped or expired activity entries aren't marked. Activity categories contain no raw request URLs or response bodies. App error messages and stacks reach the runtime for redaction when a report is prepared and aren't written to its journal. After an account change, error capture pauses until the app window reloads, and the report marks that source unavailable.

The redactor omits individual strings longer than 32,000 characters before scanning them. Database reads separately omit message and error text larger than 64 KiB. When content is included, absent message text and turn errors have no field; a content-limit marker means a stored value exceeded that read limit. App error messages and stacks each have an 8,192-character capture limit. Structured values also have depth, entry-count, and size limits. These limits can remove details from long messages and tool results.

The report includes a coverage record for each database section and the runtime journal: collection status, entry count, and omitted-entry indicators. These markers do not count entries dropped or expired from the app activity and error buffers. The final attachment is capped at 512 KiB. Older entries are removed if needed, and their sections mark that truncation. Failures, the startup log and settings are removed last. An empty or incomplete section doesn't prove that no problem occurred.

A model ID is included only when every word in it is a known public model, vendor or variant name. Any other ID is left out, and the model family stays. A stack frame keeps its file only when the file is inside Nod's own source folders or a dependency. Every other file path is masked, including paths on removable drives. A web address with a scheme, such as `https://`, `wss://`, `ftp://` or `file://`, is masked in full, including its query and fragment. An address without a scheme is masked in full, with its port, path, query and fragment, when Nod recognizes its domain. Encoded text that contains such a link is masked before decoded spaces, tabs or line breaks can split it. Phone numbers written without a country code are recognized by the region of your locale, or of your time zone when no locale is set.

The desktop app writes the startup log to `logs/startup.log` in its profile folder. When the file passes 64 KiB, the app keeps its newest half before the next entry. Reports read the final 48 KB and include up to its last 200 lines after redaction. The section is marked when older lines were left out.

The report excludes credential fields, screenshots, binary data, system prompts, model thinking, the computer name, and account names. Text returned by a file, browser, or app tool can be included after redaction. Redaction can miss personal details, so review the complete attachment and leave it out if needed. A report also cannot recover details outside its time or size limits.

The report setting does not enable [usage analytics or conversation traces](/trust/privacy/).

## Related resources

- [Configuration reference](/deploy/configuration/)
- [Desktop app internals](/deploy/desktop-app/)
- [Install from source](/get-started/install-from-source/)
- [Install the desktop app](/get-started/install-desktop/)
