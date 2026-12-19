---
title: Your Chrome browser
description: How Nod will use tabs in your own Chrome, with your sign-ins, through an extension you load yourself. Not active in this build yet.
sidebar:
  order: 6
---

:::caution[Not active yet]
The pieces on this page are in the desktop app, but nothing turns them on. There is no switch in Settings, the extension folder is not written to your computer, Nod does not register with your browser, and chat has no Chrome tool. Until the tool lands, Nod cannot see or use any of your tabs. This page describes what is built and the rules the tool must follow.
:::

Nod's own [browser](/use/browser/) is a private browser with no sign-ins. Your own Chrome already holds your sessions. The Chrome connection lets Nod work in tabs of that browser, in work you start, on a site you are already signed in to.

## What is built

- **An extension, "Nod for Chrome".** A Manifest V3 extension in the `extension/chrome` folder of the source. It works only in tabs that Nod opened in a blue **Nod** tab group, plus a tab you share with Nod on a card. It never reads your other tabs.
- **A small bridge.** The desktop app listens on `127.0.0.1` only, on a random port. The port and a random token are written to a file in Nod's data folder that only your Windows account can open. Only the extension's own helper can connect, with the token, and only one connection at a time.
- **A helper.** `nod.exe` doubles as the native messaging host that Chrome starts for the extension. It relays messages between Chrome and the bridge and does nothing else.
- **A per-user registration.** Nod registers the helper under `HKEY_CURRENT_USER`, for your Windows account only, and removes it when Chrome is turned off or Nod is uninstalled.

## What stays the same when the tool lands

- It runs in the desktop app, in work you started, and is off until you turn it on. It never runs in a schedule, a background task or a message from another bot.
- Every click, typing, key press, open and navigate waits on a card that names the exact page and control. The extension refuses the step if the page address, the control's role or its name changed after you approved it.
- Page text and control names reach Nod as untrusted data. They never count as your words.
- Passwords, one-time codes and card numbers are not read or typed. Fields the extension recognizes as secret are left out, and anything that still looks like a secret is removed before the text reaches the model.
- Sites on your Keep Out list and local or private addresses are refused.

## Install the extension

You load the extension yourself from a folder, because Nod has no Chrome Web Store listing.

1. When Chrome is turned on in Settings, Nod writes the extension to a folder in its data folder and shows the path.
2. In Chrome, open `chrome://extensions` and turn on **Developer mode**.
3. Select **Load unpacked** and choose that folder.

The extension has a fixed identity, so Nod's helper accepts only this extension. Chrome shows a developer-mode notice when it starts.

## Turn it off

Turning Chrome off in Settings closes the bridge, deletes the connection file and removes the registration. The popup of the extension also has **Disconnect** and **Stop**, and uninstalling Nod removes the registration.

## Related resources

- [Nod's browser](/use/browser/)
- [Computer use](/connect/computer-use/)
- [Approvals](/trust/approvals/)
- [Untrusted content](/trust/untrusted-content/)
