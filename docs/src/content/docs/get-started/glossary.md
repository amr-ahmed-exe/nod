---
title: Key concepts
description: The words these docs use for Nod's parts, connections and safety controls, each in one or two plain sentences.
sidebar:
  order: 5
---

This page explains the words you'll meet in these docs. Select a term to read the page that covers it.

## Conversations and work

| Term                                     | What it means                                                                                                                                    |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| [Conversation](/use/chat/)               | Your one ongoing chat with Nod, shown in the desktop and web apps. Engineering pages call it the thread.                                         |
| [Scheduled work](/use/tasks/)            | A schedule and its runs, plus tasks that chat handed long read-only work to. The **Scheduled** page shows them.                                  |
| [Turn](/how-it-works/threads-and-turns/) | One run of Nod's work, started by your message or by a due schedule. Your chat runs one turn at a time; a schedule run uses the same bot thread. |
| [Schedule](/use/schedules/)              | Work that runs at a set time or on repeat, such as every Friday at 5 pm. You set one up by asking Nod in plain words.                            |
| [Background check](/use/schedules/)      | Not available in this build. Nod doesn't watch app activity; only a schedule you set starts a timed run.                                         |
| [Nudge](/use/nudges/)                    | Not available in this build. Nod doesn't read apps on a timer or prepare work in the background.                                                 |
| [Memory](/use/memory/)                   | What Nod remembers about you from what you tell it. You can see and edit it in **Settings → Memory**.                                            |
| [Skill](/how-it-works/skills/)           | The steps for one kind of task, learned by Nod, written by you or added from another agent. A skill never grants permission.                     |

## Nod's computer

| Term                             | What it means                                                                                                                  |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| [Workspace](/use/workspace/)     | Nod's private Linux computer, where it runs commands and keeps files. It never receives your model provider keys.              |
| [Browser](/use/browser/)         | Nod's own web browser, separate from yours and from the workspace.                                                             |
| [Browser handoff](/use/browser/) | When a website needs you, Nod opens a live browser view in chat. You take over, then select **Return to Nod** to hand it back. |

## Connections

| Term                                 | What it means                                                                                                                                                         |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Model connection](/connect/models/) | How Nod reaches a model: a supported provider's API key, a Claude plan sign-in in the desktop app, or an OpenAI-compatible server. A paid provider bills you for use. |
| [Connected app](/connect/apps/)      | An account Nod can use for you, such as Gmail, Calendar or Slack.                                                                                                     |
| [Composio](/connect/apps/)           | The service Nod uses to connect many apps for you. You sign in to each app and choose what it can access.                                                             |
| [MCP](/connect/mcp-api-cli/)         | Model Context Protocol, a standard way for an app to offer tools to an assistant. Notion, Linear and n8n connect through their own MCP servers.                       |
| [Channel](/use/channels/)            | Telegram or WhatsApp, for quick questions, results and approvals. It doesn't share the app's conversation.                                                            |

## Safety and control

| Term                                              | What it means                                                                                                                                                                                                                                             |
| ------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Approval card](/trust/approvals/)                | One-use card for a proposed browser or local-file step, bound to its exact arguments. **Allow once** runs it; **Deny** changes nothing.                                                                                                                   |
| [Approval](/trust/approvals/)                     | Your yes or no to one exact action on a card. It never becomes a lasting rule.                                                                                                                                                                            |
| [Vault](/trust/vault/)                            | Where Nod keeps your saved logins and cards. Windows DPAPI protects them at rest, and so does `NOD_VAULT_KEY` on a Linux server; without that key a Linux server relies on data-folder permissions. The model never sees a saved password or card number. |
| [Saved login](/trust/vault/)                      | A website username and password in Vault, with an optional authenticator key. Nod can type it into its browser on a sign-in card, on that exact website only; the model never sees it.                                                                    |
| [Saved browser session](/trust/browser-sessions/) | Not available in this build. Nod doesn't keep a signed-in browser profile.                                                                                                                                                                                |
| [Uncertain outcome](/trust/outcomes/)             | An approved action that was interrupted, so Nod can't tell if it happened. Nod tells you instead of running it again.                                                                                                                                     |

## Running Nod

| Term                                                  | What it means                                                                                                                    |
| ----------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| [Owner access key](/get-started/install-from-source/) | The secret that opens a local source install of Nod. The access link Nod prints when it starts saves it in your browser.         |
| [Server access token](/deploy/self-host/)             | The `NOD_AUTH_TOKEN` configured on a self-hosted server. Enter it in the web or desktop client to reach that server's assistant. |

## Related resources

- [What is Nod](/get-started/what-is-nod/)
- [Your first conversation](/get-started/first-conversation/)
- [Trust and Vault](/trust/)
- [How Nod works](/how-it-works/architecture/)
