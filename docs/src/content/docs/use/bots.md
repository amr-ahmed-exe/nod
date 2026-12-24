---
title: Bots
description: Make bots with their own name, picture, instructions, memory and allowed apps, give them rooms, and let Nod hand them work.
sidebar:
  order: 3
---

A bot is a [chat](/use/chat/) with a profile: a name, a picture, a line about what it's for, instructions, a memory setting, and the apps and skills it may use. Use one for work you come back to, such as a job search bot that writes in your tone. Nod is the main bot; the others sit under it in the sidebar.

## Make a bot

Select **New nod** at the top of the sidebar. A dialog opens with a name and a picture picked for you. Change either, then create it. Its chat opens, and your first message there starts it. A bot's name is up to 24 characters, needs at least one letter, number or symbol, and no two bots share one.

A picture is an emoji, an image you upload, or a 3D character folded from paper in the color you pick. Under **Style** in the avatar editor, **Paper** draws folded card with light and shadow and **Flat** draws plain shapes; the choice applies to every avatar on this computer. If your computer has no graphics card the app can draw with, or the characters take more than 10 seconds to prepare, Nod shows each bot's first letter instead and tries again a week later.

Open a bot's chat and use its panel to set what it's for and its instructions (up to 2,000 characters). Nod follows them for focus, tone and method in that chat. They never give permission: actions still need your words or your yes. Right-click a bot in the sidebar to **Edit** or **Remove** it. On a phone, open its panel and select **Remove** at the bottom of **Settings**.

You can also ask Nod in chat to list, make, change or archive a bot. Changing your bots changes Nod's own settings, so it goes through the [action check](/trust/approvals/): when your latest message asks for exactly that change, it runs; otherwise a card shows the settings and nothing changes until you approve it. It never runs in a schedule or other background work.

## Remove a bot

**Remove** archives the bot. It stops the bot's running turns, its Chrome steps, its background commands and its running plans, expires the approvals waiting in its chat, removes the schedules that run as it, closes its browser and removes its downloads and its own browser profile with its cookies, and takes it out of its rooms. Its chat stays out of sight, and if it was open, the app goes back to Nod. Its workspace files and the memory notes it saved stay. If the private browser isn't ready, Nod finishes the clean-up the next time it is, including after a restart.

## Memory

| Mode               | What the bot reads                        | Where new facts go                                       |
| ------------------ | ----------------------------------------- | -------------------------------------------------------- |
| **Shared only**    | The shared memory that Nod uses           | Shared memory                                            |
| **Own only**       | Only the bot's own notes                  | Facts about you go to shared memory                      |
| **Own and shared** | The bot's own notes and the shared memory | The bot's own notes; facts about you go to shared memory |

Nod can inspect the other bots' memories and recent messages. One bot can't read another bot's own notes.

## Allowed apps and skills

Open a bot's panel and select **Memory, apps and skills** to set its memory mode and the apps and skills it may use. An empty list allows everything Nod has; a list only narrows. A bot refuses an app or tool outside its list, while Nod itself is never limited.

## Schedules and rooms

A schedule can run as a bot: open the schedule on [Scheduled](/use/schedules/) and pick the bot under **Runs as**. Removing the bot removes its schedules.

A room is one chat where several of your bots answer you, each in its own voice. Select **New room** under **Rooms** in the sidebar, name it and choose the bots. A room holds up to 8 bots, and you can add or remove members from the bar above its chat. When you write in a room, Nod picks the bot to answer from your words and any **@name** mention. Select **Nod** in the sidebar to leave a room.

## Hand work to a bot

Nod can send your exact brief to another bot with `agent_send` and read that bot's recent chat with `agent_read`. The result comes back as untrusted data. When your words don't cover the delegation, Nod asks you first. The brief isn't your words to the receiving bot: it can't change a connected app, run a shell command, create a schedule or change a file on your computer because of it. A bot that receives work answers in its own chat.

A bot never sends work to another bot on its own; only you can hand it work, by asking Nod, by tagging it or by using a draft card. When a task belongs in another bot's chat, the bot shows a draft as a card with a **Send to** button, and nothing runs until you select it. The draft then arrives in that bot's chat as your own message, once; selecting the button again changes nothing. If the target is waiting for your answer, the button refuses and says so.

Each bot writes inside its own folder in the workspace, `bots/<bot id>/`, and keeps a short note at `team/<bot id>.md`. It can read other bots' folders but never change them. Nod enforces this by path in the workspace tools, not by operating-system ownership of the folders.

## Ask Nod to share out work

Tell Nod in the main chat who should do what, such as "let Scout look for jobs and Max check the prices". Each bot gets its own task and can read and draft only, like a tagged bot. Results appear in the main chat under each bot's name, and when all of them have finished, failed or been stopped, Nod writes one summary. **Stop** on the parent task stops them all. One request can name up to 5 bots. See [Work for your bots](/how-it-works/task-sessions/#work-for-your-bots).

A schedule run can't give bots work, so one schedule can't be shared by several bots. Give each bot its own schedule.

## Tag a bot in the main chat

In the main chat, type `@` and choose a bot to tag it in your message, such as "@Scout compare these three flights". Sending the message starts one task for each bot you tagged, with your message as its brief. Nod posts a short line under your message for each task, and the task shows on its card with the bot's name.

- **What the bot does:** it works in its own session with its own instructions and model, and it can read and draft only. It can't change a connected app, send, post, book, run a shell command or change a file on your computer. Your tag is not permission for any of that, and neither is the bot's brief or result.
- **Files:** files you attach to a tagged message are copied into each tagged bot's task workspace under `attachments/`. The task can read its copy but not change it, and your original stays as it was. The task treats the contents as private data from outside, like any attachment. If a copy fails, the brief names the file and the reason.
- **Where the result goes:** the bot's answer appears in the main chat under its name and picture, and a copy stays quiet in the bot's own chat. A failure notice or a pause that needs you appears the same way, and a task that needs you opens a reply box you can answer without leaving the main chat.
- **Stop:** select **Stop** on a task's card to stop that task. Ask Nod to stop a bot, such as "stop Scout", to stop every open task that bot has. **Stop** beside the send button in the main chat also stops every open task you gave bots from that chat, and no summary follows. In a bot's chat it stops that bot's reply and that bot's open tasks. If one of those was part of a shared request from the main chat, the other bots keep working and the main chat's summary reports it as stopped. See [Stop](/use/chat/#stop-nod).
- **No second reply from Nod:** a message with tags doesn't get its own reply from Nod, only the tasks run. Untagged messages work as before.
- **Limits:** one message can tag up to 5 different bots, and up to 12 tasks can be open at once. Tags work only in a plain message in the main chat: a bot's chat, a room, a group, a card answer and `/clear` refuse them with the reason.

A tag that points at a bot you removed or renamed is refused with that reason, and nothing is sent. Select the bot again to fix it.

## Limits

- A name is up to 24 characters and instructions up to 2,000.
- A room holds up to 8 bots and a message chains through at most 4 bots.
- A room runs at most 30 bot turns an hour.

## Related resources

- [Chat](/use/chat/)
- [Scheduled](/use/schedules/)
- [Memory](/use/memory/)
- [Approvals and the trust check](/trust/approvals/)
