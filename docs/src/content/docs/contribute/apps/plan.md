---
title: Plan the app
description: Choose a supported interface, authentication method, scope, and maintainer.
sidebar:
  order: 3
---

Choose the provider interface that supports the work your app promises. The Nod server connects apps through MCP servers.

## Choose the connection

| Provider interface          | App definition                 | Private setup                                |
| --------------------------- | ------------------------------ | -------------------------------------------- |
| Remote MCP server           | `type: "mcp"`, plus `mcp.json` | OAuth, access token, or API key              |
| User-supplied n8n instance  | MCP owner endpoint             | Instance address, then OAuth or access token |

A provider with only an HTTP API or a command-line tool needs an MCP server in front of it before Nod can connect it.

A user sees one app card and selects **Connect**. The app chooses its connection method. Users enter only the address or credentials the app needs. Protocol and install details stay under **Connection details**.

## Define useful scope

List the service, accounts, read operations, and write operations the app supports. Add concrete example requests. State required plans, roles, scopes, and provider versions.

One app folder describes one service and one connection method. Choose one documented authentication method for a fixed connection. The existing n8n instance setup supports its two declared methods.

Use the provider's supported MCP server. A connection should not promise operations its interface cannot perform.

## Confirm the provider contract

For MCP, confirm the Streamable HTTP address and read tool schema.




## Plan account setup and maintenance

Use the least access needed for the advertised work. Add a named maintainer and a public contact link. Record provider changes that could require a new version or reconnect.

The read check runs after the user selects **Connect**. It must only verify account access. Never use a write, payment, deletion, message send, or GraphQL mutation as that check.

App metadata, read-only hints, and bundled guides do not grant permission for later calls. Nod applies its normal Trust checks to MCP actions.

## Related resources

- [Build your first app](/contribute/apps/build/)
- [Format reference](/contribute/apps/format/)
- [Trust and approvals](/trust/approvals/)
