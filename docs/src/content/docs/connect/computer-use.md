---
title: Computer use
description: Why this Rust build does not drive native apps, and what Nod uses instead.
sidebar:
  order: 4
---

Computer use is not available in this build. Nod cannot read another app's window, press its buttons or type into it.

The Rust desktop host runs the window, the local server and the private Linux computer. It does not include the native accessibility driver that upstream computer use relies on. **Settings → Computer use** shows no switch for native apps, and the server refuses to switch it on with a plain reason instead of storing "on". The switch comes back by itself once a build reports the feature as available. It is planned for a later version. The Chrome extension section on that page works as before.

## What Nod uses instead

- [Nod's browser](/use/browser/) for public websites. Reads run directly. Clicks, typing and other changes wait for your approval of that exact step.
- The [workspace](/use/workspace/) for commands, files and downloads. It runs in its own Linux container and can't reach your Windows files or accounts.
- [Local files](/connect/local-files/) in the desktop app for files in Desktop, Documents and Downloads. Local file access is on by default and can be turned off in **Settings → Privacy & data**, and every write, edit or trash needs a single-use approval card, and a move or save needs your words or a card.
- [Apps](/connect/apps/) for connected services such as Gmail, Slack and Notion.
- [Channels](/use/channels/) for Telegram and WhatsApp.

## Related resources

- [Your Chrome browser](/connect/personal-chrome/), a tool for your own signed-in Chrome, off until you turn it on
- [Your ego lite browser](/connect/ego-lite/), your own ego lite with its sign-ins, off until you turn it on
- [Nod's browser](/use/browser/)
- [Workspace](/use/workspace/)
- [Local files](/connect/local-files/)
- [Trust and Vault](/trust/)
- [Security model and limits](/trust/security-model/)
