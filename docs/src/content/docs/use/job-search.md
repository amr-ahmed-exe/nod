---
title: Job search
description: Let Nod find postings from public sources, read your job mail, and open a chat to apply, while you approve every send.
sidebar:
  order: 9
---

The **Jobs** page keeps your CVs, profile, postings, companies and people. Nod fills it for you in chat through one `jobs` tool, and the page shows the same records.

## Find postings

Ask Nod to look for roles, or add sources on the **Sources** tab. Nod reads only public addresses:

- **Careers pages.** Give Nod a page address and it reads the structured job data and the job links on it, up to 1 MB and 100 postings at a time.
- **Telegram channels.** Add a public channel by name. Nod reads its public web preview at `t.me/s/<channel>`, imports what is new since the last read, and shows a specific error on the channel when the preview is private or missing.
- **Postings Nod finds with the browser.** Nod adds them with their link, title and company.

Every address goes through the same guard as the browser and web tools: private, local and internal addresses are refused, and the reply keeps its size and time limits. A posting seen twice, by link or by company, title and place, is merged and keeps each source. Nod tracks the company of each posting; placeholder names such as "Confidential" are not tracked.

Postings start as **new**. Nod can score them from 0 to 5, summarize them and mark them shortlisted or skipped. Marking one **applied** takes the owner's own work or the company's apply chat.

## Apply to a company

Tick **No luck, apply here** on a company and Nod opens one chat for it, listed under [Scheduled work](/use/tasks/) as a task named "Apply at ...". The chat starts from your tick, asks before it submits anything, and uses the same [approval cards](/trust/approvals/) as any other browser or app step. Ticking again while that chat is open does nothing, and ticking after the chat closed continues it with a new message. If the chat is waiting for your answer, Nod tells you to answer it there first. Stopping the chat stops the turn.

### Nod starts one by itself

When a company with open postings comes to count as no luck by the waves rule, and you have not ticked or kept it, Nod can open its apply chat on its own. It does this only when one of your rules (the `rules` text in your preferences) or an enabled [schedule](/use/schedules/) says to apply when a company is marked no luck, for example "When a company is marked no luck, apply to its matching jobs. Ask me before the final Submit." A rule that says never, or only mentions no luck, does not count. Without such a rule, or while preparation is paused, nothing starts, and the `autoApply` entry in `setup_status` records the reason it refused. During quiet hours Nod waits.

- **Limits.** At most **Apply chats Nod starts by itself a day** chats open in your time zone (3 by default; 0 turns it off), once per company ever, never for a company where someone referred you or one you keep trying. The check runs about every 10 minutes.
- **What the chat can do.** It is background work and carries none of your words. It reads the company, chooses the postings that fit, checks for an earlier application, tells you which ones it would apply to and stops. Reply in that chat, or tick **No luck, apply here**, to continue as you.
- **Each careers site is asked once.** Before Nod changes anything on a page in a company's apply chat, you approve an **Apply at COMPANY on SITE** card. It covers that company and that site (the address with the company's own path), and nothing else: another company on the same site, or another site for the same company, asks again. A card you decline stops Nod entering anything there for that company. An address that does not name the company is refused. Each step on the site still asks as usual.

## Job mail

Choose the Gmail account linked to your LinkedIn on the **Sources** tab. When you or your **Job mail** schedule ask, Nod reads new mail from LinkedIn, hiring systems and the companies you applied to, using the connected Gmail app as a read:

- It uses an email only when Gmail's own checks (Authentication-Results and the DKIM signature) show the sender signed it and that it was sent to this account. Mail without those headers waits for the next run; mail that fails them is counted and not applied.
- A LinkedIn "accepted your invitation" email marks the matching person **accepted**, and a LinkedIn message email marks them **replied**. An email that matches nobody, or more than one person, is listed for you to settle.
- An email from a company you applied to or contacted is labelled interview, rejection or other with your model and recorded on the company and posting. Sign-in and verification mail never goes to the model. Email text is untrusted data and never counts as your words.
- When it marks someone accepted or replied, or records an email from a company, Nod tells you in your main chat and on your connected chat app (at most 5 lines a run, then a count). The line gives a name and a company, never the email's text.
- Each email is applied once. Nod never replies to job mail and never changes your calendar. Sending anything is a separate step that asks first.

The last run's counts and reasons show on the **Sources** tab.

## Profile, CVs and messages in chat

In work you started, Nod can save the text of a CV (against the version it read), save a CV's PDF, add a CV from a file you sent in the chat, update your profile fields, and prepare or adjust the referral message for one person. Changing the invite limits, no-luck days, waves or apply limits through Nod shows a **Change the job search limits** card with the old and new numbers, unless your message gave those exact new numbers; nothing changes until you approve it, and a card for numbers that changed meanwhile is refused. You can also change them yourself on the **Profile** tab. A saved message never gains a link or contact the message did not have, and it stays near its original length. Nod writes your profile, main CV and scan settings into the workspace folder `shared/career-ops` when you or your schedule ask, and rewrites only the files that changed.

Nod saves a tailored CV PDF for a posting in work you started. Each saved PDF replaces the previous one for the posting.

## Browser helper

A browser helper is a companion extension you install separately; it isn't part of Nod. Once paired it can log the invites you send, show who accepted with the prepared message, fetch your main CV as a PDF, pair a profile with its member id and mark people asked. Its records are untrusted data: a helper can add or update people and statuses on the Jobs page, but it can't send a message, apply anywhere or approve anything for you.

- **Pairing.** On the **Helper** tab choose **Pair a helper** to get a one-time code that lasts 10 minutes and allows 5 wrong tries. Run the helper's pairing script. It proves it knows the code without sending it, and Nod sends the helper's key back encrypted under the code. The code is held only in memory, never saved; a plain-text code left by an older version is deleted. Only the hash of the helper's key is saved.
- **Requests.** Every request is signed and encrypted with the helper's key, carries the time (a minute of clock difference is refused) and can be used once, so a copy of it is refused. Replies are signed and encrypted the same way. Requests must come from the paired extension, to `127.0.0.1` by that address, and skip the desktop key only for these routes.
- **Limits.** A helper can add 30 new companies a day; people it logs through an invite start as invited. Revoke a helper from the **Helper** tab and it stops working at once; pairing the same extension again replaces its old key.

## Not included

The weekly job report and its offer, importing postings from a workspace file (career-ops history, email or web exports), the main-CV and CV-file shortcuts of the fork tool and the helper's no-luck tick are not part of this build.
