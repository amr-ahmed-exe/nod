---
title: Saved browser sessions
description: How Nod's private browser keeps a sign-in for one bot, and what it does not do with your own browser's sessions.
sidebar:
  order: 8
---

Nod's private browser keeps a profile for each bot, and the main Nod counts as a bot. Every conversation, task and scheduled run of a bot shares that bot's profile, so cookies, site storage and carts that pages set stay for that bot's later sessions and are never visible to another bot. Removing a bot deletes its profile and its cookies.

This build does not copy cookies from your own browser, and it does not save a Vault entry into a profile. A site you sign in to in Nod's browser stays signed in for that bot until the site ends the session or you clear it.

## Three ways to sign in

- **A saved login.** Nod can [sign in with a login saved in Vault](/trust/vault/#sign-in-with-a-saved-login). It asks on a card each time, unless your own message in the request names the website, and it types the login only on the exact website it was saved for. The model never sees the username, password or code.
- **You, through a handoff.** Nod can [hand the browser to you](/use/browser/#hand-the-browser-to-you) for a sign-in, a CAPTCHA or a code sent to your phone. What you type goes only to the page, and the session then stays in that bot's profile.
- **Your own browser.** Nod can't read or reuse the cookies of your own browser. A sign-in there does not sign in Nod.

A sign-in in a bot's profile is not an approval. The server still checks every step that could change something.

## What about Vault?

Vault keeps a login's name, website, username and password, plus an authenticator setup key and cards. The model receives only a name, website and a short hint. The browser tool refuses password, one-time code and card selectors from the model. A saved login is typed only by the sign-in step on the server, never by the model.

You can reveal a saved password or card number in the Vault window and use it yourself.

## Where this is enforced

[`nod-rs/src/api/sign_in.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/sign_in.rs) types a saved login and refuses a different origin. [`nod-rs/src/api/browser_handoff.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/browser_handoff.rs) pauses a turn for a handoff. [`nod-rs/src/api/browser.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/browser.rs) refuses secret selectors. [`nod-rs/src/api/vault.rs`](https://github.com/amr-ahmed-exe/nod/blob/main/nod-rs/src/api/vault.rs) keeps saved entries.

## Related resources

- [Trust and Vault](/trust/)
- [Vault and saved logins](/trust/vault/)
- [Nod's browser](/use/browser/)
- [Security model and limits](/trust/security-model/)
