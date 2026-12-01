---
title: Analytics
description: What telemetry this Rust build sends, and how to keep Nod from sending usage data.
sidebar:
  order: 4
---

This Rust build sends no usage analytics. It has no PostHog project, no product event catalogue and no analytics dashboard. The server does not expose an analytics configuration route, and the desktop app does not load a PostHog client.

The web client still carries upstream analytics code. Without a server configuration, it initializes nothing and captures nothing. Don't treat a source file that mentions PostHog as proof that an event leaves your computer.

## What can leave the computer

| Traffic                        | When                                                                           |
| ------------------------------ | ------------------------------------------------------------------------------ |
| Model requests                 | When you send a message or start a task, to the model connection you chose.    |
| Connected app and MCP requests | When you ask for work that uses that connection, to the service you connected. |
| Channel messages               | When Telegram or WhatsApp is configured, to that service.                      |
| Web search and page fetches    | When you ask Nod to research or open a URL, to that provider or site.          |
| Update checks                  | When the Windows app checks GitHub releases.                                   |
| Feedback                       | Only when you send a report, to the recipient the dialog names.                |
| Conversation traces            | Only when you turn on sharing and configure a trace service.                   |

Nod doesn't add your chat text, files, memory or Vault values to an analytics payload because it sends no analytics payload.

## Settings

**Settings → Privacy & data** shows **Share usage data**. In this build it has no effect. Leave it off. There is no survey, no feature flag and no session replay.

The switch is not a consent record for a future build. If analytics returns, this page and the dialog must name the destination and the events before the switch can be turned on.

## Conversation traces

Traces are separate from analytics. They stay off until you turn on **Share conversation traces** and configure a service. When on, the server sends model requests and replies for verification, after best-effort redaction. See [Conversation traces](/trust/conversation-traces/).

## Related resources

- [Your data and privacy](/trust/privacy/)
- [Conversation traces](/trust/conversation-traces/)
- [Configuration](/deploy/configuration/)
- [Security review guide](/trust/security-review/)
