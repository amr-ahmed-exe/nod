---
title: Configuration reference
description: Configure a Nod server through environment variables, including access, models, channels, storage, and diagnostics.
sidebar:
  order: 1
---

Configure a source install or self-hosted server through environment variables. This page lists supported settings, defaults, and precedence.

## How settings work

- A source install reads `.env` in the repository folder. Git ignores it. Create it from `.env.example` and keep it readable only by you.
- The [self-hosting stack](/deploy/self-host/) has its own `.env` in `deployment/self-host/`. Keep it private and include it in your backup.
- For a direct source install, a variable set in your shell wins over the same variable in the repository `.env`.
- For the self-hosting stack, put application settings in its private `.env`. Compose passes this file to the server through `env_file`; no edits to `compose.yaml` are needed. It does not forward arbitrary variables from your host shell. Keep `NOD_AUTH_TOKEN` and the reserved `NOD_VAULT_KEY` value in `.env` and unset shell overrides before setup or Compose.
- Nod reads settings when it starts. After editing `.env`, [apply the configuration changes](#apply-configuration-changes).
- Most things don't need a variable. You connect models, apps and channels in the app, and Nod saves them encrypted.
- The desktop app doesn't read `.env`. When connected to a server, it uses that server's configuration. Its server address and token are client settings.

```mermaid
flowchart LR
  shell["Direct source:<br/>shell variables"]:::accent -- take precedence over --> file[Repository .env]
  file --> server[Nod server<br/>reads at start]
  compose[Self-host stack .env] --> server
  app[Settings in the app] --> db[(Encrypted<br/>in the database)]
  db --> server
```

## Apply configuration changes

For a Docker installation, run this from the folder containing its `.env` and `compose.yaml`:

```sh title="Terminal"
docker compose up -d --wait
```

If you use the bundled HTTPS proxy, run `docker compose --profile https up -d --wait` instead. Compose recreates containers whose configuration changed and preserves their data volumes. `docker compose restart` keeps the old environment values.

For a direct source install, stop and start the Nod process. The desktop app does not read `.env`; it uses the configuration of the server it connects to.

## Server and data

| Variable                  | What it does                                                                                                                                                                                                                    | Default                                             |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------- |
| `PORT`                    | The local port for the app and API.                                                                                                                                                                                             | `4310`                                              |
| `NOD_HOST`                | The address the server listens on. Use `0.0.0.0` inside the self-hosting container. A non-loopback address requires `NOD_AUTH_TOKEN`.                                                                                           | `127.0.0.1`                                         |
| `NOD_AUTH_TOKEN`          | The access token for the web and desktop clients: at least 43 letters, digits, `_`, or `-`. Required for a remote bind or public URL. Never printed in startup logs.                                                            | Unset; local installs generate a private access key |
| `NOD_DATA_DIR`            | The folder for local data: profiles, workspace files, logs and uploaded files.                                                                                                                                                  | OS app data folder                                  |
| `DATABASE_URL`            | PostgreSQL connection string for the document store. Required for a headless server. The Windows app starts its own local database when this is unset. Every chat, task, schedule, memory note and Vault entry is stored there. | None; a headless server refuses to start without it |
| `NOD_PUBLIC_URL`          | The exact origin you open Nod at. Remote origins require HTTPS and `NOD_AUTH_TOKEN`. No path, query, fragment, or user credentials. Loopback origins can use HTTP.                                                              | `http://localhost:<PORT>`                           |
| `NOD_PRIVACY_NOTICE_FILE` | A Markdown privacy notice served at `/privacy`.                                                                                                                                                                                 | No notice                                           |

App sign-in pages and callbacks use `NOD_PUBLIC_URL`, including through an SSH tunnel. See [Connect apps on the server](/deploy/self-host/#connect-apps-on-the-server). You can write `NOD_PUBLIC_URL` with or without the default port (`:443` for HTTPS, `:80` for HTTP). Nod uses the form without it. If Nod shows [This host is not permitted.](/deploy/troubleshooting/#this-host-is-not-permitted), the request's `Host` header does not match the configured host. Check the browser address and make sure your reverse proxy preserves the public `Host` header.

The access token grants full access to this server's assistant. `setup.sh` generates it from 32 cryptographically random bytes. For manual setup, use `openssl rand -hex 32`; a long word or repeated character is not a secure token. Keep it separate from `NOD_VAULT_KEY`.

Omit `NOD_AUTH_TOKEN` and `NOD_PUBLIC_URL` from a local source configuration when you don't set them. An explicitly empty value is invalid. The Docker setup fills both in.

Changing `NOD_AUTH_TOKEN` and [applying the configuration](#apply-configuration-changes) revokes the previous token. Reconnect your web and desktop clients with the new token. See [Rotate access](/deploy/server-operations/#rotate-access).

For a remote server, set both values before starting:

```sh title=".env"
NOD_PUBLIC_URL=https://nod.example.com
NOD_AUTH_TOKEN=<your-generated-token>
```

Use the [self-hosting guide](/deploy/self-host/) to configure HTTPS and private backing services. Setting a public URL alone does not create a proxy or a certificate.

## Models

You connect models in **Models**, not through environment variables. Nod saves each key encrypted in its database. See [Models](/connect/models/). The server reads no provider key from `.env`.

| Variable                    | What it does                                                                                                                                                 | Default  |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------- |
| `NOD_MODEL_SILENCE_SECONDS` | Seconds a model stream may send nothing before it is stopped, from 1 to 3600. The default is 600, or 1800 for a model on this computer or a private network. | `600`    |
| `NOD_CLAUDE_PATH`           | The full path of the `claude` program, when Nod can't find your [Claude Code](/connect/models/) installation on its own.                                     | Searched |

## Apps and Composio

Nod routes Composio connections through n8n's connection service by default, because managed app sign-in needs a service that holds the Composio project. Set `NOD_COMPOSIO_PROXY_URL` to use your own, or set `COMPOSIO_API_KEY` to call Composio directly. Users connect each app directly from onboarding or **Apps**.

| Variable                 | What it does                                                                                      | Default                      |
| ------------------------ | ------------------------------------------------------------------------------------------------- | ---------------------------- |
| `NOD_COMPOSIO_PROXY_URL` | Selects a trusted connection service for source/server installs and isolated desktop development. | `https://composio.n8n.cloud` |
| `COMPOSIO_API_KEY`       | Calls Composio directly with your own project key, without a connection service.                  | Unset                        |

Use an HTTPS origin without a path, query, fragment or user credentials. HTTP is allowed only for `localhost`, `127.0.0.1` or `[::1]` during local development. `composio.n8n.cloud` is a service hosted by n8n and is the only n8n-hosted service this build contacts by default, and only when you connect or use a managed app. Set `COMPOSIO_API_KEY` to call Composio with your own project instead.

The service operator configures the Composio project and app authorization settings. Those credentials never enter Nod's client configuration. Notion, Linear and n8n connect through their own MCP servers. See [Apps](/connect/apps/).

## Vault

| Variable        | What it does                                                                                                 | Default                   |
| --------------- | ------------------------------------------------------------------------------------------------------------ | ------------------------- |
| `NOD_VAULT_KEY` | Reserved for a future Vault key. The self-hosting stack generates one, but this Rust build does not read it. | Unset for source installs |

The Windows app protects saved values with Windows DPAPI before they are written to the PostgreSQL database. A Linux desktop or headless server has no OS key store in this build: saved values are stored as-is and rely on the PostgreSQL role, network exposure, volume permissions and database backups. Run the server as a dedicated account and restrict the database and its backups. `NOD_VAULT_KEY` is reserved and is not read by this Rust build.

Windows DPAPI cannot be moved to another Windows account by copying the database, so keep the profile with its data. A Linux backup includes the saved values in plaintext inside the database dump; protect the backup as carefully as the server.

:::danger[Back up the database]
On Windows, saved credentials can't be read on another Windows account. On Linux they sit in the database in plain form. Keep backups somewhere safe, outside the repository.
:::

## Channels

Connect Telegram and WhatsApp in **Channels**. Nod saves their settings encrypted. The server reads no channel setting from `.env`. See [Telegram and WhatsApp](/use/channels/).

## Analytics and feedback

This build sends no usage analytics and reads no analytics variable. Conversation traces stay in the local database and need `NOD_DEVTOOLS`. See [Analytics](/deploy/analytics/).

Feedback has no default collector. Until you set `NOD_FEEDBACK_URL` and `NOD_FEEDBACK_RECEIPT_URL_PREFIX`, Nod reports feedback as not configured and sends nothing. The dialog names the configured recipient before a report goes.

| Variable                          | What it does                                                                                                               | Default  |
| --------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | -------- |
| `NOD_FEEDBACK_ENABLED`            | `false` disables feedback submissions and status checks, whatever else is set.                                             | Enabled  |
| `NOD_FEEDBACK_URL`                | The HTTPS address of your feedback collector.                                                                              | Unset    |
| `NOD_FEEDBACK_RECEIPT_URL_PREFIX` | Required with a collector. An HTTPS issue collection URL ending in `/`; receipts must belong to that origin and path.      | Unset    |
| `NOD_FEEDBACK_TOKEN`              | Server-only token sent as `x-nod-feedback-token` to the collector. It never goes to the browser or the sandbox.            | Empty    |
| `NOD_APP_VERSION`                 | Release `x.y.z` or lowercase hex source revision (7 to 64 characters) shown in feedback reports. Other values are omitted. | Detected |
| `NOD_DEVTOOLS`                    | Any value turns on developer tools, including local conversation traces.                                                   | Off      |

For an operator-owned collector, set `NOD_FEEDBACK_URL=https://feedback.example.com/intake` and `NOD_FEEDBACK_RECEIPT_URL_PREFIX=https://issues.example.com/projects/nod/issues/`. A submitted receipt can then link to `https://issues.example.com/projects/nod/issues/123`, but not another project or origin. Receipt URLs cannot contain credentials, queries, fragments or encoded path separators. The collector uses Nod's existing feedback envelope and receipt contract; setting an endpoint alone does not create a compatible service. These settings do not disable model, app or update traffic.

## Updates and schedules

| Variable                    | What it does                                                                                                 | Default                 |
| --------------------------- | ------------------------------------------------------------------------------------------------------------ | ----------------------- |
| `NOD_UPDATE_REPO`           | The GitHub repository whose latest release the desktop updater reads.                                        | `amr-ahmed-exe/nod`     |
| `NOD_UPDATE_URL`            | Overrides the release feed address. HTTPS, or loopback HTTP for tests.                                       | The GitHub releases API |
| `NOD_DISABLE_AUTO_UPDATE`   | Any value turns off the background update checks.                                                            | Checks run              |
| `NOD_SCHEDULE_TICK_SECONDS` | How often the schedule runner looks for due schedules, from 5 to 300.                                        | `20`                    |
| `NOD_SCHEDULE_LATE_SECONDS` | How late a run may start before its notes mention the delay and the skipped earlier times, from 60 to 21600. | `600`                   |
| `DATABASE_POOL_MAX`         | The largest PostgreSQL connection pool, up to 64.                                                            | `12`                    |

## Computers

| Variable              | What it does                            | Default         |
| --------------------- | --------------------------------------- | --------------- |
| `WORKSPACE_CONTAINER` | The Docker container for the workspace. | `nod-workspace` |
| `BROWSER_CONTAINER`   | The Docker container for the browser.   | `nod-browser`   |

The self-hosting stack sets these names to `nod-workspace-<project>` and `nod-browser-<project>`, using `COMPOSE_PROJECT_NAME` for `<project>`. It gives the server a restricted Docker connection; the workspace and browser receive no Docker socket or provider keys.

## Local speech

In **Settings → Voice & audio**, choose **Free voices**, then **Set up → Download voices**, or enable local speech from chat. Nod downloads pinned `openai/whisper-base` model weights into its data directory and runs on-device speech-to-text in memory inside the runtime host, with no provider keys or connected account credentials sent out. With **Assistant voice** on **Automatic**, Nod uses the configured voice service and chooses a matching voice when available. Downloading the on-device speech model alone doesn't change a saved voice choice; explicitly choosing **Free voices** selects on-device speech once the download finishes. If you connect to a remote Nod server, inference runs on that server.

The default voice uses OpenRouter, then OpenAI, then ElevenLabs, then local speech, depending on which connection is available. Selecting a local voice explicitly uses local speech for both transcription and replies. Nod does not change providers automatically after a failed paid request.

Local audio has a five-minute limit. A short passage can also exceed a local voice's pronunciation limit, especially with numbers or an unsupported language. Nod reports that limit separately. Try shorter text or choose a voice service that supports the language, such as Russian, that you need.

## Docker stack settings

These values belong in `deployment/self-host/.env` and control Compose. They are separate from the application settings above.

| Variable               | What it does                                                                                                                             | Default                                                |
| ---------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| `COMPOSE_PROJECT_NAME` | Names this installation's containers and volumes. Changing it selects different data; use the restore procedure to move an installation. | Generated once by `setup.sh`; existing values are kept |
| `NOD_BIND_ADDRESS`     | Host interface for the backend port. Keep loopback when using Caddy or another local proxy.                                              | `127.0.0.1`                                            |
| `NOD_IMAGE_TAG`        | Tag assigned to the images built from your checked-out source. It does not download a published release.                                 | `local`                                                |
| `NOD_SERVER_MEMORY`    | Server container's memory limit.                                                                                                         | `256m`                                                 |
| `NOD_BROWSER_MEMORY`   | Browser container's memory limit.                                                                                                        | `1g`                                                   |
| `NOD_WORKSPACE_MEMORY` | Workspace container's memory limit.                                                                                                      | `1g`                                                   |

Compose sets `NOD_SERVER`, `NOD_HOST`, `PORT`, `NOD_DATA_DIR`, `DATABASE_URL`, `NOD_PUBLIC_URL`, `NOD_AUTH_TOKEN`, `NOD_VAULT_KEY`, `WORKSPACE_CONTAINER`, `BROWSER_CONTAINER`, `DOCKER_HOST`, `DOCKER_CONFIG` and `NODE_ENV` for its internal layout. These values override `.env` in the stack. Store data in the supplied volumes rather than changing container paths.

Back up and restore the whole stack with `sh backup.sh` and `sh restore.sh`. The server keeps profiles and workspace files in the named volumes and its documents in a PostgreSQL volume; `backup.sh` dumps the database before copying the files.

## Advanced source installs

The packaged server supplies these values. Change them only when you run a custom source layout.

| Variable       | What it does                                                                  | Default                  |
| -------------- | ----------------------------------------------------------------------------- | ------------------------ |
| `NOD_WEB_ROOT` | Directory containing the built web app. Development override.                 | Embedded `nod-rs/web`    |
| `NODE_ENV`     | Use `production` for a persistent server. Also controls development behavior. | Set by the start command |

Variables beginning `NOD_DESKTOP_` and `NOD_TEST_` are internal runtime and test settings. Do not use them to configure a self-hosted server.

## Related resources

- [Host your own server](/deploy/self-host/)
- [Back up and update a server](/deploy/server-operations/)
- [Install from source](/get-started/install-from-source/)
- [Desktop app internals](/deploy/desktop-app/)
- [Troubleshooting](/deploy/troubleshooting/)
