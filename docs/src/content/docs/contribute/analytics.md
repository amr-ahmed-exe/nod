---
title: Change analytics
description: Why this Rust build has no analytics event catalogue, and what to do if one returns.
sidebar:
  order: 6
---

This Rust build sends no usage analytics. There is no server route that configures a PostHog project, no event name list and no dashboard to update. The frontend still contains an upstream analytics module; without a configuration it sends nothing.

Don't document an event as collected until a server path configures the client in a packaged build and a test proves it is sent.

## If analytics returns

- Put the fixed project and ingestion identifier in server configuration. Never read it from a request, a prompt scenario or a client setting.
- Send bounded values only: a fixed choice, a count, a version, a duration bucket or an error class.
- Keep messages, files, memory text, Vault values, account identifiers, paths, URLs and raw provider errors out.
- Give each switch a default and a stored owner choice. Turning it off stops new sends.
- Update [Analytics](/deploy/analytics/), [Your data and privacy](/trust/privacy/), and the security review together.
- Add a test that a synthetic private value stays out of the payload.

## Related resources

- [Analytics](/deploy/analytics/)
- [Your data and privacy](/trust/privacy/)
- [Checks and tests](/contribute/checks-and-tests/)
