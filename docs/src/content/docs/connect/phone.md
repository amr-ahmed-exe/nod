---
title: Your Android phone
description: Pair an Android phone with the Nod desktop app and use the same Nod at home and away.
sidebar:
  order: 9
---

You can open Nod on an Android phone that you pair with the Nod desktop app. The phone shows the same chats, approval cards, schedules and files, while Nod keeps running on your computer.

The Android app is a preview and isn't part of a release yet. It works with Android 9 or newer. Your computer must be on, awake, online and running Nod.

## Pair a phone

1. On your computer, open **Settings → Devices** and turn on **Phone access**.
2. Type a **Phone name** and select **Add a phone**.
3. In the Nod app on your phone, scan the QR code, or paste the text shown under it.

A code works once and for five minutes. Five wrong guesses cancel it.

## Remove a phone or turn access off

- Select **Remove** next to a phone. Its open connection is cut at once, and it can't connect again without a new code.
- Turn off **Phone access** to cut every phone. Paired phones stay in the list, so they reconnect when you turn it on again.

## How the connection works

Phone access is off by default. While it's off, Nod listens for nothing, contacts no relay and has made no connection key.

While it's on, the two ends talk over an encrypted connection from the [iroh](https://docs.iroh.computer) library. They connect directly when the networks allow it. Otherwise the data goes through a public relay server, which can't read it. Those relays are rate limited, so a relayed connection can be slow.

Your computer adds your owner key to each request itself, so the key never goes to the phone. The list shows each phone's name, when it was added, when it was last seen and whether the connection was direct or relayed.

## What a phone can't do

Your computer refuses these requests from a phone:

- Manage phones, browser helpers and messaging channels.
- Add or remove model connections and connected apps, or import skills.
- Open or change the [Vault](/trust/vault/), save a sign-in, or enter a password or payment details. The phone does show when Nod used a saved sign-in, on the **Usage** page.
- Open [local files](/connect/local-files/) or the computer use settings.
- Turn on **Local file access** or running commands without asking.
- Change the settings for your Chrome browser, your ego lite browser or other AI tools.

Voice, file downloads and notifications don't work on the phone yet.

:::caution[A chat from your phone is still your own request]
If **Local file access** is on, you can ask Nod from your phone to work with files on your computer, under the same [approval rules](/trust/approvals/) as on the computer. Turn it off in **Settings → Privacy & data** if a phone shouldn't reach them. The same applies to the other tools you turned on for your computer.
:::

## Related resources

- [Security model and limits](/trust/security-model/#client-access)
- [Approvals](/trust/approvals/)
- [Local files](/connect/local-files/)
