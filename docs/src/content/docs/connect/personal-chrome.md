---
title: Your Chrome browser
description: Let Nod work in tabs of your own Chrome, with your sign-ins, through an extension you load yourself.
sidebar:
  order: 6
---

Nod's own [browser](/use/browser/) is private and has no sign-ins. Your own Chrome already holds your sessions. When you turn on **Use my own Chrome**, Nod can work in tabs of that browser, in work you start, on a site you are already signed in to.

It is off until you turn it on, and it works only in the Nod desktop app on Windows.

## Turn it on

1. Open **Settings → Computer use** and turn on **Use my own Chrome**.
2. Nod writes the extension to a folder in its data folder and shows the path. It also registers a small helper with your browser, for your Windows account only.
3. In Chrome, open `chrome://extensions` and turn on **Developer mode**.
4. Choose **Load unpacked** and pick the folder Nod shows. **Open folder** opens it for you.

Nod connects by itself. The setting shows **Connected** when the extension is running. If it says Google Chrome was not found, Nod could not find a Chromium browser on this computer.

## What Nod can do

Nod gets a **Chrome** tool only when you started the work in chat, the switch is on and the extension is connected. It can:

- open an address in a new tab in a blue **Nod** tab group, or send one of its tabs to a new address;
- read a tab: the text and the list of buttons, links and fields;
- click, type and press a key;
- bring a tab to the front so you can sign in or solve a check, and close a tab it opened;
- ask to share the tab you are on now.

## Cards before every change

Every open, navigate, click, typing and key press waits on a card. The card says it happens in **your signed-in Chrome** and shows the exact page address, the control's role and name, the text or key, and where a link or form would go. Allow once runs that step and never retries it.

Nod checks again when you allow it. If the page address, the control's role or the control's name changed, or you or Nod read the page again, Nod does nothing and says so. A step that Chrome reports as failed is shown as failed with its reason. One that got no answer is shown as uncertain.

Sharing a tab you already had open needs its own card that names the tab's exact address.

## What Nod reads

Page text and control names reach Nod as untrusted data and never count as your words. Page content is capped. Nod removes card numbers, passwords, codes and secret keys before the model sees a page, and the extension leaves password, code and card fields out of the list. This removal is best effort, so keep a tab on a page with private content closed if you do not want Nod to read it.

Reading a page counts as private data. Later in the same request, Nod opens only addresses you wrote or a web search showed. Sites on your Keep Out list, local and private addresses, and password managers are refused.

## Limits

- **Developer-mode notice.** Because there is no Chrome Web Store listing, Chrome shows a developer-mode notice each time it starts.
- **Only some tabs.** Nod uses only tabs it opened or tabs you shared on a card. It cannot list or read your other tabs.
- **Windows only.** Chrome, Chromium, Edge and Brave are registered. Other systems and the hosted server do not have this tool.
- **Never in the background.** Schedules, background tasks and messages from other bots cannot use it.
- **Address checks run twice.** Nod looks the address up before it asks, and the extension checks it again. Chrome looks it up once more, so a site that changes its address between the two checks is a known gap.

## How it works

- **An extension, "Nod for Chrome".** A Manifest V3 extension in the `extension/chrome` folder of the source.
- **A small bridge.** The desktop app listens on `127.0.0.1` only, on a random port. The port and a random token are written to a file in Nod's data folder. Only the extension's own helper can connect, with the token, and only one connection at a time.
- **A helper.** `nod.exe` doubles as the native messaging host that Chrome starts for the extension. It relays messages and does nothing else.
- **A per-user registration.** The helper is registered under `HKEY_CURRENT_USER`. Nod writes it each time the app starts while the switch is on.

## Turn it off or remove it

Turning the switch off closes the bridge, deletes the connection file and removes the registration. **Disconnect** in the setting, or in the extension's popup, stops Nod from using Chrome without turning the switch off. The popup's **Stop** ends the current step and stops the work Nod is doing. Uninstalling Nod and removing all data also remove the registration. Remove the extension itself in `chrome://extensions`.

## Related resources

- [Nod's browser](/use/browser/)
- [Computer use](/connect/computer-use/)
- [Approvals](/trust/approvals/)
- [Untrusted content](/trust/untrusted-content/)
