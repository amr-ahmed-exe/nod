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

## Job mail

Choose the Gmail account linked to your LinkedIn on the **Sources** tab. When you or your **Job mail** schedule ask, Nod reads new mail from LinkedIn, hiring systems and the companies you applied to, using the connected Gmail app as a read:

- It uses an email only when Gmail's own checks (Authentication-Results and the DKIM signature) show the sender signed it and that it was sent to this account. Mail without those headers waits for the next run; mail that fails them is counted and not applied.
- A LinkedIn "accepted your invitation" email marks the matching person **accepted**, and a LinkedIn message email marks them **replied**. An email that matches nobody, or more than one person, is listed for you to settle.
- An email from a company you applied to or contacted is labelled interview, rejection or other with your model and recorded on the company and posting. Sign-in and verification mail never goes to the model. Email text is untrusted data and never counts as your words.
- Each email is applied once. Nod never replies to job mail and never changes your calendar. Sending anything is a separate step that asks first.

The last run's counts and reasons show on the **Sources** tab.

## Profile, CVs and messages in chat

In work you started, Nod can save the text of a CV (against the version it read), save a CV's PDF, add a CV from a file you sent in the chat, update your profile fields, and prepare or adjust the referral message for one person. Invite limits, no-luck days, waves and apply limits stay your choice on the **Profile** tab. A saved message never gains a link or contact the message did not have, and it stays near its original length. Nod writes your profile, main CV and scan settings into the workspace folder `shared/career-ops` when you or your schedule ask, and rewrites only the files that changed.

Nod saves a tailored CV PDF for a posting from your own work or from that company's apply chat. Each saved PDF replaces the previous one for the posting.

After you have asked at least one person, Nod offers once to set up a weekly report. The report itself is not part of this build.

## Not included

The weekly job report, the browser helper that logs LinkedIn invites, the automatic apply rule and the job mail safety check for every Gmail read are not part of this build.
