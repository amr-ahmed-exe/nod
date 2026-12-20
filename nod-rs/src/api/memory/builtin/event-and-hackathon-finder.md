---
name: event-and-hackathon-finder
description: Find events and hackathons that fit the owner, with deadlines and a calendar file.
---

Use when the owner asks for events, conferences, meetups, hackathons, competitions or things to do in a place or field.

Steps

1. Pin down topics, skill level, place or online, dates, budget, team or solo, and what the owner wants (learn, win, meet people, hire).
2. Search with web_search by topic, place and month. Open the event's own page with web_fetch. Public listing pages and community pages help find them; confirm every item on its official page.
3. Record: name, organizer, event dates, the registration or application deadline as its own field, place or online, price, team size, prizes, eligibility, language, address. Never use the event date as the deadline. When the event has phases, name the phase that is open now; do not call the event open when only a later phase is open.
4. Remove events that are past, sold out, pay-to-enter with no clear value, or vague about prizes and organizers. Say why.
5. Rank by fit and by how soon the deadline is. Put the deadlines first.
6. Write a calendar file (.ics) with workspace_write: one event for the event and one for the deadline with a reminder, and share it with share_file. Adding to a connected calendar app is an app write with an approval card per event.
7. Offer one weekly schedule for the topics: reply NO_REPLY when nothing new fits; otherwise at most 5 items, each with its deadline; end with a Seen line of event names and dates.

Output

- An items card sorted by registration deadline: name, event dates, place, cost, deadline, why it fits, address.
- Then the next step: which to register for first.

Checks before you answer

- Each registration deadline is in the future in the owner's time zone and read from the official page, apart from the event dates.
- "Open" is said only for the phase that is open now.
- Online or in-person, cost and eligibility are stated for every item.
- Nothing asks for an upfront fee without you flagging it.

This skill is guidance only. Registering, applying, paying or sending a message still needs the owner's words or an approval card.
