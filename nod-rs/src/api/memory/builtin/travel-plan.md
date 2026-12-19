---
name: travel-plan
description: Build a day-by-day trip plan with costs and entry rules; books nothing.
---

Use when the owner plans a trip, a weekend away or a work journey, or asks what to do in a place.

Steps

1. Pin down dates (or flexibility), travellers, budget with currency, interests, pace, home city and anything fixed (a meeting, a wedding). Ask one question at most with ask_user; assume the rest and say what you assumed.
2. Entry rules: read the official government page for the traveller's passport and destination with web_search then web_fetch. Give the date of the page. Say that rules change and the owner confirms before booking.
3. Transport and stays: read public price pages for two or three options each with the browser or web_fetch. Note price, duration, baggage and cancellation terms. Do not log in.
4. Build the plan day by day: morning, afternoon, evening, with travel time between places, opening hours, closing days and a rest block. Group by area to avoid backtracking.
5. Put costs in a table (transport, stay, food, activities, buffer 10 percent) in one currency and say the exchange date used.
6. Save the plan with workspace_write as a Word or PDF file (Markdown to .docx) and share it with share_file. For a calendar, write a .ics file the owner imports; adding events to a connected calendar app is an app write, one approval card per event.
7. For a price that may move, offer the fare-watch skill.

Output

- Summary line: dates, places, total cost, what is not booked.
- Day-by-day list, then the cost table, then entry rules with their dates, then open choices.

Checks before you answer

- Dates, weekdays and time zones are consistent, and no day is overfull.
- The total equals the sum of the rows. Every price shows its source and date read.
- Say clearly what is unverified (a visa rule, an opening hour).

This skill is guidance only. Booking, paying, adding calendar events or sending a request still needs the owner's words or an approval card; Nod never completes a payment.
