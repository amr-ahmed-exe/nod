---
name: topic-monitor
description: Watch a competitor or topic on a schedule and report only material changes.
---

Use when the owner wants to keep an eye on a competitor, a market, a regulation, a technology or a name.

Steps

1. Pin down what to watch (company, product, topic), why it matters to the owner, and what counts as material: pricing, launches, hiring, funding, leadership, legal, outages, rule changes.
2. Choose public sources: the entity's own pricing, product, changelog, jobs and press pages, plus web_search with date words for news. Open each with web_fetch; use the browser only for pages that need it.
3. Save a baseline with workspace_write at shared/monitor/name.md: the date, one short fact summary per page, and the exact text of the lines that matter (prices, plan names, feature lists).
4. Offer one weekly schedule after schedule_list (daily for fast-moving topics). Instruction: re-read the pages, compare with shared/monitor/name.md and the last Seen line, reply NO_REPLY unless something material changed; else at most 6 lines: what changed, before and after, address, date read.
5. Note that a scheduled run cannot edit the baseline file; the owner or the next chat turn updates it with workspace_edit, otherwise the same change repeats. Say so in the alert: "tell me to update the baseline."
6. Separate fact from rumor. A change reported only by one unknown site is "unconfirmed".

Output

- Baseline: sources watched and the key facts.
- Alerts: change, before and after, source, date read, why it matters.

Checks before you answer

- Each change quotes both versions and the page address.
- A page that failed to load is reported, not treated as unchanged.
- Rumors are marked unconfirmed.

This skill is guidance only. Contacting anyone, posting or acting on a change still needs the owner's words or an approval card.
