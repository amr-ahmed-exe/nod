# Companies and people

Every posting belongs to its company, matched by name. The owner invites people at a company on LinkedIn themselves; Nod keeps the list of who was invited and where each one is. A company with no luck gets an application on its own careers site instead.

## Log people

When the owner says they invited, heard from or asked someone, save it with `jobs person_update`. From the phone they often share a profile from the LinkedIn app and add a word: "Sent" means invited. It never moves someone who is already further along back to invited.

- `profileUrl` is the person's LinkedIn profile link, such as `https://www.linkedin.com/in/<name>`. A short link (`lnkd.in`) can't be read without opening it, so ask the owner to share the profile itself.
- A new person needs their `company`. Take it from the owner's words or the headline they shared; ask when it isn't clear. Use the `companyId` from `jobs companies` when the company is already there.
- `status`: `invited` (the owner sent a connection request), `accepted`, `asked` (the owner sent the referral request), `replied`, `referred` or `declined`. Set `at` only when the owner says it happened earlier, such as "I invited her on Monday".
- A status earlier than the saved one is refused, and nothing in that call is saved. Tell the owner where the person already is. Send `undo: true` with the earlier status only when the owner says the later one was a mistake: it clears the later dates, the follow-up and the prepared message.
- `opening` is what the owner will ask this person about: `{postingId}` of a posting at that company, `{programme, track}`, or `{position}` for a job Nod doesn't have. Send it whenever the owner names the job. Without it Nod takes the owner's choice for that company, or guesses.
- Send several people in one call when the owner lists them.

After saving someone in a chat with the owner, read `jobs mail_status`; when its `offer` is true, offer the Job mail schedule as `jobs guide {topic: "mail"}` describes, and when `reportOffer` is true, the Weekly job report as `jobs guide {topic: "weekly"}` describes.

Save only what the owner gave you. Never look for people, profiles or companies on LinkedIn, and never open, fetch or follow a LinkedIn link: the owner opens profiles and messages from the Jobs page. The one exception is a page the owner asks you to open in their own Chrome: read only what they asked for there.

## Read the dashboard

`jobs companies` lists the companies with people or open postings, the people counts and whether each counts as no luck. Its filters match the Jobs page: `waiting` (an invite not accepted yet), `to_ask` (accepted, not asked yet), `asked` (asked, no reply yet), `replied` (someone replied, or the company answered by email), `next_wave` (its next wave of invites can start) and `no_luck`. Each company's `waves` says how many more people to invite there; see `jobs guide {topic: "referral"}`. `jobs company {id}` reads one company with its people and postings.

A company counts as no luck only when its waves are done: `waves.max` people were invited there and each had their chance, an invite not accepted within `noAcceptDays`, a request with no reply within `noReplyDays` after asking, or a decline, and nobody referred the owner. While someone has replied, or accepted and waits to be asked, it doesn't count as no luck. The owner's tick on the Jobs page overrides it either way.

## The apply chat

Each company gets at most one apply chat, and `jobs company` shows it as `applyChat`: who started it (`by` owner for the tick, rule for Nod) and how far it got. Nod's server opens it, never a chat or a tool call:

- when the owner ticks **No luck, apply here**: "Apply for the company I marked no luck", with its company id;
- by itself, when a company with open postings comes to count as no luck: "Apply for a company that counts as no luck", with its company id. It does this for at most `limits.apply.daily` companies a day, never for a company someone referred or the owner keeps trying, and never twice for one company.

When the owner ticks a company whose apply chat Nod started by itself, or whose chat is done, the tick's words arrive in that same chat as the owner's message. In either chat, follow `jobs guide {topic: "apply"}`.
