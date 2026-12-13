---
title: Agents
description: Make bots with their own name, picture, instructions, memory and model, give them rooms, and let Main hand them work.
sidebar:
  order: 3
---

An agent is a [chat](/use/chat/) with a profile: a name, a picture, a line about what it's for, instructions, a memory setting, the apps it may use, and a model. Use one for work you come back to, such as a job search agent that writes in your tone and runs on a cheaper model.

In the app, agents are called **bots**: the **Bots** page, the **Your bots** list and **New bot** all mean agents. Bots and agents are the same thing.

## Start a chat

Select **New chat**. A short menu opens:

- **Just a chat** comes first and is focused, so **New chat** then Enter starts an ordinary chat on your model.
- **Your bots** follows. Select one to open its chat, or to start one when it has none in this conversation yet. The chat runs on the bot's model, memory and app limits.
- **New bot** opens the form below.
- **All bots and rooms** opens the [Bots page](#the-bots-page).

## Make a bot

Select **New bot** in the **New chat** menu, at the end of the **Your bots** list, or on the **Bots** page. Every field is optional:

| Field             | Default                                    | What it does                                                                     |
| ----------------- | ------------------------------------------ | -------------------------------------------------------------------------------- |
| **Name**          | **New bot**, or **New bot 2** if it's used | Up to 60 characters. Its chat takes this name. No two bots share a name.         |
| **Picture**       | An emoji on a color, picked for you        | See [Pictures](#pictures).                                                       |
| **What it's for** | Empty                                      | One line, up to 200 characters.                                                  |
| **Instructions**  | None                                       | Up to 4,000 characters. Nod follows them for focus, tone and method in its chat. |
| **Model**         | Your model                                 | The model its chat runs on. You can also change it under **Model** in the chat.  |
| **Memory**        | **Shared**                                 | **Shared**, **Own** or **Own + read shared**. See [Memory](#memory).             |
| **Apps**          | All                                        | Under **More**. The connected apps or accounts it may use.                       |
| **Skills**        | All                                        | Under **More**. A list of capabilities; learned skills are shared by every bot.  |

**Start from** at the top fills the form from a template: **Research**, **Writer**, **Planner** or **Tutor**. Each has a name, a color, a purpose and short generic instructions you can change.

**Create and chat** saves the bot and opens its chat. Your first message there starts it. When you have written to Nod before and memory saving is on, the new chat opens with up to three first ideas written from your own recent messages. Pick one, or type your own, and the ideas go away once you write. Nod skips the ideas when you are over your monthly limit, when no model is set, or when the model gives nothing it is sure about. Making a bot in the app is your own act, so Nod doesn't ask you first. A bot that Nod makes when you ask in chat still goes through the [action check](/trust/approvals/).

## Make a chat a bot

Open a chat. Under its card, select **Make this a bot** beside **Bot**, then fill in the same form. The bot's model is the chat's [model](/use/chat/): select **Change** beside **Model**.

Bots sit in **Your bots** on the Bots page, with their pictures and last active time. Select one to open its chat.

A bot's chat shows its picture, name and purpose under the chat's card. To change a profile, select **Edit** there. **Remove bot, keep the chat** removes the profile and deletes the bot's own memory; the chat stays as an ordinary chat.

## Pictures

Each bot has a picture: an emoji on a color, picked for you when you make it. Select the picture in the bot's form to choose another emoji, type any emoji, pick one of 8 colors, or upload an image.

An image can be a PNG, JPEG, WebP or GIF. Nod crops it to a square of at most 256 pixels before it uploads it. The server keeps it as one of your private files and refuses another type or a file over 2 MB, so an SVG image is never used. **Use the emoji** goes back to the emoji.

The picture shows in the chat list, the bot's chat, beside its name in a room and on the Bots page.

## Memory

| Mode                  | What the bot reads                        | Where new facts go                                       |
| --------------------- | ----------------------------------------- | -------------------------------------------------------- |
| **Shared**            | The shared memory that Main uses          | Shared memory                                            |
| **Own**               | Only the bot's own notes                  | Facts about you go to shared memory                      |
| **Own + read shared** | The bot's own notes and the shared memory | The bot's own notes; facts about you go to shared memory |

Main can inspect the other bots' memories and recent messages. A bot in **Shared** or **Own + read shared** reads the shared memory; a bot in **Own** does not. One bot can't read another bot's own notes.

## Schedules and rooms

Schedules can run as a bot. The bot's page lists the schedules that use it; change them on [Scheduled](/use/schedules/).

A room is one chat where several of your bots answer you, each in its own voice. Select **New room** on the Bots page, choose the bots, and name it. A room holds up to 8 bots. When you write in a room, Nod picks the bot to answer from your words and any **@name** mention.

## Hand work to a bot

Main can send the owner's exact brief to another bot with `agent_send` and read that bot's recent chat with `agent_read`. The result comes back as untrusted data. When your words don't cover the delegation, Nod asks you first. The brief isn't your words to the receiving bot: it can't change a connected app, run a shell command, create a schedule or change a file on your computer because of it. A bot that receives work answers in its own chat, and you can open it from the Bots page.

## The Bots page

The Bots page has:

- **Start from** and **New bot** for another bot.
- **Your bots** with each bot's model, memory, apps, schedules and rooms.
- **Rooms** with the bots inside each one.

## Work between bots

A bot never sends work to another bot. When a task belongs in another bot's chat, the bot shows a draft as a card with a **Send to** button, and nothing runs until you select it. The draft then arrives in that bot's chat as your own message, once; selecting the button again changes nothing. If the target is waiting for your answer, the button refuses and says so.

Only Main can brief another bot for you, and only in a chat you started, when your latest message names that bot. What comes back is untrusted content and never counts as your words. A failed brief is never retried.

Each bot writes inside its own folder in the workspace, `bots/<bot id>/`, and keeps a short note at `team/<bot id>.md`. It can read other bots' folders but never change them.

## Allowed apps and skills

Open a bot's panel and select **Memory, apps and skills** to set its memory mode and the apps and skills it may use. An empty list allows everything Nod has; a list only narrows. A bot refuses an app or tool outside its list, while Main is never limited.

## Limits

- A name is up to 60 characters, a description up to 200, and instructions up to 4,000.
- A picture is an emoji on a color, or a PNG, JPEG, WebP or GIF cropped to at most 256 pixels and 2 MB.
- A room holds up to 8 bots and a message chains through at most 4 bots.
- A room runs at most 30 bot turns an hour.

## Related resources

- [Chat](/use/chat/)
- [Scheduled](/use/schedules/)
- [Memory](/use/memory/)
- [Approvals and the trust check](/trust/approvals/)
