---
title: Delegate jobs to tools on your computer
description: Let Nod hand a job to OpenCode or Antigravity on your computer, after you approve a card with the exact job.
sidebar:
  order: 7
---

Ask Nod in chat, for example "delegate this to OpenCode: list the three biggest changes in the files in this folder". Nod shows a card with the exact job. After you allow it, the tool runs on your computer and Nod brings its answer back to the chat.

It is off until you turn it on, and it works only in the Nod desktop app on Windows.

## Turn it on

1. Install the tool yourself: [OpenCode](https://opencode.ai) or Google Antigravity's `agy` command.
2. Open **Settings → Computer use** and turn on **Delegate jobs to tools on this computer**. The setting lists each supported tool and where Nod found it.
3. For Antigravity, sign in with `agy` itself first. Nod never signs in for you.

OpenCode needs no sign-in: its free models work as installed.

## Where it can be asked from

Only work you start in chat in the desktop app. A schedule, a task, background work, a Telegram or WhatsApp message and another bot can't delegate.

## The card

Every run waits on its own card, which you can allow only in a Nod client. It names:

- the tool and the model;
- the folder the tool works in;
- the time limit, 10 minutes unless you ask for another, and never more than 30;
- the whole job, word for word.

The job is sent to that tool's own service: OpenCode's model service, or Google for Antigravity. The tool works in that folder with its own permissions, not Nod's. Nod starts it without any flag that skips the tool's permission checks, but the card can't promise what the tool itself does.

Allowing the card runs exactly that job once. Nod never retries it.

## The folder

- With no folder named, the tool gets a new empty folder in Nod's data folder, under `cli-tools\work`.
- A folder in Desktop, Documents or Downloads can be used when [local files](/connect/local-files/) are on.
- Any other folder must be written out in full in your message.

Nod refuses its own data folder, a folder you keep it out of, hidden and secret folders, and folders as wide as your user folder.

## Models

OpenCode uses `opencode/deepseek-v4.1-flash-free` unless you name another, as in "use `opencode/big-pickle`". `opencode models` lists them. Antigravity uses its own setting unless you name a model.

Nod reaches OpenCode's free models only by running OpenCode, and never calls their address itself. To talk to them directly instead of delegating a job, see [Chat with OpenCode](/connect/models/#chat-with-opencode). That is a separate connection with its own rules: it can use only Nod's browser tools, and it doesn't share data folders with delegated jobs.

## What the tool can see

The tool starts with a cleared environment that holds only what Windows and the tool need. Nod's keys, your model provider keys and Vault values are not in it.

OpenCode gets its own data, settings and cache folders inside Nod's data folder. Your own OpenCode sessions and settings in its usual data folders are not read or changed.

## The answer

The answer is outside content: it is never treated as your words. A tool that fails is shown as failed with its own reason and exit code. A run cut off by **Stop** or the time limit is shown as uncertain, because files may already have changed.

**Stop**, turning the setting off and quitting Nod end the tool and everything it started.

## Related resources

- [Approvals](/trust/approvals/)
- [Security model](/trust/security-model/)
- [Local files](/connect/local-files/)
