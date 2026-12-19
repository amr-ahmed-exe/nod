---
name: fare-watch
description: Watch a flight, train or hotel price and alert below the owner's limit.
---

Use when the owner wants to know when a fare or hotel rate drops, or to find the cheapest day to travel.

Steps

1. Pin down route, dates or a flexible window, passengers, bags, the highest price the owner would pay, and the currency.
2. Read two or three public price pages with the browser (open, snapshot) or web_fetch. Many fare pages load prices late: wait for text, then snapshot. If a page hides prices or asks for a sign-in, say so and use another public page.
3. Record cheapest price per date, the seller, stops, baggage, and the time read. Say which dates are cheapest and by how much.
4. Offer one schedule with schedule_create after schedule_list: daily, title "Fare: route, dates". The instruction says: read the same pages, compare with the limit and with the last checked value Nod gives the run, reply NO_REPLY unless a price is under the limit or has dropped more than 10 percent, then give price, dates, seller and address. A quiet reply is NO_REPLY followed by a Seen line holding the cheapest price, its dates and the time, so the next run can compare; end every alert with the same Seen line.
5. Stop suggesting the schedule after the travel date. Offer to delete it with schedule_delete.
6. The alert says that fares change in minutes and cannot be held, and what to check on the seller's page before paying.

Output

- Best option now: price, dates, seller, as-of time. The limit and the gap.
- A small table of the cheapest dates in the window.
- The proposed check in one line.

Checks before you answer

- Prices include the same baggage and taxes when you compare them.
- Each price shows its page address and read time. Currency is stated.
- Say when a result may differ by country or sign-in.

This skill is guidance only. Booking, paying or holding a fare still needs the owner's words or an approval card; Nod never completes a payment, the owner pays.
