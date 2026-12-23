---
title: Localization
description: How Nod writes its own fixed texts in the language you write, and how to add or change one.
sidebar:
  order: 9
---

Nod writes some texts itself, not the model: the reply to `/clear`, the line when a task starts, live status steps, the receipt and the model line under a reply (who answered and why a model was skipped), approval cards (including the sign-in, upload and download cards and what they say when they fail), the browser handoff panel, schedule and background notes and the messages sent to Telegram and WhatsApp, including why a picture could not be read. These follow the language of the owner. This page is for contributors who add or change one.

## How the language is chosen

`nod-rs/src/api/owner_language.rs` decides the language from the owner's own latest messages in the chat, by script and word counts. It makes no model call. The newest message with at least three countable words that clearly leans one way decides. Otherwise the last six messages vote, newest first. If the chat has none, it uses the latest messages in any chat, and otherwise English.

These never count: `/commands`, card and choice answers, briefs from another bot, attachments with no text, code blocks, inline code and lines that look like code. Words with digits, paths, addresses and other technical marks are skipped. The result is cached per chat until a new owner message arrives.

## Where the texts live

Texts are in one JSON file per language, loaded when Nod is built: `nod-rs/assets/locale/en/texts.json` and `nod-rs/assets/locale/ar/texts.json`. `nod-rs/src/api/locale.rs` reads them.

- A key is a dotted name such as `chat.cleared`. Use `lang.say("key", &[("name", value)])`, and `lang.say_n("key", count, &[])` when the text depends on a number.
- Placeholders are `{name}`. A value is inserted as written and never read again for placeholders.
- A plural entry is an object with `one` and `other` in English, and `one`, `two`, `few`, `many` and `other` in Arabic. `{count}` is filled in.
- Labels that come from deeper layers, such as the live status steps and the schedule stop causes, are keyed `step.` or `fixed.` and matched by their English text with `lang.localize(text)`, so those layers stay unchanged.
- The English text stays the same as before unless it was unclear.

Do not translate: error text from a service or model, anything inside a tool result, logs, and the app’s own buttons and menus, apart from the setup screens. Keep the provider’s own words in an error and translate only the sentence around it.

The web app holds its own small strings the same way in `src/web/locale/en.json` and `ar.json`, read through `src/web/lib/chat-language.ts`. A plural entry there takes the same forms, chosen by `Intl.PluralRules` from the `count` value. The server sends the chosen language as `language` in the chat state.

The setup screens use the same files, under `onboarding.` keys. There is no chat yet, so they follow the language of the system or browser: Arabic, shown right to left, or English. Text from shared parts, such as the model picker and account dialogs, and errors from a service stay in English.

## Writing Arabic

Write clear, natural, simple Arabic, not a word-for-word translation. Start a line with an Arabic word where you can, so a phone shows it right to left, and keep Latin names and numbers as they are. Quote strings need no escaping beyond JSON.

## Tests

The unit tests in `locale.rs` check that both files hold the same keys with the same placeholders, that every plural has the forms its language needs, that every key used in the code exists and every key is used, and that the step and cause labels translate with their values. `owner_language.rs` tests the decision, and the chat tests check the `/clear` reply and a delegation line in both languages.
