---
title: Chat with Nod
description: Send Nod requests and files, keep talking while it works, stop it and choose the model.
sidebar:
  order: 1
---

Chat is where you give Nod work, answer its questions and get the results.

Nod keeps one ongoing conversation with you, shared by the desktop app, the web app, and the Telegram or WhatsApp account you pair. A message from your phone is part of this conversation, and a small mark next to its time says where it came from. See [Telegram and WhatsApp](/use/channels/).

Ask what Nod can do and it answers with four to six short lines, each with an example in your terms, says which need a connection or the desktop app, and offers one small task it can finish now. A bare greeting, a chat test or a first message that only sets a language or tone gets the same short offer in the same reply. The list covers only what this build does: research, files and pages in its workspace, connected apps, the browser, schedules and tasks, memory, Telegram and WhatsApp, voice, bots, and local files on the desktop. It says where a missing tool works instead of saying Nod can't.

During your first four messages Nod also acts on what setup learned. Asked what it can do, for ideas or for a first task, it first reads one connected app that its rules allow, such as your recent mail, opens the full thread of each message it names and offers one real open item, without starting it until you agree. Reads follow the usual [approval rules](/trust/approvals/). A bare greeting or a language choice still gets only a short reply and one offer, with no app read.

To change topics, type your new request in this conversation. There is no separate **New chat** page. You do not need to delete data to change topics. To start a clean thread from the chat toolbar, select **Start a new chat**. The previous conversation stays in your history, and tasks, files, connected accounts, schedules and settings stay.

Nod follows your latest clear message's language, spoken or typed, even when your earlier messages or Nod's own notices used another language, including questions, confirmations and connection instructions. This covers tasks too: a task you started in one language reports in the language of your latest message. Answers to approval cards don't count. When your latest message is too short to tell, Nod keeps the language it last used. An explicit language request takes precedence. Your email, websites and other data never set it, and before you've written anything, such as at the start of setup, Nod writes in English. Asking for an email or document in a different language applies to that output; a neutral acknowledgement such as "OK" keeps the preceding language. What Nod reads on websites, in email and in documents comes back translated. It keeps the original wording only in quotes, such as a menu or button name you need to find, with a short translation when the meaning isn't clear. Voice, region, date format and time zone are separate preferences.

The fixed texts Nod writes itself follow the same language: the reply to `/clear`, lines such as "Scout is working on this.", live status steps, the receipt under a reply, approval cards, notes about schedules and background work, and the approval messages Nod sends to your phone. Nod decides from your own latest messages in that chat by their script, with no model call. Commands, card answers, attachments and pasted code don’t count. In a chat with no messages from you yet, it uses your latest messages in any chat, and otherwise English. This covers English and Arabic. An Arabic reader gets Arabic lines with names and numbers kept as written, and right-to-left layout. Error messages keep the service’s own words in English; only the sentence around them is translated. Buttons and menus follow the language under **Settings → General** instead, which is the device's language by default.

## Send a message

Type in the message box and press Enter. Press Shift+Enter for a new line. On a phone, or a tablet without a trackpad, Return adds a new line, and the send button sends. On an iPad with a keyboard, Command+Return also sends.

Pasted text stays literal by default. Nod uses the clipboard's plain text even when the source also offers formatting. Line breaks, indentation and Markdown-looking characters such as `*priority*`, `# call` and `<u>text</u>` stay as written in the composer, the sent message and Nod's request. If plain text in the same paragraph would change it, such as a `!` before a link or a `*` that pairs with italic text, the sent message adds backslashes: before that `!`, or before every `*`, `_`, `~` and backtick in the paragraph's plain text. A web or email address typed directly against formatting is sent as a link, such as `<https://example.com>`. An unsent pasted draft keeps them after a reload.

Messages can contain up to 100,000 characters. Some emoji and symbols count as two characters toward this limit. If your text is longer, the composer keeps your draft and asks you to shorten it or attach the content as a file.

Use the formatting toolbar to add underline, links, and other formatting to typed or pasted text. To link a selection within one paragraph, paste a single URL beginning with `https://` or `http://`. Code stays literal, including text that looks like a link or a code fence.

- **Attach files.** Select **Attach files**, press Command+U on Mac or Ctrl+U on Windows and Linux while writing a message, paste an image or drop files anywhere in the conversation. Each file stays inside the composer while it uploads. Select it to open the same file viewer used for sent attachments, or retry or remove a failed upload. Each file can be 16 MB or smaller. Nod gets a copy in its [workspace](/use/workspace/), and the model gets the file's name and path. A model that can see pictures also sees an image you attach or paste, shrunk to at most 1,568 pixels and stripped of its camera and location data. If your model can't see pictures, Nod goes to a backup that can or says so. Each picture shows as a small preview with its name as alt text, and **Remove** takes it out before you send. See [Images](/connect/models/#images).
- **Reply to a message.** Hover over a message and select **Reply**. On touch screens or in a narrow chat, hold or right-click the bubble to open **Reply**, **React** and **Copy**. You can also focus a message and press Shift+F10. Replies show a formatted excerpt in the composer and sent reply. Select it to jump to the original message, then select **Return to previous position** to go back. To see the time inside the bottom-right corner of a bubble, hover over the message, focus one of its controls, or tap its text.

Your unfinished draft stays on this device for your account and conversation. After a reload, Nod restores its text, reply target, and available uploaded files. It checks saved files before you can send them. If a check fails, select **Retry** or remove the file. An interrupted upload needs the original file again. Private entry values and recognized verification replies are excluded. A file that exceeds the limit is rejected individually; other valid files stay attached. Removing an uploaded draft file offers **Undo**.

Unsent files become eligible for cleanup 24 hours after upload or their last successful renewal. Existing unsent uploads get a fresh 24-hour grace period on the first upgrade that adds cleanup. Keeping the draft open renews its files every five minutes. Returning to the app or restoring a draft checks and renews them again. Removed files stop renewing. You can still renew or send a file until cleanup starts deleting it. After that, attach it again from your device. Sent attachments and files Nod publishes are kept.

Select a passage in a message, then **Reply to selection** to quote it. Selected passages keep their exact text, including literal symbols, and stay separate from your own message. Select a reply quote to visit its source. **Return to previous position** restores your reading position. Copy controls on code blocks and tables copy only that block. Table content pastes into spreadsheet cells. Message Copy includes formatted text where the clipboard supports it. **Copy Markdown** copies the source text.

Select **Search chat** to search stored messages in the current conversation. Search shows up to 50 recent matches, with the sender, date and highlighted text. Use the arrow keys to move between results and Enter to open a message. Escape closes search and returns focus to the control you used before opening it. Press Command/Ctrl+K outside an editor to open pages, files, and tasks. In the desktop app, Command/Ctrl+F opens conversation search outside an editor.

Nod loads earlier messages automatically as you scroll toward the top and keeps your reading position. Select **Back to latest** above the message box to return to the newest message.

A reply grows in place while Nod writes it. The same message stays on screen from its first word until it is saved, so your text selection and scroll position survive the end of the reply, and nothing flashes or fades in again. Only the paragraph, list or code block being written is laid out again as text arrives. Text that comes in bursts is released over a few frames; with reduced motion on, it appears as it arrives. If you scrolled up to read, the reply keeps growing below you and you stay where you are.

Action confirmation cards show the action status after you answer. [Usage](/use/spending/) shows the recorded action results.

### Commands and files

The empty message box says what the two menus are for: **Type / for commands, @ for bots and files**. On a narrow screen the hint is shorter: **/ commands, @ bots and files**. The hint goes away as soon as you type. Both menus filter as you type, work with the arrow keys and Enter, Tab or a tap, and close with Escape. Names and descriptions in any language, including right to left, line up correctly.

Type `/` at the start of an empty message to open the commands:

| Command         | What it does                                                                                                                                                                                                                                                                |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/clear`        | Fills the box with `/clear`. Send it to start a fresh chat. Tasks, files, accounts and memory stay. See [Start a fresh chat](#start-a-fresh-chat).                                                                                                                          |
| `/<skill name>` | One entry for each [skill](/use/skills/) that is turned on. **Your skills**, the ones you added and the ones Nod learned, come first, then **Built-in skills**. Choosing one sends "Use my skill “name” now." as your message. The reply follows the language you write in. |

An empty `/` shows `/clear`, all your skills and the first six built-in skills, with a line such as **Type to search 31 more** for the rest. Type a name or a word from a description to search everything, still with your skills before the built-in ones. Skills are listed in the main chat. A bot's chat lists `/clear` only. A skill that is off, or that Nod stopped using until you approve it, is not listed.

Type `@` to open the other menu. It has a **Bots** section in the main chat and a **Files** section with your recent files from Artifacts and the files in this chat. Choosing a bot adds it to your message as a tag. Choosing a file attaches it to the message, the same as the attach button. Both menus are announced to screen readers as a list that belongs to the message box, with the highlighted entry read out as you move with the arrow keys, and on a phone they stay inside the visible part of the screen when the keyboard is open.

## Send an audio message

Press and hold the microphone beside the send button and allow microphone access. Release to finish recording, then select **Send**. You can also press Ctrl+D to start recording, then press it again to stop into preview. The shortcut does not send the message or replace an existing preview. To listen first, select **Preview**. You can discard the recording before sending. Recordings can be up to five minutes long. They stay in this window until you send them and are not restored after a reload.

Recording works without setting up a voice provider. Nod turns each recording into text with the first connected service in this order: OpenAI, ElevenLabs, OpenRouter. Each one needs an API key. A ChatGPT or Claude subscription alone doesn't include transcription, and Nod skips a connection marked as needing attention. Nod picks one service before it sends the audio, and a failed request doesn't go to another service.

Nod uses `gpt-transcribe` on OpenAI, `scribe_v2` on ElevenLabs and `openai/gpt-transcribe` on OpenRouter. You can't change the transcription model. Your chat model and the voice you choose for replies don't affect it.

Without a connected service, Nod transcribes on the computer that runs it. The first recording downloads the speech model, about 290 MB. You can record and preview while it downloads. Send waits until the model is ready; **Cancel sending** keeps your recording and caption. If the download fails, send again to retry.

:::caution[A connected speech service gets your recordings]
No setting keeps transcription on your computer while an OpenAI, ElevenLabs or OpenRouter API key is connected. To keep recordings local, disconnect those keys before you record.
:::

Right-click the microphone to choose an input. Before you grant browser access, the menu only offers **Allow microphone access**. Device choices appear after access is granted. With the microphone focused, press Shift+F10 or Alt+Down to open the same settings. Nod remembers your choice in this browser. If that microphone is disconnected, Nod uses your system default.

Your message shows the recording and any caption you typed, but not the transcript. Your chat model gets the transcript and the caption. No model in this build listens to the recording itself. If sending fails, your recording and typed text remain available.

In **Settings → Voice & audio**, open **Voice** to search available voices and compare samples. Changes apply immediately; a failed save restores the previous choice.

**Spoken replies** sets when Nod adds audio to a chat reply:

- **Auto** and **After audio** speak only the reply to a recording. Both work the same way in this build.
- **Always** speaks every chat reply.
- **Off** speaks none.

Asking for a spoken reply in a message doesn't change this setting. Task results, schedule results, and messages in Telegram and WhatsApp stay written. Nod speaks up to the first 4,096 characters of a reply. If the voice service fails, you get the written reply without audio and without an error. Select **Play audio** to listen; replies don't play automatically.

The **Microphone** control uses the same device preference as the chat composer. Select **Allow access** before choosing a device. Nod only requests permission when you select that action. Recording audio messages doesn't require setting up a spoken-reply voice.

**Automatic** uses the first connected service in this order: ElevenLabs with the first voice in your account, OpenRouter with Sarah, then OpenAI with Coral. These voices are multilingual, so they speak the language of the reply. This default can change when your connections or your ElevenLabs voices change. To keep one voice, select it in the picker. Select **Automatic** to go back. Your chat model stays unchanged. Cloud speech uses the provider's credits; a chat subscription alone doesn't include it.

Each recording is limited to five minutes and 25 MB. Sent recordings stay saved in the conversation.

Existing speech connections make their voices available in the picker. Open a provider under **Connections** or **More voices** to manage access. Connect OpenRouter with an API key for ElevenLabs and Kokoro voices, or connect ElevenLabs or OpenAI with an API key. OpenRouter doesn't need a separate ElevenLabs key. OpenAI speech requires API access, separate from a ChatGPT plan. Connecting a provider returns you to the chooser without selecting a voice for you.

A direct ElevenLabs connection brings in voices saved in your account. Give the key Text to Speech, Speech to Text, and Voices read access. Select **Browse voices** to add or create voices on ElevenLabs, then **Refresh voices** to see them in Nod. Saved keys have a **Disconnect** action. Samples and replies use the selected provider’s credits.

ElevenLabs and OpenAI voices are multilingual: they speak the language of the reply. Kokoro voices have a specific language, shown beside their name. Through OpenRouter, Kokoro offers English, Spanish, French, Hindi, Italian, Japanese, Brazilian Portuguese and Mandarin Chinese. Choose a specific voice to keep it across replies, or **Automatic** to follow the conversation language. Changing a voice doesn't change the language Nod writes in.

OpenAI voices use `gpt-realtime-2.1-mini` through OpenAI's Realtime API, because OpenAI [shuts down its earlier speech models](https://developers.openai.com/api/docs/deprecations#2026-10-01-text-to-speech-models) on January 6, 2027. The OpenAI project behind your key needs access to that model. The model is instructed to read the text word for word, but it is a conversational model, so the audio can occasionally differ from the written reply. OpenAI speech is saved as WAV, which is larger than the MP3 files from other cloud voices, and generation stops after 90 seconds or 50 MB. When OpenAI refuses a voice sample, Nod shows OpenAI's reason. The Realtime API doesn't offer Fable, Nova or Onyx. If you saved one of them, **Voice** says it is unavailable and spoken replies use **Automatic** until you choose another voice.

:::caution[Free voices don't speak yet]
This build has no on-device reply voices, so spoken replies need a connected ElevenLabs, OpenRouter or OpenAI API key. The picker still shows **Free voices**, but **Download** gets only the transcription model, about 290 MB rather than the 180 MB it names, and adds no voice.
:::

## See visual answers

When a visual makes an answer easier to understand, nod can include images, maps, flight itineraries and comparisons, seat plans, booking summaries, diagrams, or charts.

Each visual appears as a single preview. Hover over it or focus it with the keyboard to reveal its expand control, which stays visible on touch screens. Select that control to inspect it in the file panel. Nod delivers each result with its matching card and keeps the text for context, caveats and sources. A self-contained card can be the whole answer. Nod adds text for useful context or caveats instead of announcing the card or repeating its contents. Supplied sources and freshness details remain available inside the card. Nod can capture a page it visits and include the screenshot with its answer; select the image to inspect it in the file panel.

When the file panel has more than one file, select the filename at the top to switch files. You can also use the previous and next buttons.

When nod suggests apps to connect, it lists up to three below its message, each with a **Connect** button. Connect starts sign-in right there in the chat, the same as the email step in onboarding. If the app list fails to load, select **Try again** below the message. If catalog access is unavailable, select **Open Apps** to see the available connections.

Location cards pair a numbered overview with a list of places. Select a marker or place, then **Open in Maps** to open its marked location in OpenStreetMap. Select **Map** to load the selected place's street map in chat, or **Overview** to return to relative positions. Maps load only when you choose. With a marker or place focused, use the arrow keys to change selection. A place's **Source** link opens its supplied reference separately.

When you ask for flights, Nod searches Google Flights, usually within seconds, and shows its picks in one card, with the recommended option first. Prices are totals for all travellers, before bags and seat fees. A price marked ≤ is an upper bound: Google listed no family fares, so children and infants were priced as adults. Nod books in the browser when you ask it to.

Flight cards group each journey's date, flight number, route, and times. A different arrival date stays beside the destination. A known price shows beside the carrier, for a booked trip as well as an option. Booking references stay under **Details**. Details also contain terminals, baggage and source links when available. Connection airports, technical stops, airport changes and self-transfers stay visible. Missing information is never treated as proof of a nonstop flight or a protected connection. An itinerary overview shows the reservation as recorded. Ask for a status or check-in update when you need current information.

Seat plans group the supplied rows by cabin and deck, preserving different layouts, aisles and empty positions. The coverage states whether the source shows the whole aircraft, a cabin or selected rows. Each plan refers to one flight or aircraft configuration. The view is schematic; nod can show the original image when exact geometry matters. Inspecting a seat doesn't reserve it or confirm its availability.

Venue cards can include photos, review summaries with their source rating and review count, and notes such as access or cancellation conditions. A card shows its first two facts and, when one is listed beyond them, the price; **See details** opens the rest, the rating and the notes. For a proposed booking with a source link, **Check on** followed by the website's name opens the option there; confirmed, pending or cancelled bookings with a source link show **View booking** instead. Comparisons keep each venue's details together. A proposed booking stays an option until nod has evidence of confirmation.

Diagrams show each step with its details and label the connections between steps. Select a step to read its details and connections in full.

Charts use bars for comparisons, lines for trends, and pie or donut charts for parts of a whole. Hover, select, or focus a category or point to inspect its values. With a point focused, use the arrow keys to move through the data. A chart request stays focused on its data and any gaps. Ask for a forecast or an explanation of the numbers when you need further analysis.

Nod checks every card before it shows one. A card must fit in 24 KB, use only public HTTPS links, keep its text short, and match its type: a comparison needs one value per column, a diagram's steps need unique ids and connections between existing steps, a chart's lines share their labels, a booking's rating cannot exceed its scale, and a connecting flight describes each change. A card with any problem is dropped, and the model is told every problem so it can send a corrected card. In an options card, a link the model wrote in another field of an item (such as the subtitle) moves to the item's own link when it is a public HTTPS address, and is refused with that reason when it is not. Every item Nod finds for you carries its own link and its date or deadline, and says unknown when the page does not show one. Nod uses plain text for advice, explanations and one or two simple items.

Cards, images and other files stay in Nod's chat. Telegram and WhatsApp receive only the text of a message, without the card's details.

## Listen to audio

Audio attachments play directly in chat. Select **Play audio** to listen, then **Pause audio** to pause. Starting another attachment pauses the previous one.

The waveform shows the sound in the file. Click or drag along it to move backward or forward. With the waveform focused, press the Left or Right arrow key to move five seconds.

Select the speed button to cycle through 1×, 1.25×, 1.5×, 2×, and 0.75×. Select **Download** to save the file.

For large files or formats whose waveform your browser can't read, the player shows a seek track instead. Playback remains available if your browser supports the audio format.

## Keep talking while Nod works

The message box stays open while Nod works, so you can send another message at any time. A status line beside the animated Nod mark always shows what's happening:

| The line says                                                           | What it means                                                                                                                                                                                 |
| ----------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A rotating word, such as **Joining the dots…**                          | Nod is working but hasn't named a step yet. It appears the moment you send, while Nod prepares your request or for the first minute it waits on your model. Screen readers hear **Working…**. |
| A short line about your request, such as "Checking the weather in Brno" | A small model's summary of your message, about a second after you send it in the app. It takes the rotating word's place until Nod names its own step.                                        |
| A step, such as "Comparing flight prices"                               | What Nod is doing now. A label after it, such as **· skyscanner.net** or **· Running code**, names the app, website, MCP server, local files or kind of work involved.                        |
| **Using Gmail** or **Using Slack**                                      | A tool is active without a more specific step. Nod names the app, website, MCP server, or local files it is using.                                                                            |
| **Running code** or **Searching the web**                               | Nod is running code or a command, reading or writing files, searching or reading the web, using its browser, or working with helpers.                                                         |
| **Searching “cheap flights to Oslo”** or **Reading skyscanner.net**     | Nod is searching the web for those words or reading a page from that site.                                                                                                                    |
| **Waiting for** and your model's name                                   | Your model has sent nothing for a minute or more. Slow and local models can take minutes.                                                                                                     |
| "Gemini 3.8 Flash failed, trying again (1 of 3)"                        | Your model returned an error, such as being overloaded, and Nod is sending the same request again. The line moves on when the model answers; if the last try fails, Nod says so.              |
| **· 3 min** at the end                                                  | Nothing new has happened for that long. Slow models and websites can take minutes; **Stop** ends it.                                                                                          |

While an OpenCode step or a command waits on its card, the line says Nod is waiting for your approval.

The line describes the work instead of showing internal tool names. When Nod hasn't named a step, it names the app, website or kind of work that's active, or the model Nod is waiting for. It never counts seconds or guesses when Nod will finish. When Nod answers, the answer takes its place. It clears when Nod asks you something or stops, and hides while the app reconnects. A failed send clears the line and shows an error. Steps come from Nod's own short descriptions, which appear as soon as Nod starts the tool they describe, and, when your model shares a summary of its reasoning, from that summary's heading, such as "Researching Málaga travel ideas".

In the web and desktop apps, a small model from your model's connection writes the short line about your request. When you answer Nod's question, it also gets that question. The line stays until Nod names a step, shares a reasoning heading or retries, with the active app or kind of work beside it. It is never posted as a message, never reaches the model doing the work and never claims a result. Messages that go to a task and replies to an approval get none. Nod skips it past your monthly limit, or when your connection has no small model with a known price. Each line is one small model request, shown in Usage.

After an operation finishes, the line keeps up to four recent operations, with the newest first. Their details start closed for each turn. Select the line to show or hide them. The current activity stays visible. An operation without its own step gets a label. A web search names what it searched and a page read names its site, such as **Searched “cheap flights to Oslo”** or **Read skyscanner.net**. Nod loading its own tools and guides isn't listed. The list covers only the current work. It clears when a new request starts or when Nod reads a message you sent while it worked. It uses saved activity records and needs no extra model request.

![Expanded recent activity below the current step and above the message box.](../../../assets/screens/chat-recent-activity.png)

While Nod replies, the line follows only the work on your messages. A question from a task or schedule shows on the small line above that question. When Nod isn't replying, the line shows an open task instead: its title and current step, or that it needs you. Select it to open the task. Meanwhile, the line above an earlier question from that task shows only the task's name. A badge on Nod's avatar counts the open tasks the line doesn't show; select it to open Nod's panel with all its tasks. While anything works, the message box says **Send another message to Nod…**. See [Tasks](/use/tasks/).

### Send more while Nod works

When you send a message while Nod works, a second line says **Got your message. I'll read it after this step.** Nod reads it before its next step and answers it. When Nod reads it, the recent list starts over, and about a second later a small model writes a short line about that message, as it does for a new request. If you send several messages, Nod reads them one at a time so each gets its own answer. If other messages come between your message and the answer, the answer quotes the message it answers.

![Nod's status line reads "Comparing flight prices · skyscanner.net · 2 min", with "Got your message. I'll read it after this step." below it, after a follow-up message.](../../../assets/screens/chat-live-line.png)

### Feedback during long tasks

For longer tasks you request, Nod looks for a small useful part it can check before collecting everything or preparing the final output. This rule applies with any tool or source. A partial result must help you act or decide on its own and be worth an interruption. Nod weighs urgency, missing context, and recent messages. If related checks could change the result's meaning, Nod finishes those checks first.

Nod sends the first result that meets these conditions as soon as it is ready, then continues the full request. It follows your delivery instructions. Later related findings arrive together. Each partial result states material limits and checked coverage.

Routine activity stays in the live line. Time passing alone does not trigger another message. If no useful result is supported, Nod keeps checking. The status line continues while work remains.

### The plan

For work with three or more real steps, Nod can show a short checklist under its reply while it works. Each step is **Not started**, **In progress**, **Done** or **Blocked**, and the list updates as Nod goes. The list is only there while Nod works. Its current step is marked and finished steps are quieter. When Nod finishes, the last check mark shows for about a second and then the list folds away without leaving a gap; with reduced motion it just goes. While a card waits for you the list stays. After a failure or **Stop** it folds too. The steps are not lost: they are inside the line under the reply (see [What Nod did](#what-nod-did)), and when a step is still open the line says how far Nod got, such as **3 of 5 steps done**, next to **Continue**. An old chat shows only that line. A step that was in progress when the reply ended is saved as **Not started**. The list is for you to follow along: it changes nothing and gives Nod no permission to act. If Nod ends its reply while steps are still open and none is blocked, the server asks it once, in the same run with everything it has already read and done kept, to finish them or mark them blocked. Both answers stay in the reply. It doesn't ask when a question or a card of that request is waiting for you, or after you press **Stop**. Screen readers are told politely when a step starts or finishes.

### What Nod did

Under a reply that used tools, one quiet line sums up the work in plain words, such as **Searched the web, read 2 web pages, changed a file. 1 step failed.** A failure and anything that waits for your approval show in the line itself. Select the line to see the plan's steps, if Nod made a plan, and each step it took, with the page, file or search it was about. The server writes it from its own record of the tools, so it can't claim work that didn't happen. It names a connected app, such as LinkedIn, when the step used one, and never an account name or address. It shows no tool names, commands or the content of messages. A failed step also shows its cause in the service's own words, up to 160 characters, with secrets removed, for example that the old text was not found in a file. For a web page, an app or a browser, it shows only an HTTP status, because their text comes from outside Nod. Nod sees the same cause in its next turn. A failure an app reports in its reply counts as a failed step. It describes the turn as it ended: an approval you give later doesn't change it.

### When Nod stops

Work ends with an answer, a question, or a short message saying what stopped it. A schedule, or a task Nod started on its own, also tells you by name when it fails. When you only share context, such as a routine, Nod can save it without replying.

In the web and desktop apps, if Nod cannot recover from a context error, a small banner offers **Restart chat**. Select it, then send your request again. Nod starts with fresh model context. Your messages, files, saved memory, connections and independent tasks stay. Earlier messages remain available through chat search. Restart does not repeat the failed request or any action it started.

After a request fails or you stop it, a **Continue** button appears when Nod did some work first, or when you stopped it. After a model failure it is the first button in the notice about the failed request, before **Try again**; after a stop it sits above the message box. Select it to send a normal message that asks Nod to carry on from what is left without repeating the steps that finished. When an action failed partway or its result is uncertain, including an app action whose answer was lost and so may have run, the message says to check it first. The details go to Nod separately, as data from the earlier request, so a page can't put words in your mouth. Nothing continues by itself. The message names no address or command, so it doesn't approve any action; Nod still asks as usual.

The banner appears only after automatic recovery fails and the chat has stopped. It is hidden when you start another chat request. Connection, access and quota errors keep their specific error and recovery steps.

In the sidebar, the Chat item shows a moving dot while Nod works and a solid dot when it's waiting for you.

### In Telegram and WhatsApp

Nod shows no progress in these apps. Telegram shows **typing…** only just before the reply arrives. See [While Nod works](/use/channels/#while-nod-works).

### When a request becomes a task

Reply to a task's message to continue that task. A message without a reply target goes to the main chat. If it clearly changes an existing task, Nod sends your message to that task. If the target is unclear, Nod asks which task you mean.

Nod keeps quick answers, simple lookups and status questions in chat, including flight searches. It starts a saved task for substantial work, including multi-step work it can finish in one sitting, such as research across sources, checked comparisons or report creation, and for an outside wait, such as a person, a reply or an action elsewhere, or work you ask it to track. You don't choose an execution mode: Nod starts the task itself. Browsing a website, signing in, paying or using a desktop app always runs as its own task, so two requests never mix. Quick web lookups stay in chat. A new independent request while other work runs starts its own task, and each task keeps its goal; send a correction or a related update to the existing task by replying to its message. You can discuss other work while a task runs. Updates may wait for the current step to finish. Different tasks can continue in parallel. See [Track tasks](/use/tasks/).

## Notifications

Choose **Enable notifications** after the first introduction, or turn them on in **Settings → Notifications**. **Not now** dismisses the offer. Nod only asks your browser for permission after you choose to enable notifications. If you block the request, allow notifications in the browser’s site settings before trying again.

If your browser resets or blocks permission, the switch turns off. Once your browser allows requests again, turn on **Notifications** in **Settings → Notifications** to ask for permission. The switch stays off until permission is granted. Dismissing the request leaves it off; you can try again with the same switch. When enabled, **Send test notification** lets you check delivery.

On desktop, Nod notifies you of a new reply while its window is not in front, is minimized or is closed to the tray.

On desktop, enabling notifications sends a confirmation. If it does not appear, allow Nod in your computer’s notification settings and check Focus or Do Not Disturb.

Notifications use Nod's name and icon. In the web app, they announce a new reply without showing its contents. Keep the Nod tab open to receive them while it is in the background. Select a notification to return to its message. Ordinary browser tabs may also show the browser’s name; the operating system controls that attribution.

When you return to Chat with unread replies, a **New messages** divider marks where they begin and Chat opens there. It stays for that visit, even after you reach the latest reply and clear the unread badge. Selecting a notification still opens that specific message. Switching to another window or tab and back keeps your place. Replies that arrived while you were away get a **New messages** line and stay unread until you scroll, click, type or send. Replies arriving while you are at the bottom of the open window do not add a divider or move you away.

The web choice applies to this account in this browser. Turning it off does not revoke the browser’s site permission. Quiet hours apply to web and desktop notifications.

## Answer Nod's questions

When a task needs a decision, an approval or your help in its browser, it asks and waits. Reply to its question to continue the session that asked. Other tasks can keep working. A question from a task or a scheduled run has a small line above it with the name of that work and a pink dot while it waits for you. After you answer a scheduled run, the line shows a pulsing dot and the current step while the work continues. After you answer a task, the task's progress shows at the bottom of the chat instead, and the line keeps only the task's name. For a task, select the line to go to its card. For actions that need a yes or no, see [Approvals](/trust/approvals/).

For a question with a few useful answers, Nod shows the question as a card with its choices, each marked A, B, C, one line each. Select a choice to send it as a reply to that question, even when a newer question appears below it. When Nod says you can pick one or more, select every choice that fits, add your own in **Type your own answer** if you like, then select **Done** or press Enter.

To answer in your own words, type in **Type your own answer** at the bottom of the card, then press Enter or the send arrow that appears; on a card where you can pick several, press Enter or select **Done**. To attach files or write at length, reply to the question from the message box instead. After your answer is sent, the card keeps only what you chose or wrote, in place of a separate reply. An answer with a file or a voice recording appears as your own message below the question instead. Stopped or replaced questions no longer offer choices. Telegram and WhatsApp show the choices as a numbered list; answer there with a number or the exact text of a choice.

An approval appears as a card with a short title and the exact action. In web and desktop, choose **Allow once** or **Deny**. In Telegram, use the two buttons or type yes or no; WhatsApp uses a written reply. A connected app card needs its button or a reply to its own message. The card is single use. A browser step whose page or control changed is refused, not retried.

Nod doesn't ask for passwords or card numbers in chat. Vault stores them for you but doesn't fill Nod's browser. Use your own browser for a sign-in. See [Vault](/trust/vault/).

## Start a fresh chat

Send `/clear` as a text message without attachments or a recording to start fresh chat context and a clean view. This command works in the web and desktop apps, without a model connection. Telegram and WhatsApp have no `/clear`.

Nod stops work in the main chat. Independent tasks keep running, and saved task and schedule instructions stay valid. Files, apps, Vault, memory, schedules and settings stay. Previous messages remain available in chat search. The next message starts with fresh model context; automatic related-chat recall also starts at this point.

Nod has one main chat. `/clear` does not create a second conversation or delete previous messages.

## Stop Nod

While Nod works, the status line under the chat shows its work on your messages. When Nod isn't replying, it shows an open task, and a badge on Nod's avatar counts the other tasks.

While the message box is empty, **Stop** appears beside the send button while Nod is replying or a task you started from this chat is open and working or waiting for you. Select it to stop both. The send button stays in place and becomes available when you type a message.

In the main chat, Stop ends the running reply, cancels queued messages and open questions, and stops every open task started from that chat, including the tasks you gave bots and all their parts. In a bot's chat, it stops that bot's reply and that bot's open tasks. Other chats, rooms and schedules stay as they are. Stopped work writes nothing more and no summary follows. In a room, Stop also keeps the bots that have not answered yet from starting, and it ends work the bot handed to another bot. To stop only one task, open its preview and select **Stop**. Your schedules stay configured. Stop can't undo something that already happened, such as a file it already saved.

A request you stop, or one you started whose model request fails at the provider, stays in the chat, but Nod doesn't pick it up again on its own and your words in it no longer allow an action. To continue it, select **Continue** or ask again. See [Stop and failures](/how-it-works/threads-and-turns/#stop-and-failures).

You can also tell Nod in the main chat, for example "stop everything" or "stop the hotel search". Nod stops every task, scheduled run and app check, or only the task you name, and tells you what it stopped. Nod reads your message after its current step. For an immediate stop, use the Stop control. You can't stop work from Telegram or WhatsApp.

When a run you started stops on an error or on your spending limit, Nod tells you what failed in the main chat or as a reply to the affected task. For a failed agent model request, Nod shows the provider and model that handled it, the service's specific reason and status, and useful details after removing secrets.

The failure links to **Settings > Models**. You can check the connection or choose another model there. A connection or stream failure also keeps the available cause and request phase. It does not establish whether a provider outage or your network caused the failure. When Nod records a failure for your model, the provider's reason also shows above the message box, and automatic work on that model waits. Failures Nod retries on its own, such as an overload, aren't recorded. After your message fails at the model, and while a failure is recorded, a notice above the message box lets you switch to another connected model or try again with the same model. Both buttons send your last message again when it failed at the model and was plain text. A message with attachments, a reply or a card answer isn't sent again for you, so send it again yourself. You can still start a new request yourself. See [Models](/connect/models/) for recovery details.

Nod can also end a run after five repeated failures for the same tool. These include invalid input, unavailable tools, and failed approval or action checks. A successful call resets that tool's count. Nod keeps the last specific cause, so you can see what stopped the work. Approval checks still apply when you ask again.

If the service reports an oversized tokens-per-minute request, the error keeps its requested and allowed token counts and suggests shortening the conversation or choosing a model with a higher limit. If a daily quota error includes a retry delay, Nod gives you an approximate wait time. A per-minute quota error, such as a free tier's limit on input tokens per minute, names the limit and the approximate wait time when the service gives one, and suggests waiting, shortening the conversation or choosing another model. For an account or workspace usage cap, wait for the limit to reset or check its settings; a workspace admin may need to raise it. Nod's next turn knows what went wrong.

If Nod restarts during a run you started, that run fails and Nod posts an interruption notice. The notice says nothing was sent, submitted or deleted when the run hadn't started an outside action since your last message. Otherwise it asks you to check that action before you continue. Reply to continue. Nod never repeats failed or interrupted work on its own. Saved tasks and waiting questions survive a restart.

If Nod may have sent or changed something, verify the result yourself or ask Nod to inspect it before continuing. Don't make a new attempt while the result is unclear.

## Choose the model

Open the **Settings** page, then **Models** to choose the model Nod uses from your connected providers. See [Models](/connect/models/).

## Adjust the sidebar

On a wide screen, move your pointer near the sidebar's right edge to reveal its middle button. Select it to expand or collapse the sidebar. You can also Tab to the button; on touch screens, it stays visible.

## On a phone

A phone, and any window narrower than 760 pixels, works like a messaging app. Each screen fills the width.

- **Chats** is the first screen. It lists Nod, each bot and your rooms, each with its picture, name, the start of the last message, the time and a dot when there is something new. Select **+** to make a bot.
- Select a chat to open it. Select the arrow at the top left, or use your phone's Back, to return to the list. Back from the list leaves the app.
- Inside a chat, select its name to open its panel: tasks, schedules and settings. Back closes the panel and keeps the chat open.
- Approval and choice cards appear in the chat. There is no browser panel: a handoff shows in the chat, and so does [Take over the browser](/use/browser/) when the chat has a page open.
- The message box is one line high with the attach, microphone and send buttons beside it. It grows as you type, up to about six lines, and then scrolls.
- **Settings** is a list of sections, each with a short summary, from **General** to **Devices**, **Usage** and **Vault**. Select one to open it full screen with its name at the top. Back returns to the list, and Back from the list returns to the screen you opened Settings from.
- The bar at the bottom has **Chats**, **Artifacts**, **Apps** and **More**. **More** opens **Scheduled**, **Channels**, **Jobs**, **Settings** and **Report a bug**. The bar hides inside a chat so the message box has the whole bottom of the screen.
- Changing screens with the bar or Back asks first if you have unsaved edits in **Jobs** or **Settings**.
- In Arabic the screens read from right to left, and the back arrow points to the right.

Wider windows keep the sidebar.

## Keyboard shortcuts

Press Command+comma on a Mac or Ctrl+comma on Windows and Linux to open Settings, in the desktop app and in the web app. Settings opens over the screen you were on; press Escape or select outside it to close it. Most settings save as soon as you change them. While you are still editing a memory note, a skill, a Vault item or a new model or voice connection, Nod asks whether to save or discard it before closing.

In the desktop app, hold Command on a Mac or Ctrl on Windows and Linux to reveal the navigation tooltips. These are the same tooltips shown on hover. Use that key with 1–6 for Chat, Scheduled, Apps, Channels, Usage and Vault (Usage and Vault open in Settings), including while the chat message box is focused, and with B to expand or collapse the sidebar. In the web app, the browser keeps these shortcuts.

## React to messages

Hover over a message from Nod and select **React** to add an emoji. Select the same emoji again to remove it. A reaction is a mark for you: Nod doesn't see it or answer it, and it doesn't approve an action. Nod doesn't react to your messages.

## Open links in replies

Links to Nod screens open in the current window. A link to **Settings > Models** opens that Settings tab. Close Settings to return to the screen and control you used before. Browser Back and Forward also work.

| To see or change                | Open                                      |
| ------------------------------- | ----------------------------------------- |
| Your conversation               | **Chat** in the sidebar                   |
| Scheduled work                  | **Scheduled** in the sidebar              |
| App connections                 | **Apps** in the sidebar                   |
| Telegram and WhatsApp           | **Channels** in the sidebar               |
| Spending and activity           | **Settings > Usage**                      |
| Saved logins and cards          | **Settings > Vault**                      |
| General preferences and theme   | **Settings** at the bottom of the sidebar |
| Model connections and selection | **Settings > Models**                     |
| Saved memory notes              | **Settings > Memory**                     |

Under **Appearance** in **Settings**, choose **System**, **Light**, **Dark**, **AMOLED**, **Semi-AMOLED** or **Catppuccin Mocha**. **System** follows your computer's light or dark setting. The choice is saved with your preferences.

Menus, buttons and settings open in Arabic on an Arabic device and in English otherwise. To change it, open **Settings → General** and choose **Same as device**, **العربية** or **English** under **Language**. The choice is kept on that device. Chat replies and the cards in a chat keep following the language you write in.

This build has no public page for links to Nod screens, so a screen link in Telegram or WhatsApp doesn't open Nod. Open the named screen in Nod on your computer. Copied card text names the screen, such as `Nod > Usage`, instead of a link.

In the Nod app's chat, you can also ask Nod to create, change, pause, resume or delete a [schedule](/use/schedules/), and to add, change or archive a [bot](/use/bots/). Change other settings, such as the model, quiet hours or the time zone, in **Settings**. Nod can't change settings from a Telegram or WhatsApp message.

Links stay inline in the reply. Hover over a link, or focus it with the keyboard, to see its full address. Select a link, or press Enter while it is focused, to open its page. In the desktop app, right-click a link and choose **Copy link address** to copy its destination. Nod sends Telegram and WhatsApp replies with link previews turned off.

## Replies go back where you wrote

Nod answers each message in the app you sent it from. A message from Telegram gets its reply on Telegram. Your message and Nod's reply also appear in the chat in Nod's own app, with a small **Telegram** or **WhatsApp** mark next to the time. See [Telegram and WhatsApp](/use/channels/).

## Report a bug

Select **Report bug** at the top of the chat and describe what happened. The dialog opens on **Bug**; choose **Idea** or **Other** for other feedback. The dialog names the recipient, which is the collector your server operator configured. With none configured, the dialog says feedback isn't available and sends nothing; open a GitHub issue instead.

After first-time setup, a short invitation points to **Report bug**. Dismiss it with its close button or press Escape while the invitation or **Report bug** is focused; it stays dismissed on that device.

When something in Nod itself fails, or you tell Nod that something in Nod isn't working, Nod drafts a bug report once with a short summary of what happened. In the app, the draft appears in chat as a card with the summary, **Include diagnostic report**, **Review** and **Send report**. One click on **Send report** sends it to the same recipient as the dialog. Nod skips this for errors from outside services, such as a missing connection, credits, an app outage or a website's own error, and in background checks.

A request, task or schedule run that stops on an unexpected error outside the model connection ends with the same card. Its short summary names the error's code or type when it has one, such as `EADDRINUSE`. The full error goes in the diagnostic report, not the summary. When the computer runs out of disk space, Nod says so and asks you to free up space, without a card. When Nod loses the connection to a service it runs on your computer, it says so and asks you to restart Nod. A model connection failure links to **Settings > Models** instead. A reply the model cut off at its output limit offers no bug report either: say continue to pick up where it stopped, or choose a model with a larger output limit in **Settings > Models**.

You can't send a bug report from Telegram or WhatsApp. Nothing is sent until you click **Send report** in Nod.

**Include diagnostic report** starts selected for every feedback category until you change it. It adds recent messages, tool inputs and results, errors, and app activity to help fix problems and improve Nod. Known secrets and recognized personal details are masked, but redaction can miss information.

When a browser step fails a safety check, the report can include a fixed reason, such as a changed control or a covered button. This reason contains no page text, selector, website address or account value.

Select **Review** to inspect the **Chat**, **Activity** and **Connections** tabs. Tool activity groups each input with its result and status. **Download** saves the same redacted report as a JSON file. Untick the checkbox to leave it out. Nod remembers your choice for your account on this device, including after sending or discarding a draft.

Preparing a report sends recent app activity and errors to your Nod runtime for redaction and assembly. The feedback recipient receives your submission only after you select **Send feedback**. If preparation fails, select **Continue without report**.

In the desktop app, a new draft includes a screenshot of the Nod window when capture is available. Reopening a draft keeps its original screenshot. Nod skips private screens, embedded browsers, open dialogs, and unsent text or files. You can annotate or remove the screenshot. It is separate from the diagnostic report. Your feedback text and attachments are sent as provided.

If delivery cannot be confirmed, Nod keeps the draft and checks its status for several minutes while the dialog is open. You can also select **Check submission status** or reopen the dialog later. **Send feedback** stays unavailable for that draft until Nod confirms the result, so an uncertain submission is not sent again. If only some attachments arrived, you can retry the missing files on the same feedback issue or finish without them. Discarding a draft removes its local text and files but cannot cancel feedback already received; sending the same feedback again could create a duplicate.

## Related resources

- [Track tasks](/use/tasks/)
- [Schedules and background work](/use/schedules/)
- [Workspace and files](/use/workspace/)
- [Telegram and WhatsApp](/use/channels/)
- [Approvals and the trust check](/trust/approvals/)
