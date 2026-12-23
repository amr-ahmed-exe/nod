---
title: Localization
description: The language of Nod’s menus and buttons, the language of its fixed texts in chat, and how to add or change one.
sidebar:
  order: 9
---

Nod has two languages, and they are independent. The **interface language** is used for menus, buttons, settings and the setup screens. The **chat language** follows what you write and is used for the texts Nod puts in a conversation.

For the chat language, Nod writes some texts itself, not the model: the reply to `/clear`, the line when a task starts, live status steps, the receipt and the model line under a reply (who answered and why a model was skipped), approval cards (including the sign-in, upload and download cards and what they say when they fail), the browser handoff panel, schedule and background notes and the messages sent to Telegram and WhatsApp, including why a picture could not be read. These follow the language of the owner. The rest of this page is for contributors who add or change a text.

## The interface language

The interface opens in the language of the device: Arabic, shown right to left, when the first language of the system or browser is Arabic, and English otherwise. The owner can change it in **Settings → General** under **Language**: **Same as device**, **العربية** or **English**. It changes at once. The choice is kept in a cookie on that device, so the desktop app keeps it when it restarts on another port. It is not part of the account, and it never changes the chat language.

The interface texts are in `src/web/locale/interface/en.json` and `ar.json`, and only the file for the current language is loaded.

- Call `uiText('area.name', values)` from `src/web/lib/chat-language.ts`. Use `common.` for a short label that several areas share.
- A component that calls `uiText` also calls `useInterfaceLanguage()`, so that it renders again when the language changes. Include that value in the dependencies of a memo that holds translated text.
- Call `uiText` while rendering or handling an event. A constant at module level is read before a change, so make it a function or a getter.
- A plural entry is an object with `one` and `other` in English, and `one`, `two`, `few`, `many` and `other` in Arabic, chosen from the `count` value.
- Format dates and numbers with `src/web/lib/date-format.ts` or `Intl` in `currentInterfaceLanguage()`. Arabic keeps Western digits.
- Use logical CSS properties such as `margin-inline-start`. For movement along the line, multiply by `var(--inline-sign)`. Wrap an icon that points along the line in `mirrored()`.
- Text written by the owner, the model or a service keeps its own direction, with `dir="auto"`.

These stay English: app names, descriptions and categories from the app catalog, the text of errors from a service or the desktop app, the contents of diagnostic reports, the privacy notice the server publishes, and the job application rule example, because the server recognizes that rule only in English.

The sign-in page is built twice, once in each language, and `src/web/access.ts` shows the one for the interface language. A screen that uses the chat language, such as a card, takes its texts from `src/web/locale/en.json` and `ar.json` with `chatText`, not `uiText`.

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

Do not translate: error text from a service or model, anything inside a tool result, logs, and product names. Keep the provider’s own words in an error and translate only the sentence around it.

The web app holds its own chat-language strings the same way in `src/web/locale/en.json` and `ar.json`, read through `src/web/lib/chat-language.ts`. A plural entry there takes the same forms, chosen by `Intl.PluralRules` from the `count` value. The server sends the chosen language as `language` in the chat state.

The setup screens use the same files, under `onboarding.` keys. There is no chat yet, so they follow the interface language. Errors from a service keep their own words.

## Writing Arabic

Write simple Modern Standard Arabic that a reader in any Arab country understands, not a dialect and not a word-for-word translation. Use one word for one thing on every screen, and quote a button with exactly its own text. The lists that match what the owner types, such as `cli.words`, `approval-yes.txt` and `schedule-cues.txt`, keep their dialect words. Start a line with an Arabic word where you can, so a phone shows it right to left, and keep Latin names and numbers as they are. Quote strings need no escaping beyond JSON.

## Tests

The unit tests in `locale.rs` check that both files hold the same keys with the same placeholders, that every plural has the forms its language needs, that every key used in the code exists and every key is used, and that the step and cause labels translate with their values. `owner_language.rs` tests the decision, and the chat tests check the `/clear` reply and a delegation line in both languages.

`src/web/lib/chat-language.test.ts` checks the interface files the same way: the same keys, placeholders and plural forms, every key used in the web code, the device default, the saved choice and that the two languages stay independent.
