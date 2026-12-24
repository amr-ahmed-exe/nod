---
title: Your phone
description: Use Nod on an Android phone or an iPhone, connected to your own server or to the Nod desktop app.
sidebar:
  order: 9
---

You can open Nod on an Android phone. The app connects to one of two places: your own [self-hosted server](/deploy/self-host/), or the Nod desktop app on your computer.

The app works with Android 9 or newer on 64-bit ARM phones, which most phones are. It is in English or Arabic, following your phone's language. There is no iPhone app; [on an iPhone](#on-an-iphone), you add your server to the Home Screen instead.

## Install the app

The app isn't in an app store. From version 0.5.1, a Nod release carries it as `nod-android-arm64.apk`.

1. On your phone, open the [latest release](https://github.com/amr-ahmed-exe/nod/releases/latest) in your browser and download `nod-android-arm64.apk`. If that release has no APK, take it from the newest release that has one. Your browser may warn about the file type.
2. Open the downloaded file. Android says it can't install apps from your browser yet. Open the setting it offers, allow installs from this source, and go back.
3. Select **Install**. If Play Protect offers to scan the app first, let it.
4. Open **Nod**. You can now turn that setting off again until the next update.

Google plans to require, on certified Android phones, that an app's developer is registered with it. Nod's app isn't registered. Direct downloads aren't affected yet, and Google says the requirement spreads worldwide in 2027. From then, a phone installs or updates this app only after a one-time setup that includes a day's wait. See [Android developer verification](https://developer.android.com/developer-verification).

### If you used a preview build

A preview build is a separate app, named **Nod** or **Nod preview**. Uninstall it, install the release, and connect again. If it was paired with your computer, select **Remove** next to the old phone in **Settings → Devices**.

### Update the app

Android doesn't update the app by itself. When a newer release carries it, the app says so as it starts, and **Open the download page** takes you to that release in your browser. Download the new APK and open it. Your pairing and sign-in stay. If you select **Open Nod** instead, it doesn't stop on that screen again for that version.

To find this out, the app asks GitHub for the latest release each time it starts. It sends nothing about you or your chats, and GitHub sees your phone's network address.

## Connect to your server

Your server needs an HTTPS address. [Add public HTTPS](/deploy/self-host/#add-public-https) sets one up. An SSH tunnel doesn't work from the app.

1. In the Nod app, select **Connect to your server**.
2. Type your server's address, such as `nod.example.com`, and select **Connect**.
3. On Nod's sign-in page, enter your authentication token (`NOD_AUTH_TOKEN` on the server).

Before it saves the address, the app checks that it answers as Nod and tells you why if it doesn't. It accepts only an HTTPS address with nothing after the host and port. It never skips a certificate error, so a self-signed certificate is refused.

The app saves only the address. You type the token on Nod's own page, as in a phone browser, and the app never reads or stores it. The sign-in stays after you close the app, for up to 30 days. Only your server's pages open inside the app. Other links open in your phone's browser.

To change the address or disconnect, press back on Nod's first screen. **Disconnect this device** removes the address and the sign-in from the phone. If the server can't be reached, the app shows **Try again** and **Change address**.

A phone signed in to your server can do everything a browser can, including the [Vault](/trust/vault/). If you lose the phone, change `NOD_AUTH_TOKEN` on the server to sign out every browser and phone.

### What a server doesn't have

A server can't reach your computer, so these don't exist there, on the phone or in a browser:

- [Local files](/connect/local-files/) on your computer.
- [Your Chrome browser](/connect/personal-chrome/) and [your ego lite browser](/connect/ego-lite/).
- [Chat with OpenCode](/connect/models/#chat-with-opencode).
- [Computer use](/connect/computer-use/).

## On an iPhone

An iPhone can add your own server to its Home Screen and open it full screen, with the same phone screens. This needs a server with [HTTPS](/deploy/self-host/#add-public-https). It doesn't work with the desktop app on a home computer. It hasn't been tried on a real iPhone yet, and there are no notifications yet.

1. In Safari, open your server's address, such as `https://nod.example.com`.
2. Tap **Share**, then **Add to Home Screen**. If Safari shows **Open as Web App**, leave it on. Tap **Add**.
3. Open **Nod** from the Home Screen and enter your authentication token. The Home Screen app keeps its own sign-in, apart from Safari's, for up to 30 days.

Links to other sites open outside Nod. Without a connection to your server, nothing is available, because nothing is stored on the phone for offline use.

The same works in Chrome on an Android phone, if you don't want the Android app: open the menu, then tap **Add to Home screen** or **Install and create shortcut**.

## Connect to your computer

The phone shows the same chats, approval cards, schedules and files, while Nod keeps running on your computer. Your computer must be on, awake, online and running Nod.

### Pair a phone

1. On your computer, open **Settings → Devices** and turn on **Phone access**.
2. Type a **Phone name** and select **Add a phone**.
3. In the Nod app on your phone, select **Connect to your computer**. Then scan the QR code, or paste the text shown under it.

A code works once and for five minutes. Five wrong guesses cancel it.

### Remove a phone or turn access off

- Select **Remove** next to a phone. Its open connection is cut at once, and it can't connect again without a new code.
- Turn off **Phone access** to cut every phone. Paired phones stay in the list, so they reconnect when you turn it on again.

### How the connection works

Phone access is off by default. While it's off, Nod listens for nothing, contacts no relay and has made no connection key.

While it's on, the two ends talk over an encrypted connection from the [iroh](https://docs.iroh.computer) library. They connect directly when the networks allow it. Otherwise the data goes through a public relay server, which can't read it. Those relays are rate limited, so a relayed connection can be slow.

Your computer adds your owner key to each request itself, so the key never goes to the phone. The list shows each phone's name, when it was added, when it was last seen and whether the connection was direct or relayed.

### What a phone can't do

Your computer refuses these requests from a phone:

- Manage phones, browser helpers and messaging channels.
- See, make or restore [backups](/deploy/desktop-app/#backups).
- Add or remove model connections and connected apps, or import skills.
- Open or change the [Vault](/trust/vault/), save a sign-in, or enter a password or payment details. The phone does show when Nod used a saved sign-in, on the **Usage** page.
- Open the settings pages for [local files](/connect/local-files/) or computer use.
- Turn on **Local file access** or running commands without asking.
- Change the settings for your Chrome browser, your ego lite browser or other AI tools.

## Work from a paired phone

Work you start from a paired phone counts as started by you in the desktop app. Nod can use [local files](/connect/local-files/), your Chrome browser, your ego lite browser and [tools on your computer](/connect/delegate-tools/) that you turned on, with the same checks and [approval cards](/trust/approvals/).

:::caution[Your phone can reach your computer's files]
Turn off **Local file access** in **Settings → Privacy & data** if a phone shouldn't reach them. Turn off the other tools you turned on for your computer in the same way.
:::

## The screens on your phone

The app opens on your list of chats, with a bar at the bottom for **Chats**, **Artifacts**, **Apps** and **More**. Android's Back closes what is open, then returns to the list. See [On a phone](/use/chat/#on-a-phone).

Settings that only your computer can change show why on the phone. See [What a phone can't do](#what-a-phone-cant-do).

## What the app can't do yet

Voice, file downloads and notifications don't work in the Android app yet. Nothing on your phone tells you that a reply or an approval card is waiting, so open the app to check, or connect [Telegram or WhatsApp](/use/channels/).

The app does no work in the background, so you don't need to change battery settings for it. If your phone closes it, open it again and it reconnects.

## Related resources

- [Self-host](/deploy/self-host/)
- [Security model and limits](/trust/security-model/#client-access)
- [Approvals](/trust/approvals/)
- [Local files](/connect/local-files/)
