---
title: Back up and update a server
description: Back up a self-hosted Nod server, restore into a fresh installation, update it, and rotate its access token.
sidebar:
  order: 5
---

Keep your server configuration and data together, and make a backup before updating Nod.

Run the commands below from `nod/deployment/self-host` source checkout. If you use the HTTPS profile, include `--profile https` in Compose start, stop, and status commands.

## Check and stop the server

```sh title="Terminal"
docker compose ps
docker compose logs --tail 100 server
```

To stop the stack without deleting data:

```sh title="Terminal"
docker compose stop
```

Start it again with `docker compose up -d --wait`. Don't use `docker compose down --volumes` or delete the installation's volumes unless you intend to remove its data.

## Back up

Wait for active work to finish. Keep your configuration in `.env`, remove shell overrides, and [apply configuration changes](/deploy/configuration/#how-settings-work) before making a backup. Backup and restore refuse `NOD_ENV_FILE` overrides in either the shell or saved configuration; they preserve the installation's `.env` only.

Choose a new backup directory whose parent already exists:

```sh title="Terminal"
sh backup.sh /absolute/path/to/nod-backup-2026-10-23
```

The command stops the server, browser, and workspace while it copies data. It resumes only the services that were running beforehand, including if the backup fails.

| Backup item              | What it preserves                                                                 |
| ------------------------ | --------------------------------------------------------------------------------- |
| `.env`                   | Server access token and your environment settings.                                |
| `postgres.dump`          | PostgreSQL dump: chats, tasks, schedules, memory, Vault values, traces and usage. |
| `server-data.tar.gz`     | Profiles, server state, logs and local profile data.                              |
| `workspace-data.tar.gz`  | Files created in Nod's workspace.                                                 |
| `workspace-tools.tar.gz` | Installed workspace tools and their files.                                        |
| `browser-data.tar.gz`    | Browser profiles and saved browser state.                                         |
| `source-commit`          | The source checkout revision to restore before starting Nod.                      |
| `complete`               | The marker required by the restore command.                                       |

The destination must not exist. The command creates private files.

:::danger[The backup contains secrets]
Store it encrypted and restrict who can read it. On Linux the database holds saved Vault values sealed with `NOD_VAULT_KEY`, and the backup copies `.env`, which holds that key, so anyone who can read the backup can read them. On Windows the values are tied to the Windows account through DPAPI. Take a backup before the first start with a key: backups from before it still hold the plain values.
:::

Copy the backup off the server. TLS certificates are not included; Caddy obtains new certificates when a restored HTTPS installation starts.

## Restore into a fresh installation

Keep the original installation until you have checked the restore. The restore command refuses an existing `.env`, project containers, or project volumes.

1. Clone Nod into a new folder and check out the commit in the backup's `source-commit`. Don't run setup yet.

   ```sh title="Terminal"
   git clone https://github.com/amr-ahmed-exe/nod.git nod-restored
   cd nod-restored
   git checkout <commit-from-source-commit>
   cd deployment/self-host
   ```

2. Restore under a new Compose project name. Don't run `setup.sh` first: the backup supplies the original keys.

   ```sh title="Terminal"
   sh restore.sh /absolute/path/to/nod-backup-2026-10-23 nod-restored
   ```

3. Review the restored `.env`. Set the new public address if it changed. If the original server still runs on this machine, select another `PORT`.
4. Stop the original server before starting the restored one. Two copies can run the same schedules or receive messages for the same bot.
5. Start the restored installation:

   ```sh title="Terminal"
   docker compose up -d --build --wait
   ```

   For a public address, use `docker compose --profile https up -d --build --wait` instead.

The restore command restores file ownership and the original environment file. It leaves the assistant stopped until you start it.

If configuration validation fails before data is restored, the command removes the newly created `.env` so you can correct the backup configuration and retry. A failure after restoration starts keeps the new project for inspection.

Open Nod with the saved token. Check conversation history, workspace files, model settings, and channel status. Check saved Vault records in the Vault window without sending a value to chat. Review schedules before leaving the server running.

A restore returns data to the backup's point in time. It does not undo messages or actions that happened afterwards.

## Update a source installation

1. Read the release notes and create a backup.
2. Stop the stack.
3. Check out the release tag or commit you want to run, then rebuild and start it.

   ```sh title="Terminal"
   docker compose stop
   git fetch origin --tags
   git checkout <release-tag-or-commit>
   docker compose up -d --build --wait
   ```

4. Open Nod, confirm its history and files, and check channel status.

An update from 0.4.9 to 0.5.0 adds a `scripts` container. `compose.yaml`, `docker-proxy.mjs` and the `browser_run_sandbox.js` file they mount change together, and the images must be rebuilt, so update the whole checkout with the steps above rather than single files. Keep your `.env`; it needs no new setting. With the bundled HTTPS, add `--profile https` to both `docker compose` commands.

The images build from the checked-out source and report its version. A server never downloads its own updates. Pin a release or commit so you can identify what runs on the server. The setup command preserves your existing `.env`.

Database migrations run when Nod starts. Don't point an older application version at an already upgraded database. To roll back, restore the pre-update backup into a fresh installation using its recorded revision.

## Rotate access

Generate a replacement token on the server:

```sh title="Terminal"
openssl rand -hex 32
```

Replace `NOD_AUTH_TOKEN` in `.env`, then recreate the server:

```sh title="Terminal"
docker compose up -d --wait server
```

Reconnect web clients with the new token. The previous token no longer grants access. Channel credentials are separate.

Rotate `NOD_AUTH_TOKEN` to change access. On Windows, saved values are tied to the Windows account through DPAPI; on Linux, `NOD_VAULT_KEY` seals them. Protect the `postgres-data` volume and its backups either way.

## Rotate the Vault key

Rotate `NOD_VAULT_KEY` when it may have leaked, or on a schedule you choose. Nod re-seals every saved secret under a new key in one database transaction, so either all of them change or none does. Before you start, [back up](#back-up). The server must be stopped while you rotate, and the database must run.

```sh title="Terminal"
docker compose stop server
docker compose up -d --wait postgres
export NOD_NEW_VAULT_KEY="$(openssl rand -base64 32)"
printf '%s\n' "$NOD_NEW_VAULT_KEY"
docker compose run --rm --no-deps -e NOD_NEW_VAULT_KEY server /usr/local/bin/nod --rotate-vault-key
unset NOD_NEW_VAULT_KEY
```

Save the printed key in a password manager before you run the last two commands. The key passes through the environment, never the command line, and Nod prints only how many records it changed. The old key is still in `.env`. Replace the `NOD_VAULT_KEY` line there with the new key, then start the server:

```sh title="Terminal"
docker compose up -d --wait server
```

The rotation re-seals only the fields that hold saved secrets, so text in a message or a tool result that looks like a sealed value can't block it. If a saved secret can't be opened with the old key, the rotation stops and changes nothing. The old key stops working once the rotation finishes. An older backup keeps working with its own `.env`, which holds the old key. Take a new [backup](#back-up) after you update `.env`.

## Related resources

- [Deploy and operate](/deploy/)
- [Host your own server](/deploy/self-host/)
- [Configuration reference](/deploy/configuration/)
- [Your data and privacy](/trust/privacy/)
