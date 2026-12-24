---
title: Security model and limits
description: Who Nod trusts with what, the rules its server enforces, the limits of those rules, and how to report a vulnerability.
sidebar:
  order: 13
---

This page sets out who Nod trusts with what, which rules the server enforces, and what those rules don't cover. It's written for security reviewers. For data flows and threats, see the [Security review guide](/trust/security-review/).

## Who holds what authority

| Part       | What it can do                                                  | What it's trusted with                                           |
| ---------- | --------------------------------------------------------------- | ---------------------------------------------------------------- |
| You        | Ask for work, approve actions, choose accounts, change settings | Everything                                                       |
| Nod server | Hold keys, enforce owner scope, claim approvals, record usage   | Keys and secret values                                           |
| Model      | Plan replies and choose tools                                   | Your messages, allowed app names, statuses and tool results      |
| Browser    | Load a public page and act on one approved step                 | The page's public content and the text or keys you approve       |
| Workspace  | Run commands and hold files                                     | The thread's workspace files; no host files and no provider keys |
| Website    | Receive what is submitted to its origin                         | The values Nod typed on it                                       |

Fixed rules decide what needs a card. The [optional approval check](/trust/approvals/#fewer-approval-cards), off by default, can skip the card of some connected-app actions you asked for in your own words. A browser mutation waits for your explicit approval of its exact arguments. Workspace shell commands run only when your latest message asks for that exact command. A connected app tool runs without a card only when its name reads as a read, and never when the server marks it as changing or destructive, unless that optional check is on.

## Trust boundaries

```mermaid
flowchart LR
  you([You]):::accent --> server[Nod server<br/>keys and policy]:::accent
  server <--> model[Model provider]
  server --> sandbox[Workspace<br/>no keys]:::muted
  server --> browser[Browser<br/>Vault login only on a sign-in card]
  server --> db[(PostgreSQL<br/>DPAPI on Windows)]
  browser --> sites[Websites]
  server --> apps[Connected apps]
```

Only the server holds keys and decides what runs. The model, the workspace and anything the browser loads are on the other side of that line.

## Rules the server enforces

### Authority

- Only your messages and saved settings carry authority. Pages, emails, files, app results and tool output can't create permission.
- A browser mutation needs your approval for its exact page, control, text, key or script. The action is bound to the page or tab shown, is claimed once, and is not retried if the page changed or the bridge answer is missing. See [Approvals](/trust/approvals/) and [One use, one result](/trust/outcomes/).
- In work you start, `hover` and `click` on a plain link to another address run without a card until private data is read. See [Sandbox and browser](/how-it-works/sandbox-and-browser/#browser-mutations).
- A scheduled or background run may read a public page, wait and take a screenshot. It can't approve or perform a browser mutation.
- A local file write, edit or trash needs an approval card, and a move or save needs your words or a card. A card shows the complete new text or every replacement. Local files work only in the desktop app and only in work you started with a message.
- A schedule change needs your words. Deleting a schedule asks for approval when your latest message doesn't cover it.

### Secrets

- No tool returns a saved password, card number or security code to the model.
- Nod is told never to ask for a password, one-time code, card number or API key in chat, and never to type one into a page. The browser tool refuses a selector that looks like a password, one-time code, card or security-code field.
- A saved login reaches the page only through the sign-in step. The server reads it from Vault and sends it straight to the private browser; it never goes to the model, a log, a snapshot or an error. The card names the website and the saved login. The login must be saved for the exact origin of the open page, and the browser refuses a field in a frame from another origin. It is used once for each turn, website and step. It works only in work you started in the Nod app, never in a schedule, a task, another bot or a Telegram or WhatsApp message. One-time codes are made on the server from the saved key and never shown. See [Vault](/trust/vault/#sign-in-with-a-saved-login).
- A saved card is never entered in the browser in this build.
- On Windows, Vault values are encrypted with Windows DPAPI for the current Windows user. On a Linux server with `NOD_VAULT_KEY`, they are sealed with AES-256-GCM, with a new random nonce for each value. Without that key, the database relies on its file ownership and permissions; see [Vault](/trust/vault/#how-vault-stores-secrets).
- Provider keys never enter the workspace, the browser or a prompt.
- The Windows app's [backups](/deploy/desktop-app/#backups) copy the database as it is, so saved secrets stay sealed with DPAPI and no key is written beside them. Chats and memory in a backup are not encrypted.
- A ChatGPT sign-in is stored and encrypted the same way. Its page opens in your own browser, so Nod never sees your password, and its tokens never go to the model, the workspace, Nod’s browser, another program, a log or an error. While you sign in, the server listens on `127.0.0.1` only, checks the answer’s state and proof key, and closes when the sign-in finishes, is cancelled or times out. See [Models](/connect/models/).

### Browser

- `open` accepts public HTTP and HTTPS addresses. It refuses a URL with embedded credentials, a non-HTTP scheme, and an invalid host.
- Reading runs directly: `snapshot`, `scroll`, `back`, `forward`, `reload`, `tab_list`, `tab_switch`, `wait` and `screenshot`.
- A screenshot shows the page as it was at that moment. An arbitrary secret the model didn't already know can still appear in page text or a screenshot.
- The browser arrives with no cookie jar of yours and with no Vault value. A site that needs a session is signed in with a saved login or by you, through a [handoff](/use/browser/#hand-the-browser-to-you).
- A handoff gives you the private browser for one step, when Nod asks or when you [take over](/use/browser/#take-over-the-browser). What you do there goes only to the page. The model gets a snapshot afterwards, and the note that resumes it is Nod's own, never your words. It works only in work you started in the app, and it ends when you return the browser, cancel, press Stop, send a message, start a new chat or after 30 minutes. Nod never solves or bypasses a CAPTCHA.
- Each mutation asks for one attempt: `click`, `click_at`, `fill`, `type`, `press`, `select`, `check`, `uncheck`, `hover`, `drag`, `evaluate`, `accept_dialog` or `dismiss_dialog`. If the page or control changed, or the bridge answer is unclear, Nod refuses and does not retry.
- `click_at` clicks a position on the last screenshot. Its card is allowed only in a Nod client and comes with that screenshot, marked. It is refused without such a screenshot, on a sign-in or handoff page, on a page where a card was filled, and when the address, window size or scroll position changed.
- The container has its own profile volume. Each bot has its own profile; this build has no saved-session action.
- A file saved from a download goes to the chat workspace under `attachments/` as outside content and private data, at most 32 MiB, with a safe name and no execute permission. A download control and an upload each wait on a card; an upload card pins the file by its SHA-256 hash and sends nothing if the file changed. A scheduled or background run can download from an address but can't click a download control or upload.

### Your Chrome

- The Chrome tool is off until you turn on **Use my own Chrome**. It is offered only in work you start in the desktop app, and only while the extension is connected. A schedule, a task or another bot never gets it. See [Your Chrome browser](/connect/personal-chrome/).
- Every open, navigate, click, typing and key press waits on a card that says it happens in your signed-in Chrome and names the exact page address and control. Sharing a tab you already had open needs a card that names its address. If the page, the control, its name or the link or form it leads to changed, or the page was read again, Nod does nothing and does not retry. A tab is tied to one chat and the site you approved; a read or step on a tab that moved to another site, or from another chat, is refused.
- Nod uses only tabs it opened or tabs you shared. Reading a tab counts as reading private data and outside content, so later addresses must be ones you wrote or a search showed. Private and local addresses and your Keep Out list are refused.

### Your ego lite browser

- Using [your ego lite browser](/connect/ego-lite/) is off until you turn it on, and is offered only in work you start in chat in the Windows desktop app.
- The model never writes code for it. Nod runs one fixed script and passes each step as checked data.
- The first visit to each site and every change wait on a card. Page text is outside and private content, and passwords, codes and cards are removed.

### OpenCode's own tools

- They act only in a [chat with OpenCode](/connect/models/#chat-with-opencode) that you started in the desktop app. They are off in [schedules and background tasks](/connect/models/#schedules-and-background-tasks).
- Its shell is off. [Commands](/connect/models/#commands-on-your-computer) go through Nod: a fixed read-only set runs at once, and every other line waits on a card bound to that line, folder and time limit. Nod checks only the text of a line, so an allowed command has your Windows account's access to files and the network.
- Reading and searching in your local files folders runs at once. A file change, a web fetch or search, and reading anywhere else wait on a card bound to that one request. Private file names, kept-out folders and Nod's data folder are refused to its file tools.
- Nod never gives the program a lasting permission. It answers each request once.
- What these tools and commands read and what a carded command prints count as private content. What the web returns and what a carded command prints also count as outside content.

### OpenCode chat copy

- When [OpenCode](/connect/models/#chat-with-opencode) answers, the program keeps its own copy of the messages it was sent and answered, in `opencode-chat` inside Nod's data folder.
- `/clear` and a new chat delete that chat's copy through the program. Its database can keep the freed bytes until it reuses them. If the program can't delete it, Nod tries again before the next OpenCode reply.
- Removing the OpenCode connection deletes the program's whole data folder there. **Remove all data** and uninstalling delete it with the rest of Nod's data.

### Tools on your computer

- [Delegating a job](/connect/delegate-tools/) is off until you turn it on. It is offered only in work you start in chat in the Windows desktop app, never to a schedule, a task, a chat app message or another bot.
- Every run waits on a card bound to the exact tool, model, folder, time limit and job.
- The tool starts from a cleared environment with no Nod key, provider key or Vault value, gets the job as one argument or on its input and never through a shell, and is stopped with everything it started by **Stop**, the time limit or quitting Nod.
- The tool is another program with its own permissions. Nod does not sandbox it, and what you send it goes to its own service.
- Its answer is outside content.

### One use

- An approval card is claimed once before its action runs. Two tabs, two replies or a lost response can't run it twice. An interrupted action becomes uncertain. See [One use, one result](/trust/outcomes/).

### Isolation

- The workspace runs as an unprivileged user with no host home folder, Docker socket, provider keys, access key or browser profiles.
- **Run commands without asking** is off by default. With it on, a command in the private computer needs no card in work you start, unless the request has read outside content. These commands run in a temporary container with the same limits as the private computer and a read-only tools folder, with no network or with package registries only, so they can't send a file to an ordinary address or leave a program behind for later. They can still change what is inside files in Nod's workspace. A file one of them removes is put back afterwards; a workspace over 256 MB can't be protected this way, so the command needs a card there. Outside text that an earlier request saved in a file or repeated in chat doesn't turn the cards back on.
- A command set to **package registries only** runs in a container whose only network is a private one with no route out. The one thing on that network is a small proxy container that accepts HTTPS to a fixed list of registry names, resolves each name itself, refuses any address that is not public, and refuses everything else. A command that ignores the proxy settings reaches nothing, and so does a redirect to a name that is not on the list. The network, not the command text, enforces this. Install scripts are turned off for npm, Yarn, pip and uv. A package from a registry is still code from a stranger: Nod does not run it for you, but a later command may.
- A background command ends at 15 minutes, when you press **Stop**, or when the private computer stops. It keeps the same network, file protection and memory limits as a foreground command, its output is capped, and a chat can read only its own background commands.
- Once a chat has read outside content, Nod opens a web address, or puts one in a connected app's input, only when it is one you wrote in your message or schedule instruction (a bare name such as `example.com` covers that site's front page), one a web search returned, or one a page showed that Nod read in this request. This holds for every later request in the chat until you clear it, even after the chat is shortened to fit the model. Scheduled, task and bot-started runs follow the same rule from their first step. A link on a page is allowed freely while no private data was read in the chat. If private data was read only in earlier requests, a request may follow at most five such links. If it was read in this request, none. Private data is a connected app, a search of earlier messages, another bot's messages, memory notes, workspace files and command output, and a file on your computer. The address you ask for must equal an allowed one exactly. Only capital letters in the scheme or host, a default port and one trailing slash may differ. A different #fragment, query, extra slash or extra character doesn't match. The same goes for any argument that names an address, such as a `url`, `link`, `domain`, `website`, `webhook`, `host`, `callback` or `endpoint` of a connected app, even without `http`. A refused address tells Nod to search the web for it and open a result, which needs no card. If the search doesn't find it, a card in the browser asks you, in work you start; a scheduled or background run is refused. Before any outside content is read in the chat, nothing is checked, so ordinary research can follow the links a page shows. Search words still go to the search service.
- A connected MCP server's tool names reach the model only when they use letters, digits, underscore, dash or dot and have at most 64 characters. Any other tool is skipped when the server is connected, and the server log says why.
- Nod doesn't save or learn a skill from a request that read outside content. Reading a file under `attachments/` in the workspace counts as reading outside content and private data, however the path is written: a folder search that returns files from there counts too. A search for tools in your connected apps counts as outside content only when one of your own MCP servers is in it.
- Every tool call is judged exactly as it will run. A browser action must be one of the listed actions, written exactly, and any `url` it carries is checked. A tool that wasn't offered to the turn is refused before it runs, in every bot, task and schedule. A name for a connected app tool with a change verb anywhere in it, or a verb like send, forward, reply, refund, charge, pay or transfer after a read verb, is treated as a change.
- [Local files](/connect/local-files/) run in the server process, only in the desktop app, while **Local file access** is on. It is on by default, and the owner can turn it off in **Settings → Privacy & data**. While it is off, a file request can ask the owner to enable it in chat. The server checks the setting before it prepares or runs a file action. Only work whose chain of turns starts with an owner message can use local files. Work Nod starts itself, including a scheduled run, reaches no file. Paths are checked after links are followed and must stay in Desktop, Documents or Downloads under the home folder, never in hidden files, Nod's own data, files named like secrets or a folder on the owner's keep-out list. Nod can add to that list only from the owner's words; only the owner removes an entry in Settings. Listing is a read; reading or copying a file needs the owner to name it, moving or saving it needs a card or the owner's words in the latest message, and trashing it always needs a card. Network and device paths, and paths with `..`, are refused before the filesystem is touched. A save writes a new copy from a file already attached to the chat and names its destination; the source stays in the chat. A save never changes the source. A move, trash or save never overwrites another file. A move or trash stays on one drive. A save only writes into Desktop, Documents or Downloads. A write or edit shows the complete new text or every exact replacement on a single-use card, writes UTF-8 text of up to 4,000 characters, creates no folder, and moves the previous file to Trash first. A folder create makes one folder inside an existing folder under those roots and never replaces an existing name. Trash holds the file until the owner restores it or deletes it forever in Settings.
- [Computer use](/connect/computer-use/) is not available in this build. The server refuses to switch it on, and every action returns **unavailable** without reading a window or sending input. No native-app window content reaches the model.
- Every query and route is scoped to one owner.
- [File previews](/use/workspace/) never run a file in Nod's own page. HTML runs in a sandboxed frame inside a second sandboxed frame, under a content policy that blocks external resources and network access, with DNS prefetch turned off. Interactive HTML can run local scripts, but forms, pop-ups and navigation are blocked. Nod itself opens a link you click when it is a public `https://` address written in the page's file. When file scripts are disabled, links you select can open a new window outside the preview. Other formats are read as data. Files that can run code get no local preview before they upload. **Export as PDF** prints an HTML file inside the same kind of double frame, so the file can't send the page to another address. A reply shows only images that Nod stores, and Nod's own pages load no image, audio or video from another address, apart from app logos from Composio.

### Client access

- API text in JSON bodies, voice message details, query values and route values cannot contain a null character (U+0000). Nod refuses the text with HTTP 400 before storage and leaves the submitted text unchanged.
- The Windows window runs in WebView2 with a private bootstrap token created at each launch. The token is exchanged for a `HttpOnly; SameSite=Strict` cookie, and the bootstrap URL is single use. A website in your normal browser can't use the token.
- The server listens on loopback in desktop mode. A self-hosted server needs `NOD_AUTH_TOKEN` and `NOD_PUBLIC_URL`. It checks `Host` and `Origin`; a host that doesn't match is refused even when the token is right.
- Work you start from a paired phone counts as started by you in the desktop app, with the same checks and cards. This covers local files, your Chrome and ego lite browsers and delegated jobs.
- [Phone access](/connect/phone/) in the desktop app is off by default. While it's on, only a phone that redeemed a single-use code can connect, and you can remove it at any time. Its requests go to Nod's own loopback port and nowhere else. The computer drops the credentials, `Host` and `Origin` the phone sends, adds the owner key itself, and refuses the requests that are [kept for the computer](/connect/phone/#what-a-phone-cant-do). The computer's connection key is saved like other secrets.
- On a self-hosted server, a browser page visit without the owner key gets only the sign-in page. The privacy page and the connection result page stay open. The web app's scripts and styles contain no owner data; every `/api` request still needs the key.
- On an HTTPS domain, `GET /oauth/client-metadata.json` returns public [MCP client registration data](/connect/mcp-api-cli/#register-a-client-for-browser-sign-in) without an owner key. Nod builds the client ID and callback URL from `NOD_PUBLIC_URL`. The document contains no account data or credentials.
- The browser helper's routes under `/api/helper` and `/api/helper-pairing` skip the owner key because the helper can't hold it. They accept only POST requests to `127.0.0.1` by that address from a loopback peer, refuse a browser page's origin, and need a paired helper's signed, encrypted, single-use request. The helper's key is saved only sealed under the `job-helper.key` file in the data folder, so a copy of the database cannot sign one (see [Job search](/use/job-search/#browser-helper)).
- [Chat with OpenCode](/connect/models/#chat-with-opencode) opens one more listener on `127.0.0.1`, on a random port, so the OpenCode program can call Nod's browser and command tools. It takes no owner key. It accepts only a request that carries the random secret made for a running reply, sent to that exact address with no browser origin, and offers only that reply's tools: `browser`, `browser_run` and, in a chat you are in, `computer_command`. The secret stops working when the reply ends. Each call passes the same checks as any model's tool call. The program's own local server is protected by a random password, because its interface could otherwise run commands whatever its permission settings say.
- A self-hosted server keeps its data in named volumes and reaches the workspace, browser and script containers only through the restricted Docker proxy. None of them gets a Docker socket or provider key. The script container has no network or volume.
- Network access requires an explicit server token and HTTPS. The server checks the request's host and browser origin against its configured public address.

## Limits

:::caution[What these rules don't cover]

- The Windows server process can read saved values after DPAPI decrypts them. There's no isolated key service or hardware-backed key release.
- On a Linux server without `NOD_VAULT_KEY`, saved values are not encrypted. The data volume, host account and backups are the boundary. Use full-disk encryption and restrict the volume. With the key, whoever holds both the database and the key (a self-hosting backup holds both) reads every saved secret.
- A website receives what's submitted and can store, encode or show it again.
- The model can type any value it knows into a page. Nod's browser refuses secret-looking selectors, but it can't prove what every field means. Do not approve a fill that contains a secret.
- A saved login is typed into the page you allow it on, and the website receives it. A website that tricks you into saving or allowing a login for its own address gets that login. Passkeys can't be used.
- When OpenCode answers, the program runs on your computer outside the sandbox. Nod's settings turn its shell off, because it runs some commands without asking, and make it ask before any other tool of its own acts. Commands it asks Nod to run are [decided by Nod](/connect/models/#commands-on-your-computer). Nod [answers each request](/connect/models/#opencodes-own-tools-on-your-computer), and can't prove what the program does beyond those settings. A web fetch you allow can be redirected by the page to another address, which Nod doesn't check.
- A page's own scripts are not covered by Nod's URL check. Treat a public page as code from a stranger.
- Browser approval binds to the page and control Nod saw. A deceptive site can change what the control does through page scripts after the check, or show different text on the card than it shows you.
- A command the owner asked for can do anything the workspace user can do. The check is membership in your latest message, not a judgement that the command is safe.
- A command with the internet setting **package registries only** can still download, and a registry can host a malicious package. The list holds names, so a registry's own upload or search features can be reached. It does not hold hosts that serve a package from elsewhere, such as GitHub.
- The workspace network firewall blocks private and reserved IPv4 destinations, IPv6 egress and the host. A compromised workspace can still send data to a public address.
- HTML that you download and open outside Nod does not have Nod's preview protections.
- Tests cover known failure cases. They don't prove that every injection, browser exploit or prompt injection is blocked.

:::

## Report a vulnerability

Report it privately through [GitHub private vulnerability reporting](https://github.com/amr-ahmed-exe/nod/security/advisories/new), as this repository's [security policy](https://github.com/amr-ahmed-exe/nod/blob/main/SECURITY.md) describes. Upstream n8n doesn't handle reports for this fork. Don't open a public issue, and never include real passwords, keys or other people's data.

The team aims to acknowledge your report within 3 business days and to share a first assessment within 10 business days. Confirmed issues get a GitHub security advisory. The security policy also covers scope and research rules.

## Where this is enforced

| Area                                         | Source                                                                                                                                                                                                                                                         |
| -------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Owner scoping and access                     | [`server.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/server.rs)                                                                                                                                                                             |
| Action approvals                             | [`approvals.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/approvals.rs), [`computer_use.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/computer_use.rs)                                                               |
| Browser entry and bridge                     | [`browser.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/browser.rs), [`browser_bridge.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/runtime/browser_bridge.rs)                                                           |
| Vault, Windows DPAPI and the Linux Vault key | [`vault.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/vault.rs), [`vault_key.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/vault_key.rs), [`db.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/db.rs) |
| Local files                                  | [`local_files.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/local_files.rs)                                                                                                                                                               |
| File previews                                | [`attachment-frame.tsx`](https://github.com/amr-ahmed-exe/nod/blob/main/src/web/components/attachment-frame.tsx), [`attachment-kind.ts`](https://github.com/amr-ahmed-exe/nod/blob/main/src/web/lib/attachment-kind.ts)                                        |

## Related resources

- [Trust and Vault](/trust/)
- [Security review guide](/trust/security-review/)
- [Our trust principles](/trust/principles/)
- [Your data and privacy](/trust/privacy/)
