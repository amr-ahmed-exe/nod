---
title: Skills
description: The steps Nod follows for a task, which it learns, you write or you add from another agent, and how to check and change them in Settings.
sidebar:
  order: 6
---

A skill is the steps for one kind of task: how to do it on a site or in an app, the gotchas and what to check at the end. Nod reads the skill that fits before it starts a matching task.

You can see every skill, add your own, import one from another agent and change or forget them in **Settings → Skills**.

## Built-in skills

Nod comes with 37 skills of its own. They show in **Settings → Skills** as **Built in**, and Nod reads the one that fits before it starts a matching task.

**Everyday life**

- **Morning brief**: the day at a glance from your calendar, mail and tasks.
- **Inbox triage**: sort recent mail into act, reply, wait and ignore, with draft replies.
- **Price watch**: check a price or stock now, then watch it and alert you when your target is met.
- **Deal and coupon finder**: verified discounts, coupons and cheaper sellers before you buy, and free AI credits, API free tiers and student offers with their value, condition, end date and where to apply.
- **Travel plan**: a day-by-day trip plan with costs and entry rules. It books nothing.
- **Fare watch**: watch a flight, train or hotel price and alert you below your limit.
- **Bill and subscription tracker**: list what you pay for from mail and statements, with renewal dates and flags.
- **Important mail watch**: scan the inbox on a schedule and report only mail that matches your rules.

**Work and money**

- **Meeting prep**: a brief with the details, the people, earlier threads and open questions.
- **Chase follow-up**: find what you are waiting on and draft polite nudges.
- **Weekly review**: the past week across calendar, mail, tasks and chats, and a plan for the next.
- **Document from request**: make a Word, Excel or PDF file, then read it back and recheck the numbers.
- **Compare and decide**: compare two to five options and recommend one.
- **Job hunt**: a job search with the job search tool, from sources and scoring to tailored CVs, referrals, mail and a weekly report. See [Job search](/use/job-search/).
- **Networking outreach**: short, honest messages to chosen people, with a follow-up tracker. Nothing is sent by itself.
- **Meeting notes to tasks**: decisions, action items with owners and dates, and a follow-up draft.
- **Contract review**: risky clauses, missing terms and questions to ask. It is not legal advice.
- **Presentation from notes**: a slide outline, speaker notes and a finished deck page or file.
- **Data cleanup and analysis**: clean a sheet or CSV and answer questions with numbers computed by code.
- **Social posting plan**: weeks of post drafts and a calendar. It never posts on its own.
- **Content repurposing**: one article or document into posts, a summary and quotes, true to the source.

**Learning and opportunities**

- **Course finder**: courses that fit a goal and budget, with real prices and start dates, and instructor-led classes such as Cisco NetAcad with the academies near you that have a class now.
- **Event and hackathon finder**: events and hackathons with the registration deadline kept apart from the event dates, and a calendar file.
- **Scholarship and grant finder**: funding you qualify for, criterion by criterion, with a tracker.
- **Learning plan**: a weekly study plan with practice questions, spaced review and short quizzes.

**Building software**

- **Repo work**: read a repository, change it on a branch, run the tests and offer a pull request.
- **Fix failing CI**: find why a build failed, reproduce it and fix the cause without weakening tests.
- **Pull request review**: findings tied to lines, by severity, with a verdict.
- **Issue triage**: sort open issues by type and priority, find duplicates and draft replies.
- **Dependency security check**: outdated and vulnerable packages, ranked, with the safest updates.
- **Script and automation**: write, test and hand over a small script for a chore.
- **Build and share site**: a small one-file website or tool that works offline, tested and shared inside Nod.
- **Repo watch**: watch a repository on a schedule for failing builds, issues and review requests.

**Research and monitoring**

- **Research report**: a sourced report with confidence and limits.
- **Topic monitor**: watch a competitor or topic and report only material changes.
- **News digest**: a short sourced digest of news on topics you choose, daily or weekly.
- **Page change watch**: watch a public page and alert you when a phrase, date, number or button changes.

Each one works with whichever connected app Nod finds for the job, not one fixed app. When no app is connected, it says what is missing and works from what you tell it or from public pages. Each one ends by checking its own result and treats message and page content as data. Anything that sends, posts, applies, books, buys, pushes or changes shows an [approval card](/trust/approvals/) first, or needs your own words, and a scheduled check only reads and reports.

Nod never completes a payment. When a watch finds your price, it tells you and, if you ask, adds the item to the cart behind approval cards. You sign in and pay yourself.

For the software skills, what works today is public repositories, cloned after a card, and your connected code-hosting app such as GitHub, where every write is one card. A private repository is read through that app, file by file, so it is slower, and Nod never asks you for a token or a password. When no app is connected, Nod hands you its change as a patch file.

Built-in skills are read-only and don’t count toward the limits below. Open one to read it, **Turn off** to take it out of the list Nod sees, or **Copy to edit** to make your own skill from it. The copy is yours, counts as a skill you wrote, and Nod never changes it. A name that a built-in skill uses can’t be used by a new skill. If a skill you saved earlier has the same name, only yours is shown. An archived skill with such a name can be brought back under a new name, or as it is after you turn the built-in skill off. **Export** doesn’t include them.

## Skills Nod learns

After a task that took several steps or a workaround, Nod writes down how it did it: the steps on that site or app, the gotchas and what to check at the end. You can also ask it to keep the steps at any time. The next time the same job comes up, it follows its own skill instead of working it out again. When a site changes, Nod fixes the skill. Nod saves skills only while **Save memories from chats** is on in **Settings → Memory**, and not for a task you ask it not to remember.

Before a skill is saved, the memory model replaces names, addresses, contact details, order or account numbers, amounts and message content with placeholders. It's a model, so it can miss something; every skill is in **Settings → Skills** for you to check. Because Nod writes them from what it did and read, a web page can shape a skill. A skill never lets Nod act: sending, paying or deleting still goes through the [trust check](/trust/approvals/).

## Write your own skill

To add your own skill, open **Settings → Skills** and select **New skill**. Give it a name, a line that says when to use it, and the steps, up to 6,000 characters. Nod lists it with its own skills and reads it before a matching task. Nod can't change a skill you wrote. A skill can't hold card numbers, keys or links with a login, or take the name of another skill.

## Add a skill from another agent

To use a skill written for another agent, such as a `SKILL.md`, open **Settings → Skills**, select **Import** and paste its text. Nod shows the skill as it will keep it before anything is saved: its name and when to use it, with the full text folded under **SKILL.md**. Select **View** to read it. It keeps the words as written. It leaves out commands meant to run, such as `bash` blocks and settings like `allowed-tools`, and lists what it left out. A command inside a sentence becomes **[command left out]**, so the step still reads. It notes tools Nod doesn't have and files that weren't added, and warns when the text reads like a hidden instruction. With a warning, the full text starts open. An added skill can hold up to 20,000 characters, with a description of up to 1,024. Nod shortens a longer description to fit and says so before you add the skill. Nod sees only the first 200 characters of a description when it picks a skill. Select **Add skill** to keep it. Nod reads an added skill before a matching task, like its own skills, and it can't act on one without your OK. Nod changes an added skill only when you approve an update. Nod keeps its own copy, and if that saved copy changes outside the app, Nod stops using it and marks it **Needs your OK** until you open it and select **Use this skill**. You can keep up to 40 added skills, next to Nod's 40.

In the desktop app, **Import** also lists the skills it finds in `~/.claude/skills`, `~/.agents/skills` and `~/.codex/skills`. Select one to see the same preview, then **Add skill**. Its source is the file's path. A file without a `name:` line takes its folder's name before it looks at the first heading. A name that has no letters or digits is skipped for the next one. Files Nod can't add are listed last, each with the reason. When the list is long, a search box filters it. Nod reads only the `SKILL.md` files it finds in those folders, and only when you open **Import**.

## Update an added skill

To update an added skill, import its new version with the same name: paste it, or pick it in the list, where a changed file shows **Changed since you added it**. A file from another folder with the same name shows **Same name as a skill you added**. Nod shows the lines that changed and the whole new text under **New SKILL.md**, and replaces the skill only when you select **Update skill**. If the file changes while you review it, Nod shows the new version and asks again. For a skill you added from a link or a file on this computer, open it and select **Check for update**, or ask Nod in the chat to update it. Nod reads the same link or file again, shows what changed and replaces the skill only when you approve. A skill you pasted has no link to check, so paste its new version instead. Nod never updates an added skill on its own.

## Add a skill from the chat

You can also paste a skill in the chat, or send a link to a `SKILL.md` file or a GitHub folder that holds one, and ask Nod to add it. Nod answers with a short message: the skill's name, where it came from, when to use it, its first three steps, what it left out and any warning. Select **Add** to keep it or **Cancel** to drop it. This works in the Nod app, not in Telegram or WhatsApp. The full text is in **Settings → Skills** after you add it. Nod reads a link only when you sent it in that chat. A skill Nod wrote itself in the chat, such as a shorter version of a long one, shows as written by Nod. When the skill has the name of one you added, the message lists what changes and Nod replaces the skill only when you select **Update**.

## When 40 skills are saved

Nod keeps up to 40 skills. When it needs room, the skill it used least recently moves to **Disabled** in **Settings → Skills**. Skills you wrote or edited never move. Open a skill under **Disabled** and select **Bring back** to use it again, or **Forget** to delete it. When memory reaches its size limit, the oldest disabled skills and let-go notes drop off first. If memory is that full, a skill moved out to make room can drop off at once.

## Review and change skills

Open **Settings → Skills**. When some skills are disabled, filter by **Active** or **Disabled**. You can also search. Open **Details** on a skill Nod learned to see its updated date and original task.

Skill edits appear in the Settings save review. Save or discard them before selecting another skill.

| To                             | Do this                                                                   |
| ------------------------------ | ------------------------------------------------------------------------- |
| Fix or remove a skill          | Open it, then **Edit** or **Forget**                                      |
| Restore a skill                | Open it under **Disabled**, then **Bring back**                           |
| Add your own skill             | Select **New skill**                                                      |
| Add a skill from another agent | Select **Import** and paste it, or paste it or its link in the chat       |
| Download your skills           | Select **Export** in **Settings → Memory**; the file includes every skill |

Clearing memory also clears your skills, the ones under **Disabled** and the skills you added. See [Memory](/use/memory/).
