---
title: Saved browser sessions
description: Why this Rust build does not keep a signed-in browser profile.
sidebar:
  order: 8
---

This build does not save browser sessions or signed-in browser profiles.

The browser container is a private browser that Nod drives for public pages. It is not a browser you can take over, and Nod doesn't keep its cookies or site storage for a later task. A site that needs a sign-in has to be handled in your own browser.

## What about Vault?

Vault keeps a login's name, website, username and password, plus an authenticator setup key and cards. It does not fill them into Nod's browser. The browser tool refuses password, one-time code and card selectors, and the model is told never to ask for a secret in chat.

You can reveal a saved password or card number in the Vault window and use it yourself. Nod does not copy it to the browser.

## What about a site that needs a session?

Use your own browser. Nod can read a public page without a session. A page behind a sign-in is not part of this build.

## Where this is enforced

[`nod-rs/src/api/browser.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/browser.rs) refuses secret selectors and has no saved-session action. [`nod-rs/src/api/vault.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/vault.rs) keeps saved entries for the Vault window only.

## Related resources

- [Trust and Vault](/trust/)
- [Vault and saved logins](/trust/vault/)
- [Nod's browser](/use/browser/)
- [Security model and limits](/trust/security-model/)
