---
title: One use, one result
description: Why Nod never runs an approved app action or browser step twice, and what to do when a result is uncertain.
sidebar:
  order: 10
---

Nod never runs an approved action or browser step twice. If it can't tell whether something happened, it says so, and you check before anyone tries again.

## A claim before a confirmed action

When you approve an app action, the server saves the exact action and arguments with a claim. The claim can be used once. A second reply, a reload or a retried request can't run it again.

```mermaid
stateDiagram-v2
  direction LR
  [*] --> Running: claim saved
  Running --> Done: result recorded
  Running --> Uncertain: interrupted or no result
  Done --> [*]
  Uncertain --> [*]
```

| State     | What it means                                            | What happens next                    |
| --------- | -------------------------------------------------------- | ------------------------------------ |
| Running   | The server is running the exact approved action          | Nod waits                            |
| Done      | The action returned a result                             | The task continues from that result  |
| Uncertain | The action may have run, but the result was not recorded | Check the app before another attempt |

**Done** doesn't prove the outside service did what you wanted. The service's result is the result. Nod reports it and continues.

**Uncertain** means the action may have reached the app. Nod keeps the claim and never replays it. Check the app, the order or the account first. A new attempt is a new, explicit request.

## Browser steps

A browser mutation has the same rule. **Allow once** is bound to the page, control and exact arguments shown on the card. It runs once. If the page or control changed, or the bridge answer is missing, Nod refuses the step and does not retry. Inspect the page and ask again.

## Tasks and actions aren't retried

| What                   | If it fails                                                               |
| ---------------------- | ------------------------------------------------------------------------- |
| A task                 | It ends with a message asking you to check what happened, or say continue |
| A tool call            | It isn't repeated                                                         |
| A confirmed app action | It becomes uncertain                                                      |
| A browser mutation     | It refuses or becomes uncertain; it is never repeated                     |
| A model request        | A temporary provider error can be retried for that request                |

## Stop and restarts

**Stop** cancels the running turn and its queued tools. A late approval can't restart them. Stop can't undo anything that already reached an app or website.

After Nod restarts, a confirmed action that was still running becomes uncertain. Nothing that was in progress runs again.

:::tip
When Nod says a result is uncertain, ask it to check: "Did the order go through?" It reads the page or app without submitting again.
:::

## Where this is enforced

[`nod-rs/src/api/approvals.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/approvals.rs) (claims and confirmed actions) - [`nod-rs/src/api/computer_use.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/computer_use.rs) (exact action arguments) - [`nod-rs/src/api/browser.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/browser.rs) (browser steps)

## Related resources

- [Trust and Vault](/trust/)
- [Approvals and the trust check](/trust/approvals/)
- [Vault and saved logins](/trust/vault/)
- [Payments](/trust/payments/)
