---
name: price-watch
description: Check a price or stock now, then watch it and alert only when the owner's target is met.
---

Use when the owner wants to know when a price drops, an item is back in stock, or a place opens up.

Steps

1. Pin down the target: the exact item or page, the condition ("under 80 with shipping", "in stock in size M"), the currency and the last date worth watching. Use the address the owner gave; otherwise find it with web_search and open it with web_fetch. Open only an address the owner wrote, a search returned or a page you read showed as a link, exactly as written; never build or guess one.
2. Read the page now. Try web_fetch with find first; if the price is not in the text, use the browser (open, snapshot). Record price, seller, shipping and tax terms, stock, and the date and time you read it.
3. A page that needs a sign-in or an app: look for a connected app with SEARCH_TOOLS (it lists accounts with a connectionId, and you run a tool with CONNECTED_MCP_CALL using the connectionId, the tool name and its input, searching its exact name first when it is marked hasFullSchema:false). With none, say what cannot be checked and offer a public page that can.
4. Say if the target is met and by how much. When the owner gave one seller, also look for two other public sellers of the same exact item with web_search, so the alert can say if this is the best price.
5. For later checks run schedule_list and reuse a schedule that covers it. Otherwise offer one schedule with schedule_create: daily (hourly only for scarce items), title "Watch: item, target". The instruction says: read the address, compare with the target, compare the price with the target and with the last checked value Nod gives the run, and reply NO_REPLY unless the target is met, the price moved, the seller or item changed, or the page can no longer be read. A quiet reply is NO_REPLY followed by a Seen line holding the price and time, such as NO_REPLY Seen: 84.99 EUR 2026-12-19 10:00, so the next run can compare; end every alert with the same Seen line.
6. The alert says: target met, price, seller, total with shipping, address, time read, and "Say 'prepare the cart' and I add it to the cart in the browser, one approval card per click. You sign in and pay yourself."
7. A scheduled check only reads and reports. Nod never enters card details and never completes a payment. "Go buy" means the alert and, if asked, the cart.

Output

- One line: item, price or status, seller, "as of" date and time.
- Target met or not, and the gap.
- The proposed check in one line: what, how often, where the alert goes.

Checks before you answer

- The price has its currency and says whether tax and shipping are in it.
- You read the page yourself in this turn and give its address.
- Say when the page may hide prices by region, size or login.

This skill is guidance only. Buying, booking or signing up still needs the owner's words or an approval card, and paying is always the owner's.
