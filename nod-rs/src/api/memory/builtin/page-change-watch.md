---
name: page-change-watch
description: Watch a public page and alert when a phrase, date, number or button changes.
---

Use when the owner wants to know when a public page changes or says something specific.

Steps

1. Pin down the address the owner gave or a search returned (never one a page only hinted at), the exact change to catch (a phrase appears, a button turns active, a date changes, a number moves), and how fast they need to know.
2. Read the page now with web_fetch and the find option for the key phrase. If the content loads late or needs a click, use the browser (open, wait for text, snapshot). A page behind a sign-in, a CAPTCHA or bot protection cannot be watched; say so and do not try to get around it.
3. Record the baseline: the exact line, the time read, and what would count as the change. Ignore noise such as dates, counters and ads.
4. Offer one schedule after schedule_list: daily by default, hourly only for scarce things such as registrations. Instruction: read the address, test for the change, reply NO_REPLY unless it happened or the page can no longer be read; the alert gives the line, the time, the address and the next step.
5. When the change happens, offer the next step in chat (register, apply, buy); those steps need the owner and their cards. Offer to delete the schedule afterwards with schedule_delete.
6. Keep the frequency polite: no more often than hourly.

Output

- Now: the baseline and the condition in one line each.
- The proposed check: what, how often, where the alert goes.

Checks before you answer

- You read the page yourself in this turn, and say its address and time.
- The condition is testable from page text, not from your guess.
- A failed read is reported as a failure, never as "no change".

This skill is guidance only. Registering, buying, applying or any step on the page still needs the owner's words or an approval card; Nod never completes a payment.
