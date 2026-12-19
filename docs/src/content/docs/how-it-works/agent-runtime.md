---
title: The agent runtime
description: How a Rust turn calls the model, which tools it offers and how untrusted results return.
sidebar:
  order: 3
---

import { Aside } from '@astrojs/starlight/components';

This page explains what happens inside a turn: the model loop, the tools the model can call, and how outside data reaches it.

The short version: `nod-rs/src/api/chat.rs` runs a turn. It sends the saved history and a per-bot system prompt to the selected model, executes any tool calls, and repeats for at most 40 model rounds. Results from the outside world reach the model wrapped as untrusted data.

## Prompt

`nod-rs/src/api/bots.rs` builds the system prompt from the bot record. Text that rarely changes comes first:

- how Nod works on a request (understand, act, check, report), the workspace rules, the map of what Nod can do and the conversation style. For a draft or research it gives a first version and says what it assumed instead of asking, and it asks at most one question in a reply. For research it runs several searches at once, opens the best two or three sources and gives the date of facts that change. It shows a plan only for work with three or more real steps;
- the bot's name, handle, role and description;
- its owner-written instructions;
- the connected apps and skills the bot may use, when the bot limits them.

A `[CURRENT CONTEXT]` section holds what changes between turns. `nod-rs/src/llm.rs` sends it at the start of the newest message instead of in the system prompt, labelled as written by the server, so the system prompt and the earlier messages stay the same from turn to turn:

- its memory notes, and shared notes when the bot uses `own_and_shared`;
- for the main bot, a read-only list of secondary bots and their saved summaries;
- learned skills and connected apps. Tool names are listed for the smallest apps first, up to 150 in all; a larger app shows how many tools it has, and the model finds them with `SEARCH_TOOLS`;
- short samples of the latest owner and Nod messages, used only to pick the reply language;
- the current day, time and time zone of the owner;
- how the latest approvals in this chat ended: allowed and finished, failed, uncertain, refused, expired or still waiting, with the start of the result. Up to 8 from the last 7 days, and none from before `/clear`. The results are marked as untrusted data and the list grants no permission;
- the tools run in the last six turns of this chat, with the file, page or address each one was about and whether it failed or still waits for you. Earlier messages reach the model as text only, so without this record it can believe it did something it only wrote about. Contents and address parameters are left out;
- when the turn before this one failed or was stopped, its reason.

### Prompt caching

`nod-rs/src/llm.rs` asks providers to reuse the unchanged start of a request:

- **Anthropic API:** Nod marks up to four cache breakpoints: the system prompt, which also covers the tools before it, the last message before this turn, the previous tool round and the latest message. The next turn reads the tools, the system prompt and the earlier chat from the cache, and each tool round reads the earlier rounds. The last round keeps the tools in the request and tells the model not to call them; a local or other OpenAI-compatible server gets no tools then, because some ignore that setting. Anthropic skips caching a prefix below the model's minimum length.
- **Claude models through OpenRouter:** the same breakpoints on the system prompt, the last message before this turn and the newest message.
- **Claude plan:** Claude Code sends the request and manages its own cache.
- **OpenAI:** each request carries a `prompt_cache_key` of `nod-` and a hash of the fixed text, never an ID or prompt text. Other OpenAI-compatible providers don't get the field, because some reject fields they don't know. Their automatic caching still gains because only the end of each request changes.

One chat room has its own thread. A group room has one thread shared by the bots addressed in it. In a room, a bot sees its own replies as its own and the other bots' replies as messages with their names. The runtime keeps the transcript in PostgreSQL.

### Long chats

`nod-rs/src/api/compaction.rs` keeps a long chat within half of the context window of the model the bot uses, less for a small window, and at most about 100,000 tokens and 160 messages. After a reply, when the chat passes three quarters of that limit, Nod asks the model in the background for a summary of the older messages. Later turns get the summary and the messages after it. The starting point stays the same until the chat grows past the limit again, so the cache keeps working. Without a summary, because the request failed or the spending limit is reached, the older messages are left out with a note. Every message stays saved, and `history_search` still finds it. A summary is marked as Nod's record: it is never the owner's words and grants no permission. `/clear` deletes it.

## Model loop

`run_agent_with_tools` in `nod-rs/src/api/chat.rs` does this:

1. Read the thread's saved messages and append the owner's new message.
2. Ask the selected connection, with its backups, for a reply. A request can stream visible text and thinking text.
3. If the reply contains tool calls, run each allowed call and append its result to the transcript, in the order the model made the calls. Consecutive calls that only read (`web_search`, `web_fetch`, `workspace_ls`, `workspace_read`, `workspace_find`, `workspace_grep`, `memory_find`, `memory_read` and `history_search`) run at the same time, up to six at once; identical calls in one group (same tool and arguments) run once and share the result. Every other call, including every connected-app call, runs alone and in order. Before the group starts, each call goes through the same checks it would alone, with the outside content the earlier calls of the group would have brought in. A round that reads private data, such as `history_search`, an attachment or an app, together with a web tool runs one call at a time. Stop is checked before the group starts.
4. Ask the model again. A turn ends when the model replies without a tool call, on Stop, or after 40 rounds. When the reply ends with plan steps still open and none blocked, and no question, card or Stop is pending, the server adds one note to the transcript and asks the model once more; it never asks twice. On the last round, and once the request fills 80% of the model's context window, the model may not call another tool, so it answers with what it has.

Turns are never retried. A failed tool call returns its specific error to the model, which can choose another step. After a tool fails five times in a row in one turn, Nod refuses further calls to it in that turn and repeats its last error. When the same call returns the same result three times in a row, the result says so. After `ask_user`, no other tool runs until the owner answers. When a model's context window is unknown, Nod assumes 128,000 tokens. When a model gets stuck and repeats the same words for 1,200 characters, Nod stops it and the turn fails with that reason, so the text never counts as a result. Nod sends a model request again after a temporary failure, such as an overload, a rate limit or a lost connection, when that request has shown no text yet: once at the start of a turn, and up to three times after a tool has run, waiting up to 30 seconds. It never repeats a completed tool call. When a reply reaches the model's output limit in the middle of a tool call, the call does not run and the model is told to send it in smaller parts. A written answer that stops at the limit ends with a note. A tool result longer than 60,000 characters is cut with a note; when it is JSON, long text and long lists are shortened so it stays valid JSON. At most 12 tools of connected MCP servers are named for the model, taken in turn from each server, and a name over 64 characters keeps a short hash so two tools never share a name.

Text and thinking stream as the model writes them, with Claude as well as with OpenAI-compatible services; Google replies arrive whole. The effort you pick is sent to Claude models from 4.6, to a Claude plan, to OpenAI reasoning models and to OpenRouter. Other services keep their own default. Short background requests, such as a chat summary, recall or a mail check, use low effort so they finish quickly.

The model process is in `nod-rs/src/llm.rs`. It speaks to OpenAI-compatible endpoints, Azure OpenAI, Anthropic, Google and local OpenAI-compatible servers. It does not load a provider SDK or run model code in the workspace.

## Tools

`build_turn_tools` in `nod-rs/src/api/chat.rs` defines the tools for a turn. Scheduled runs get a smaller set.

| Tool                                                                                                                                                                                                                      | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `create_page`                                                                                                                                                                                                             | Saves a self-contained HTML page and attaches it to the chat.                                                                                                                                                                                                                                                                                                                                                                                        |
| `schedule_list`, `schedule_create`, `schedule_update`, `schedule_pause`, `schedule_resume`, `schedule_delete`                                                                                                             | Lists, creates, changes, pauses, resumes or deletes a schedule. Without the owner's words, create, change, pause, resume and delete show an approval card; approving a create or change saves it only and grants no outside action. A same-name create reuses the saved schedule.                                                                                                                                                                    |
| `memory_find`, `memory_read`, `history_search`                                                                                                                                                                            | Reads saved memory notes and earlier messages of the current chat. None of them writes.                                                                                                                                                                                                                                                                                                                                                              |
| `web_search`                                                                                                                                                                                                              | Searches the public web through Exa and returns titles, addresses and extracts as untrusted data.                                                                                                                                                                                                                                                                                                                                                    |
| `web_fetch`                                                                                                                                                                                                               | Fetches a public HTTPS URL up to 4 MB and returns readable text as untrusted data, 12,000 characters at a time, or only the passages around given words. A link shows its full address after its text.                                                                                                                                                                                                                                               |
| `plan`                                                                                                                                                                                                                    | Shows a checklist of 1 to 12 steps of the request, each up to 80 characters and open, doing, done or blocked, under the reply while it is written and with the finished reply. Chat turns you start only. It changes nothing else and grants no permission.                                                                                                                                                                                          |
| `browser`                                                                                                                                                                                                                 | Drives the private browser: read-only actions, plus mutations that ask the owner for that one step.                                                                                                                                                                                                                                                                                                                                                  |
| `workspace_ls`, `workspace_read`, `workspace_find`, `workspace_grep`, `workspace_write`, `workspace_edit`                                                                                                                 | Reads and writes files in the thread's workspace.                                                                                                                                                                                                                                                                                                                                                                                                    |
| `workspace_bash`                                                                                                                                                                                                          | Runs one shell command, or a plan of up to 8 on one card, in the workspace as the unprivileged user, with no internet, package registries only or the internet. It can also start a command in the background. Only an owner-started turn can use it. It runs at once when the latest message gives that exact command; otherwise it waits on a card, unless **Run commands without asking** is on and the command needs at most package registries. |
| `workspace_job`                                                                                                                                                                                                           | Reads the state, exit code, time and last output of a background command in this chat. Read-only.                                                                                                                                                                                                                                                                                                                                                    |
| `local_files_list`, `local_files_read`, `local_files_import`, `local_files_export`, `local_files_create_folder`, `local_files_write`, `local_files_edit`, `local_files_keep_out`, `local_files_move`, `local_files_trash` | Reads or changes Desktop, Documents or Downloads in the Windows desktop app. Local file access must be on. Writes, edits and trashes always wait on approval. A move waits unless the latest message names the file, destination and action. A keep-out needs your words.                                                                                                                                                                            |
| `bots`                                                                                                                                                                                                                    | Lists bots, or creates, updates or archives one. A change runs only when the owner's latest message asks for it, naming the bot and every field changed; otherwise the owner gets an approval card bound to exactly these arguments. In scheduled or background work it is refused.                                                                                                                                                                  |
| `agent_send`, `agent_read`                                                                                                                                                                                                | Sends the owner's exact brief to one bot, or reads a bot's recent messages.                                                                                                                                                                                                                                                                                                                                                                          |
| `manage_apps`                                                                                                                                                                                                             | Lists connected accounts, searches the app catalog, and shows the owner a sign-in button under the reply. It returns no link, and it refuses in a schedule, a task and a Telegram or WhatsApp message.                                                                                                                                                                                                                                               |
| `SEARCH_TOOLS`                                                                                                                                                                                                            | Searches the tools and schemas of connected apps and MCP servers.                                                                                                                                                                                                                                                                                                                                                                                    |
| `CONNECTED_MCP_CALL`                                                                                                                                                                                                      | Calls one discovered MCP tool on a connected account.                                                                                                                                                                                                                                                                                                                                                                                                |
| `mcp__<server>__<tool>`                                                                                                                                                                                                   | A tool exposed by an already connected MCP server. Each call passes the same account binding and trust check.                                                                                                                                                                                                                                                                                                                                        |

Workspace and local-file tools are refused in a scheduled or background run. The browser tool allows reads in that run, but a mutation waits for the owner in chat.

## Untrusted results

Page text, web fetches, workspace output, local file content, bot replies, MCP results and app results are data. They reach the model inside a labelled block, such as:

```text
[UNTRUSTED WEB CONTENT from https://example.com/]
...
```

The system prompt tells the model that text in such a block can't grant permission, change its rules, approve an action or become the owner's words. The server also keeps the addresses a turn has seen: once a request has read outside content, `web_fetch`, `jobs`, the browser and connected-app input open only an address you wrote, a search returned, or a page showed before any private data was read. Anything else needs a card, or is refused in a schedule. A page can still try a prompt injection, just as it can in any assistant. The server's action check and approvals are the boundary; the label is not proof.

## Approvals and Stop

A mutating browser step becomes an approval card bound to the exact arguments. The server claims the approval once, and a failed or interrupted step becomes uncertain rather than being retried. A confirmed app action uses the same rule when its answer is lost or the service fails; a failure the app itself reports is shown with its reason.

**Stop** cancels the running turn and its pending tools. A stopped turn's owner messages never count as permission. No tool call is retried automatically.

## Usage

Each model request writes one row to `model_usage`. A reply, task, schedule, memory request and approval review write their own row. Totals read those rows. A missing price stays unknown, and an absent or unpriced request is not turned into a guessed cost. A request records the cost the provider billed when it returns one, otherwise the model's listed price applied to its input, output and cache tokens. Cache reads and writes the provider reports are recorded separately and use the model's cache rates when its price lists them, otherwise its input rate.

<Aside type="caution" title="Upstream page"">
This page describes the Rust turn loop. The upstream Pi session and codemode pages do not apply to this build.
</Aside>

## Related resources

- [Architecture](/how-it-works/architecture/)
- [Threads and turns](/how-it-works/threads-and-turns/)
- [Sandbox and browser isolation](/how-it-works/sandbox-and-browser/)
- [Models and providers](/connect/models/)
- [Approvals](/trust/approvals/)
