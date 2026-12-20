---
title: Your data and privacy
description: What Nod shares, where your data lives, and how to delete it.
sidebar:
  order: 11
---

Nod keeps your data on your computer, or on your server if you self-host.

## At a glance

- **Nod sends no usage analytics in this build.** The **Share usage data** switch stays off and does nothing. There is no PostHog project, survey, feature flag or session replay.
- **Conversation traces are local.** They stay off until a developer sets `NOD_DEVTOOLS` and turns them on, and they are stored only in Nod's PostgreSQL database for at most 14 days. Nod does not send them to n8n or LangSmith.
- **Connected services process content.** Your model services receive the conversation and what Nod reads for your work. Managed app calls pass through the connection service, which n8n hosts by default, and Composio; this includes email content when Nod reads mail through a managed Gmail connection. Connecting an account grants access, and a connected app tool that changes data runs only after you allow its card.
- **Saved passwords and cards are in Vault.** The Windows app encrypts them with Windows DPAPI for the current Windows user. A Linux server with `NOD_VAULT_KEY` seals them with that key. A Linux desktop or a server without the key stores them in its private data folder, protected by file ownership and permissions. Nod's browser types a saved login only on a sign-in card, on the exact website it was saved for; the model never sees it, and a saved card is never entered.
- **Feedback is off by default.** It leaves only when an operator configures a collector and you send a report. See [Feedback](#feedback).

## What leaves your computer

| Destination                         | What it receives                                                       | When                                                                                       |
| ----------------------------------- | ---------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Your model service                  | The conversation, tool results and the model's instructions            | Each model request                                                                         |
| The connection service and Composio | App connection state and a connected app tool's call                   | When you use an app                                                                        |
| A direct MCP server                 | The tool call and its input                                            | When you use that server                                                                   |
| Telegram or WhatsApp                | Channel messages and replies                                           | When a channel is configured                                                               |
| Exa, the web search service         | The search words the model wrote, without your name or account         | When Nod searches the web                                                                  |
| A website you open                  | The public URL, any approved step and the page's requests              | When Nod browses                                                                           |
| A connected speech service          | Each recording you send in Nod chat, and the text of each spoken reply | While an OpenAI, ElevenLabs or OpenRouter API key is connected, whichever voice you choose |
| `huggingface.co`                    | A download request for the on-device speech model                      | The first recording without a connected speech service, or **Free voices → Download**      |
| `github.com/amr-ahmed-exe/nod`      | Update check, app version and platform                                 | Windows update checks                                                                      |
| The feedback collector              | The report and any attachments you send                                | Only when one is configured and you send it                                                |

Nod doesn't add your chat text, files, memory or Vault values to an analytics payload because there is no analytics payload.

## Where your data lives

|                 | Desktop app                                            | Source install               | Self-hosted server                 |
| --------------- | ------------------------------------------------------ | ---------------------------- | ---------------------------------- |
| Runs on         | Your Windows 11 computer                               | The local Nod server process | Your server                        |
| Data folder     | `%APPDATA%\Nod\` and the `nod-<id>` WSL 2 distribution | `.local/` and Docker volumes | Docker volumes and its `.env` file |
| Who can read it | You                                                    | You                          | Anyone who administers the server  |

For what Nod stores and for how long, see the [Security review guide](/trust/security-review/#what-nod-stores).

## Conversation traces

The trace switch is for development. With `NOD_DEVTOOLS` set, it stores a turn's request, system prompt, tool calls, reply, provider, model, token counts, cost and fixed error classes in the local PostgreSQL database. The view is at `/api/traces`, and Nod deletes a record 14 days after it is written.

Nod removes known secret values. It can't remove every name, address or identifying detail, so a trace is pseudonymised, not anonymous. A server operator can turn traces off, and the API is unavailable without `NOD_DEVTOOLS`.

- Setting: **Keep local traces**
- Stored in: the local PostgreSQL
- Kept: 14 days
- Sent elsewhere: never

See [Conversation traces](/trust/conversation-traces/).

## Apps and Composio

The default app connection service is Composio, with Zero Data Retention (ZDR) enabled for its project. For covered calls, Composio doesn't write request arguments, response data, or error text to its execution logs. It still stores metadata such as the tool name, time and status, and the access token needed to keep your apps connected. Files, trigger events and tool-search queries have separate retention rules. Nod disables Composio's session sandbox. A custom connection service has its own settings; ask its operator what applies. Nod keeps n8n's hosted connection service as the default because removing it would leave managed apps unable to sign in. Set `NOD_COMPOSIO_PROXY_URL` to use another service.

ZDR doesn't limit the permissions you grant to an app. Nod calls a connected tool directly only to read; a write runs only after you allow its card.

## Feedback

Feedback has no default recipient. Until an operator sets `NOD_FEEDBACK_URL` and `NOD_FEEDBACK_RECEIPT_URL_PREFIX`, **Report bug** says feedback isn't configured and sends nothing. When a collector is configured, a report goes to the recipient the dialog names. It includes a diagnostic report unless you untick it. The report can include recent messages and tool results, with known secrets and recognized personal details masked. It also includes technical details about your setup: operating system version, memory, time zone, the selected model, settings such as quiet hours and spending limits, recent failures, and the desktop startup and update log. Select **Review** to check it before you send. On desktop, the draft can include a screenshot of the Nod window; you can remove it.

A bug report Nod drafts in chat sends Nod's written summary as you see it, without masking, plus the app version and platform. From the card in Nod it also sends the diagnostic report unless you untick it, and you can review it first. Nothing goes until you select **Send report**. You can't send a report from Telegram or WhatsApp.

Your Nod runtime redacts the report before it goes to the recipient the dialog names. It masks the names, addresses, account identifiers, file paths and links it recognizes, and keeps technical values such as versions, error types and status codes. Redaction can miss personal details, so review the report before you send it. Nod omits encoded or structured text when it can't keep that text safe.

See [Report contents and limits](/deploy/troubleshooting/#report-contents-and-limits).

## Memory

Memory notes live in PostgreSQL. They come from what you add in **Settings → Memory**, from **Import**, and from a background learner that reads only your own messages (see [How memory works](/how-it-works/memory/#what-can-write-a-note)). Nod doesn't learn notes from its replies, pages, app data or sent email. The chat model can search notes with a read-only tool; it can't write, delete or change the memory setting.

## Delete your data

- **A memory:** open **Settings → Memory**, select the note, and choose **Forget**. You can also ask Nod to forget something.
- **A Vault item:** open it in **Vault** and select delete.
- **An app:** disconnect it in **Apps**.
- **Everything in the desktop app:** select **Remove all data** in **Settings → Privacy & data**. Nod deletes your profile, its private computer, and unsent drafts, then opens setup again. The app stays installed, and no server data is deleted.
- **A source install or server:** stop it, then remove its data folder and Docker volumes. See [Server operations](/deploy/server-operations/).

On Windows, uninstalling Nod deletes its local profile, saved keys, bots, WebView2 data and private WSL computer. No uninstall deletes server data or revokes provider keys. A connected service may still list Nod until you remove it there. Records held by the connection service or Composio follow their own policies; ask that service's operator to remove them.

:::caution
You can't clear only your chat history yet. **Remove all data** deletes it along with everything else.
:::

## Where this is enforced

[`nod-rs/src/api/traces.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/traces.rs) (local traces) - [`nod-rs/src/api/account.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/account.rs) (model connections) - [`nod-rs/src/api/usage.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/usage.rs) (spending) - [`nod-rs/src/api/memory.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/memory.rs) (memory) - [`nod-rs/src/api/misc.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/misc.rs) (feedback) - [`nod-rs/src/api/vault.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/vault.rs) (saved values)

## Related resources

- [Trust and Vault](/trust/)
- [Conversation traces](/trust/conversation-traces/)
- [Security model and limits](/trust/security-model/)
- [Security review guide](/trust/security-review/)
