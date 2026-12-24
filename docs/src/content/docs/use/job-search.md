---
title: Job search
description: Let Nod find postings from public sources, read your job mail, and open a chat to apply, while you approve every send.
sidebar:
  order: 9
---

The **Jobs** page keeps your CVs, profile, postings, companies and people. Nod fills it for you in chat through one `jobs` tool, and the page shows the same records. A chat gets the `jobs` tool once you have a CV or profile saved, after Nod has read the job-hunt skill in that chat, or when your message asks for jobs, vacancies, hiring or your CV. A request to find jobs is answered from public postings even before you have a CV or profile, and Nod then offers to save your profile.

## Find postings

Ask Nod to look for roles, or add sources on the **Sources** tab. Nod reads only public addresses:

- **Careers pages.** Give Nod a page address and it reads the structured job data and the job links on it, up to 1 MB and 100 postings at a time.
- **Telegram channels.** Add a public channel by name. Nod reads its public web preview at `t.me/s/<channel>`, imports what is new since the last read, and shows a specific error on the channel when the preview is private or missing.
- **Postings Nod finds with the browser.** Nod adds them with their link, title and company.
- **A file in the workspace.** In work you started, or a schedule, Nod imports a file of at most 6 MB with `import` and a source. `career-ops` reads `data/scan-history.tsv` and keeps the rows added in the last 30 days (a weekly full scan also records when it ran). `email` reads a JSON array of up to 200 job-alert emails, each with `html` or `text`, and takes one posting per job link, with its company and place from the lines next to it. `web` reads a JSON array of up to 500 postings with a link, title and optionally company, place, date and summary. A scheduled run imports from `email` or `career-ops` only while that switch is on in the **Sources** tab. The path must be inside the chat's workspace; a missing or larger file is refused with the reason.

Every address goes through the same guard as the browser and web tools: private, local and internal addresses are refused, and the reply keeps its size and time limits. A posting seen twice, by link or by company, title and place, is merged and keeps each source. Nod tracks the company of each posting; placeholder names such as "Confidential" are not tracked.

The scan settings Nod writes for `career-ops` keep a title with one of your target roles or a looser form of it, such as `DevOps` for a DevOps engineer. When your profile has regions, they keep a place that names one of them, a main city of its country such as Cairo or Riyadh, a wider area such as EMEA, or remote work open to everyone. For Egypt and the Gulf states they also keep a place written in Arabic. They leave out a place that names another country or one of its cities, even for remote work, unless it also names one of yours or a wider area that holds it.

### Job scanners

Nod can also scan for postings with [career-ops](https://github.com/career-ops-hq/career-ops) 1.39.0 (MIT), which is part of the workspace image:

- **Scan** reads the public feeds of six remote job boards (Remotive, Himalayas, Jobicy, Remote OK, We Work Remotely and Working Nomads) and the public job lists of the companies you follow.
- **Weekly sweep** reads 500 companies picked at random from each of Greenhouse, Lever and Ashby, out of about 16,000 with a public board. The list of those boards comes from a public third-party repository on GitHub. It takes a few minutes and needs the desktop app, because it runs as a background command.

A scan is a command in the private computer that uses the internet, so it runs only in work you start, after you allow it on a card. A schedule can't run it: the Job radar uses your other sources. The scanners send no CV, name or contact details, and call no model. A few boards you might add yourself, for jobs in Belgium, Brazil, Canada, the Czech Republic, Singapore or Sweden, are searched with your target role names.

For a person in Egypt or the Gulf, expect little: the six boards and the sweep list mostly remote and foreign jobs, and with Egypt or a Gulf state as your region, the location filter leaves out one marked remote for a country you didn't name, such as `Brazil; Remote`. No board in career-ops is a local job site such as Wuzzuf or Bayt: for those Nod uses its browser, and for a local employer, follow the company.

The scanners come with the workspace image. When the private computer is older, Nod says so and uses the other sources until you [update the private browser](/deploy/desktop-app/#updating-the-private-browser).

Postings start as **new**. Nod can score them from 0 to 5, summarize them and mark them shortlisted or skipped. Marking one **applied** takes the owner's own work or the company's apply chat.

A score is marked **quick look** until Nod has read the whole job and scored it in full. For a job on Ashby, Greenhouse, Lever, Recruitee, SmartRecruiters or Workable, Nod first reads what it asks for, such as the years of experience, from that system's public data, so the quick look knows more than the title. A job known only by its title scores at most 3.5 on a quick look.

While Nod runs, it reads these systems again about a minute after it starts and every 12 hours, for up to 200 new and shortlisted postings, four at a time. A posting that is no longer there shows **Closed**, goes to the end of the list, stops counting as an open posting and is not offered for a referral message. It reopens if a later read finds it. A page that can't be read, because of an error or no connection, closes nothing.

## The job each person is asked about

When a person is logged as invited, Nod saves the job or programme you will ask them about. It is your choice for that company when you made one. Otherwise it is Nod's guess: the programme your profile names at that company, otherwise the company's best open posting that scores 3 or more, otherwise your only programme or your only target role. When none of these fits, nothing is saved.

On the Jobs page, **Ask them about** on a person and **Invite people here for** on a company change it, and so does telling Nod in chat. A choice for a company also moves the people there who are invited or accepted and whom you didn't choose for yourself. When a job closes, or you skip or delete it, the cards of its people say so and their next message asks about another one. The person's card also says when Nod picked it, when Nod only had a quick look at it or it scored below 3, and when the message doesn't name it.

The referral message asks about that job. Choosing another one on the person's card makes the message again and replaces your edits. A choice for the whole company, a choice made in chat or by a helper, and a changed template leave a message you edited. When Nod adjusts a message, it can't drop the name of the company or of the job or programme. When it can't make a message again, because a value is missing, the old one stays and says what it needs.

A profile programme can name the company that runs it, as in `Graduate Programme @ Example Corp: Data, Cloud`. Messages to people there ask about the programme, and messages to people anywhere else about the job Nod found at their company. People saved by an older version get their job when Nod next starts if it can tell which one it was, and otherwise when their message is made.

## Apply to a company

Tick **No luck, apply here** on a company and Nod opens one chat for it, listed under [Scheduled work](/use/tasks/) as a task named "Apply at ...". The chat starts from your tick, asks before it submits anything, and uses the same [approval cards](/trust/approvals/) as any other browser or app step. Ticking again while that chat is open does nothing, and ticking after the chat closed continues it with a new message. If the chat is waiting for your answer, Nod tells you to answer it there first. Stopping the chat stops the turn.

### Nod starts one by itself

When a company with open postings comes to count as no luck by the waves rule, and you have not ticked or kept it, Nod can open its apply chat on its own. It does this only when you tell Nod to, in the `rules` text of your preferences or in an enabled [schedule](/use/schedules/), to apply when a company is marked no luck, for example "When a company is marked no luck, apply to its matching jobs. Ask me before the final Submit." A rule that says never, or only mentions no luck, does not count. Without such a rule, or while preparation is paused, nothing starts, and the `autoApply` entry in `setup_status` records the reason it refused. During quiet hours Nod waits.

- **The Automation tab.** It shows whether Nod may start apply chats by itself and the reason it refused when it may not (no covering rule, preparation paused, or the daily limit used up), the last check Nod recorded, and how many chats it started today. There you edit your rules text, the **Automatic preparation** switch (the same switch as in Settings; off pauses automatic apply) and both apply limits, and **Save** applies them at once.
- **Limits.** At most **Apply chats Nod starts by itself a day** chats open in your time zone (3 by default; 0 turns it off), once per company ever, never for a company where someone referred you or one you keep trying. The check runs about every 10 minutes.
- **What the chat can do.** It is background work and carries none of your words. It reads the company, chooses the postings that fit, checks for an earlier application, tells you which ones it would apply to and stops. Reply in that chat, or tick **No luck, apply here**, to continue as you.
- **Each careers site is asked once.** Before Nod changes anything on a page in a company's apply chat, you approve an **Apply at COMPANY on SITE** card. It covers that company and that site (the address with the company's own path), and nothing else: another company on the same site, or another site for the same company, asks again. A card you decline stops Nod entering anything there for that company. An address that does not name the company is refused. Each step on the site still asks as usual.

## People and their status

Nod records the people you invited at each company. On the **Companies** tab, select a company and change a person's status from the list next to their name. Going back to an earlier status undoes the later ones: it clears their dates, the follow-up, and, when you go back to **Invited**, the message Nod prepared, unless you edited it yourself. The page shows what will be cleared and asks before it does it. An invite keeps its original date, so undoing an accept never counts as an invite today. In chat, Nod moves someone back only when you say the later status was a mistake.

The **Companies** tab and the **Postings** tab link each company to its people on LinkedIn: **People on LinkedIn** once Nod knows the company's page, which a [browser helper](#browser-helper) saves when you log an invite, and **Find it on LinkedIn**, a company search for its name, until then. These are plain links for your own browser. Nod never opens them, and the model never receives them.

**Add a person** on the Companies tab saves someone you invited without a chat: their LinkedIn profile link, the company, a name and whether they are still invited or already accepted. Nod only keeps the link. Someone already in the list is refused with their company and status.

**Delete** on a posting, a person or a company removes it for good, after you confirm. A scan, alert or channel never brings a deleted posting's links back, nor the same job (company, title and place) from another link for 90 days. A person goes with their dates, follow-up, message and any accept waiting with their profile link; an invite of the last week still counts toward your daily and weekly limits, because LinkedIn counts it too. A company goes with its people and postings, and can't be deleted while its apply chat is open.

A company LinkedIn shows as "Example Co, now Something Else", "Example Co, formerly Something Else" or "Example Co (Zedland)" joins plain "Example Co"; the company keeps its first name and lists the others under **Also saved as**. Two companies with different LinkedIn pages stay apart. **Not the same** keeps a listed name apart from then on, and what is already saved stays. When one company is saved twice, open the one to keep, select **Merge** and choose the other: its people, postings and finished apply chat move over. A company with an open apply chat has to be the one you keep.

Search postings by title, company or place, and companies by any of their names. The numbers on the filters count what matches, and **Show more** goes on until every match is shown.

Unsaved edits to a CV, the profile, the templates or a prepared message stay while you move between the Jobs tabs, a dot marks the tab that has them, and Nod asks before you leave the Jobs page with them. What you type while a save is on its way is kept too.

## Job mail

Choose the Gmail account linked to your LinkedIn on the **Sources** tab. When you or your **Job mail** schedule ask, Nod reads new mail from LinkedIn, hiring systems and the companies you applied to, using the connected Gmail app as a read:

- It uses an email only when Gmail's own checks (Authentication-Results and the DKIM signature) show the sender signed it and that it was sent to this account. Mail without those headers waits for the next run; mail that fails them is counted and not applied.
- A LinkedIn "accepted your invitation" email marks the matching person **accepted**, and a LinkedIn message email marks them **replied**. LinkedIn often gives only a first name, so Nod matches it with the profile link in the email. It never matches by name when that link belongs to someone else.
- An accept that matches nobody, or more than one person, waits under **Job mail** for 30 days. Pick who it is, or dismiss it. Every check tries the waiting ones again, and marking a person accepted yourself clears their entry. A message that matches more than one person comes back to you in chat.
- A company's own email address is trusted only from its careers page, a site you approved for applying there, and job links from scans and from imports you started. A link from a job-alert email, or a web page a schedule read, never adds one, even for a job you applied to.
- An email from a company you applied to or contacted is labelled interview, rejection or other with your model and recorded on the company and posting. Sign-in and verification mail never goes to the model. Email text is untrusted data and never counts as your words.
- When it marks someone accepted or replied, or records an email from a company, Nod tells you in your main chat and on your connected chat app (at most 5 lines a run, then a count). The line gives a name and a company, never the email's text.
- Each email is applied once. Nod never replies to job mail and never changes your calendar. Sending anything is a separate step that asks first.

**Check now** reads the job mail at once, without a chat. When a check can't read the mailbox, **Job mail** shows when it failed and the reason Gmail gave until a check works again. A mailbox with no new job mail is a good check, not a failure. A scheduled run says nothing about a failure until it has lasted 3 hours, then tells you once; the next run reads the same mail again.

The last run's counts and reasons show on the **Sources** tab.

## Profile, CVs and messages in chat

In work you started, Nod can save the text of a CV (against the version it read), save a CV's PDF, add a CV from a file you sent in the chat, update your profile fields, and prepare or adjust the referral message for one person. Changing the invite limits, no-luck days, waves or apply limits through Nod shows a **Change the job search limits** card with the old and new numbers, unless your message gave those exact new numbers; nothing changes until you approve it, and a card for numbers that changed meanwhile is refused. You can also change them yourself: the invite, no-luck and wave limits on the **Profile** tab, and the apply limits on the **Automation** tab. Saving there is your own action, so it changes them directly without a card. A saved message never gains a link or contact the message did not have, and it stays near its original length. Nod writes your profile, main CV and scan settings into the workspace folder `shared/career-ops` when you or your schedule ask, and rewrites only the files that changed.

`cv_main` makes another CV the main one, by its id or its label, and `cv_file` copies the main CV's PDF, or another CV's, into the workspace so Nod can send it to you with `share_file`. Both are for work you started.

For the first 10 referral messages Nod ever saves, a change Nod makes to a message must come with a one or two sentence note of what changed and why, even when nothing changed. You see that note next to the message. Nod keeps this count in a small ledger of events (the first 10 messages, the mail it has read and the apply chats it started), scoped to you and indexed. Mail events older than 180 days are removed; they cannot come back, because Nod reads only the last 14 days of mail.

Nod saves a tailored CV PDF for a posting in work you started, or in that company's own apply chat. A chat Nod started by itself saves one only while your rules or an enabled schedule still tell Nod to apply when a company is marked no luck and preparation is not paused; a scheduled run never does, and a posting of another company is refused. Each saved PDF replaces the previous one for the posting.

## Weekly report

`report` reads how the search is going: the week's invites, accepts, requests, replies and referrals, applications, employer replies, interviews and rejections, the funnel from invited to referred overall and by company, language and template version, each application's outcome, and the follow-ups that are due. It counts only your own records. With `page` it also writes the numbers as a page in the workspace (`shared/job-search/weekly.html`) that Nod publishes under **Pages**. The page paints its own background and text, so it reads in every theme, and it escapes every name it shows. Once someone has been asked for a referral, `mail_status` offers the report; Nod records that it offered it, so the offer comes once. A weekly schedule is created only when you say yes.

## The job-search guide

`guide` gives Nod the built-in steps for each part of the search: setup, scanning, evaluating, CV PDFs, companies, applying, referral messages, job mail and the weekly report. It is fixed text that ships with Nod. It never grants permission; the trust check and your approvals still decide every send and apply.

## Browser helper

A browser helper is a companion extension you install separately; it isn't part of Nod. Once paired it can log the invites you send, show who accepted with the prepared message, fetch your main CV as a PDF, pair a profile with its member id, mark people asked and choose which job or programme a person, or the new invites at a company, are asked about. Its records are untrusted data: a helper can add or update people and statuses on the Jobs page, but it can't send a message, apply anywhere or approve anything for you.

- **Pairing.** On the **Helper** tab choose **Pair a helper** to get a one-time code that lasts 10 minutes and allows 5 wrong tries. Run the helper's pairing script. It proves it knows the code without sending it, and Nod sends the helper's key back encrypted under the code. The code is held only in memory, never saved; a plain-text code left by an older version is deleted. The helper's key is saved only sealed (AES-256-GCM) under a secret in the file `job-helper.key` in Nod's data folder, which is never in the database, so a copy of the database alone cannot sign a helper request. Records saved by an older version are sealed the next time the helper is used or listed; if the key file is lost, pair the helper again.
- **Requests.** Every request is signed and encrypted with the helper's key, carries the time (a minute of clock difference is refused) and can be used once, so a copy of it is refused. Replies are signed and encrypted the same way. Requests must come from the paired extension, to `127.0.0.1` by that address, and skip the desktop key only for these routes.
- **No luck.** A helper can report that nobody at a company helped. That marks the company **No luck · helper**; the report alone starts no chat. The report can also ask Nod to open the company's apply chat; that goes through the same check as [Nod starts one by itself](#nod-starts-one-by-itself): only while your rules or an enabled schedule tell Nod to apply when a company is marked no luck, not while preparation is paused or in quiet hours, within your daily limit for chats Nod starts, and at most 5 a day for each helper. When it does not start, the reason is saved as the `autoApply` entry in `setup_status` and the helper is told. The chat carries none of your words; ticking **No luck, apply here** continues it as you.
- **Limits.** A helper can add 30 new companies a day; people it logs through an invite start as invited. Revoke a helper from the **Helper** tab and it stops working at once; pairing the same extension again replaces its old key.
