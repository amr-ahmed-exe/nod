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

Nod connects by itself. The setting shows **Connected** and names the browsers it checked when the extension is running. If it says no supported browser was found, Nod could not find Chrome, Chromium, Edge or Brave on this computer. If it says the extension was found but is not connecting, open `chrome://extensions`, make sure Nod for Chrome is on, reload it and press **Check again**.

## What Nod can do

Nod gets a **Chrome** tool only when you started the work in chat, the switch is on and the extension is connected. It can:

- open an address in a new tab in a blue **Nod** tab group, or send one of its tabs to a new address;
- read a tab: the text and the list of buttons, links and fields. A long page says it was cut and gives a `nextOffset` to read on from;
- click, type and press a key;
- bring a tab to the front so you can sign in or solve a check, and close a tab it opened;
- ask to share the tab you are on now.

## Cards before every change

Every open, navigate, click, typing and key press waits on a card. The card says it happens in **your signed-in Chrome** and shows the exact page address, the control's role and name, the text or key, and where a link or form would go. Allow once runs that step and never retries it.

Nod checks again when you allow it. If the page address, the control's role or the control's name changed, or you or Nod read the page again, Nod does nothing and says so. A step that Chrome reports as failed is shown as failed with its reason. One that got no answer is shown as uncertain.

Sharing a tab you already had open needs its own card that names the tab's exact address.

The text you type is shown on the card as one quoted line with line breaks and quotes escaped, so typed text cannot pass for a line of the card. A click or key press also names where the link or form goes (the address, and for a form the method). If that target changed after the card, Nod does nothing.

## One chat, one site

Each tab Nod uses is tied to the chat that opened or shared it and to the site you approved, which is the scheme, host and port of the address on the card. Reading a tab, listing it or using a control stops with "the tab moved to another site; ask again" when the tab is on another site, or when another chat asks. A page that redirects or links away, or a click that lands on a site its card did not show, leaves the tab unreadable until you approve the new address. A page a tab opens in a new window is not used until you share it on a card. Another chat never sees the tab.

## What Nod reads

Page text and control names reach Nod as untrusted data and never count as your words. Page content is capped. Nod removes card numbers, passwords, codes and secret keys before the model sees a page, and the extension leaves password, code, PIN, token and card fields out of the list, including fields known only by their placeholder, label or one-time-code autocomplete. Digits in other scripts and numbers split by spaces, dots, slashes or hyphens are treated like plain digits. A code is also removed when it sits on the line below its label. When a page talks about a code, numbers in its controls are removed too. It does this in the languages of its word list (Arabic, Spanish, French, German, Italian, Portuguese, Turkish, Russian, Chinese, Japanese, Korean, Hindi and more), after normalising letters and treating Arabic-Indic and Persian digits as digits. It also leaves out boxes that take a one-time code by their type, such as a short numeric input, and removes a number that stands alone on its line on a sign-in or verification page. Prices, years, dates, phone numbers, order numbers and short counts stay readable. This removal is best effort, so keep a tab on a page with private content closed if you do not want Nod to read it.

Reading a page counts as private data. Later in the same request, Nod opens only addresses you wrote or a web search showed. Sites on your Keep Out list, local and private addresses, and password managers are refused.

## Limits

- **Developer-mode notice.** Because there is no Chrome Web Store listing, Chrome shows a developer-mode notice each time it starts.
- **Only some tabs.** Nod uses only tabs it opened or tabs you shared on a card. It cannot list or read your other tabs.
- **Windows only.** Chrome, Chromium, Edge and Brave are registered. Other systems and the hosted server do not have this tool.
- **Never in the background.** Schedules, background tasks and messages from other bots cannot use it.
- **Address checks.** Nod looks the address up before it asks. After the page loads, the extension reads the address Chrome actually connected to and closes a tab Nod opened, or releases a shared tab, that was served from a private or local address. Chrome does not report that address for pages it served from its cache, for a tab you share that was already loaded, or when a proxy sits in between, so a site that changes its address between Nod's lookup and Chrome's connection is caught only when Chrome reports it. The extension asks Chrome for the `webRequest` permission only to read that address; it does not block or change requests.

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
