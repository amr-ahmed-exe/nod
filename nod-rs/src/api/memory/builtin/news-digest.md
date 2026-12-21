---
name: news-digest
description: A short sourced digest of news on chosen topics, daily or weekly.
---

Use when the owner asks for news, a daily or weekly digest, or updates on chosen topics.

Steps

1. Pin down up to 5 topics, the region, the languages, sources to prefer or avoid, how many items, and the delivery time in the owner's time zone.
2. Search each topic with web_search using date words ("today", the month and year) and in the owner's languages. Run searches at the same time. Open the best sources with web_fetch for the facts, not just the headline.
3. Merge reports of the same event into one item. Keep what happened, when, who, and the one thing that changes something for the owner.
4. Check an important or surprising claim against a second independent source. Mark opinion and analysis as such.
5. Write 5 to 8 items: headline, one or two lines, why it matters to the owner, source name and address, date.
6. Offer one schedule after schedule_list: weekday mornings, title "News digest". Instruction: search each topic with web_search, open the best sources with web_fetch, drop any story whose key is in the last Seen line, reply NO_REPLY when no new story is material, else give 5 to 8 items; end with a Seen line of short story keys.
7. Say plainly when a topic had no real news.

Output

- The digest in the owner's language, under 250 words, grouped by topic.
- The schedule line.

Checks before you answer

- Each item is dated inside the window and has a source you opened.
- No story appears twice; contradictions are shown.
- No long quote of an article; paraphrase and link.

This skill is guidance only. Posting, forwarding or sending the digest to anyone still needs the owner's words or an approval card.
