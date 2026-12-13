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

The workspace tools (`workspace_ls`, `workspace_read`, `workspace_find`, `workspace_grep`, `workspace_write`, `workspace_edit` and `workspace_bash`) run inside the workspace through the restricted Docker proxy. Each thread works in `/workspace/<thread ID>`. The self-hosted server mounts the `workspace-data` volume there and keeps installed tools in `workspace-tools` at `/home/node`; the Windows runtime does the same in its private computer.

- Commands run as the unprivileged `node` user, without sudo.
- Bash gets no host environment.
- No workspace file is loaded as instructions.
- `workspace_bash` runs only a command the owner's latest message asked for, and never in a scheduled run.

Both containers drop all capabilities, set `no-new-privileges` and have a process limit. These are the defaults:

| Container | Windows private computer                           | Self-hosted server                           |
| --------- | -------------------------------------------------- | -------------------------------------------- |
| Workspace | 1 GB memory, 2 CPUs, 512 processes                 | 1 GB memory, 512 processes, no CPU cap       |
| Browser   | 1 GB memory, 2 CPUs, 512 processes, read-only root | 1 GB memory, 1,024 processes, read-only root |

The self-hosted stack sets memory in `compose.yaml` through `NOD_SERVER_MEMORY` (256 MB), `NOD_WORKSPACE_MEMORY` (1 GB) and `NOD_BROWSER_MEMORY` (1 GB). It does not set a CPU limit. Lower a memory limit in `.env` when the Docker VM is small. The Windows runtime reads `NOD_WORKSPACE_MEMORY` and `NOD_BROWSER_MEMORY`; the CPU values are fixed.

On a Windows host with 8 GB of memory or less, the workspace gets 512 MB and the browser 768 MB. A browser container under 2 GB keeps at most two live browser sessions, closes a session's browser after 15 idle seconds, and gives the browser a 256 MB scratch disk instead of 512 MB. A closed session reopens its last page on its next step. When every live session is in use, a new page does not open and the error says the browser sessions are busy.

When the Docker daemon briefly stops answering during shutdown, Nod retries stopping the containers for up to 15 seconds instead of leaving them running. Workspace file tools refuse a Windows path such as `C:\Users\...` and say to use the files tool, and a failed file write names its reason, such as `no_space` or `read_only`. Public hosts resolve to an IPv4 address first when both families answer, and every answer must still be public.

## Command permission

Every model-issued workspace command passes the same turn checks as the other tools. The runtime supplies the exact command, its folder and its time limit. It waits behind an earlier approval and checks Stop and application shutdown again before dispatch. A command that is not covered by the owner's latest message is refused, and a scheduled run cannot start one. No pending shell approval is saved.

The checker cannot read a script from its filename. A refusal names that reason rather than retrying a variant. Generated file helpers and command wrappers use an absolute shell and a fixed path of system programs. Python helpers run `/usr/bin/python3 -I`, so workspace modules and user startup files cannot replace them.

The checker is a model and can make mistakes. Mutable scripts, imports and program settings can have indirect effects. This check does not inspect each network connection or prevent all data transfer. Public internet access remains available.

## Command output

Up to 1 MiB of output returns to the model per command. Larger output keeps its first and last 512 KiB and names the complete log in the workspace; the model sees the tail.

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

The bridge accepts one of three methods: `act`, `currentPage` and `screenshot`. It uses a namespace derived from the data folder and a thread ID. Answers are capped at 20 MB. Each call has a deadline: 30 seconds for an action, 10 for reading the page and 12 for a screenshot. A call that does not answer in time is cancelled with an error naming the method and the seconds, and the server never repeats an uncertain action.

When the browser misses a deadline, is interrupted or doesn't close within five seconds, Nod stops waiting and treats the result as uncertain. A later attempt is a new action that needs a new snapshot and, for a mutation, a new approval.

Chromium runs headed on a private virtual display. A snapshot returns the page as accessible text with `@eN` references, up to 40,000 characters, and an offset reads the rest. The model treats all page text as untrusted data.

The browser reaches public HTTP and HTTPS addresses. It refuses a URL with embedded credentials and does not open a local or private address. Saved browser sessions are not available in this build, so the browser container receives no login cookie from Vault.

When a page opens a popup, such as a sign-in window, the session follows the new tab for its actions and for the handoff view, and returns to the page that opened it when the popup closes. The popup goes through the same public-address proxy as every other tab, and a `tab_switch` by the model stays in force until that tab closes. The handoff view streams JPEG frames of the active tab, no larger than 4 MiB each, in place of PNG; a screenshot attached to the chat stays PNG.

## Browser mutations

Reading runs directly: `open`, `snapshot`, `scroll`, `back`, `forward`, `reload`, `tab_list`, `tab_switch`, `wait` and `screenshot`. A screenshot becomes a chat attachment.

Changing a page becomes an approval card: `click`, `fill`, `type`, `press`, `select`, `check`, `uncheck`, `hover`, `drag`, `evaluate`, `accept_dialog` and `dismiss_dialog`. The card names the page, control and exact text, key, script or points. **Allow once** runs that one step with those arguments, and only while the page still matches. If the page, frame or control changed, Nod refuses it and does not retry.

A scheduled or background run may open pages, read, scroll, wait and take a screenshot. It cannot approve or perform a mutation. A mutation from that run waits for the owner in chat.

## Vault and secrets

The browser tool refuses selectors that look like a password, one-time code, card number or security code. It has no saved-login, saved-session or card entry action, and the model is told never to ask for a secret in chat. A website with a separate sign-in flow needs you to use your own browser.

Known secret values are removed from tool output and masked in screenshots when the host recorded them, such as a value just revealed in Vault. An arbitrary secret the model never received is not known to that filter. Do not paste one into chat.

## Related resources

- [Nod's browser](/use/browser/)
- [Workspace and files](/use/workspace/)
- [Local files](/connect/local-files/)
- [Security model and limits](/trust/security-model/)
