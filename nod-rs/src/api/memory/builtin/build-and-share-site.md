---
name: build-and-share-site
description: Build a small one-file website or tool that works offline, test it, share it.
---

Use when the owner wants a landing page, portfolio, calculator, form, dashboard, game or small tool.

Steps

1. Pin down the purpose, the audience, the content they have (text, numbers, pictures), the language and direction, and the one action a visitor should take. Ask at most once.
2. Write one self-contained HTML file with workspace_write (inline CSS and JavaScript, no outside fonts, scripts, images or analytics: pages are shown in a sandbox with no network). Use semantic tags, a mobile-first layout, good contrast, keyboard focus, and right-to-left support when the language needs it.
3. Put real content in, not lorem ipsum. Where content is missing, mark it clearly for the owner. Do not invent testimonials, numbers or logos.
4. Test without a browser on the file: validate the HTML with python3 and its html.parser, find external addresses with workspace_grep (there should be none), check the widths in the CSS at 360 and 1280 pixels, and run the JavaScript logic with node on sample inputs.
5. Publish it inside Nod with create_page so the owner can open it, and give the file with share_file. A form cannot send data anywhere; say so, and offer a mailto link or a connected form app instead.
6. Putting it on the public web (a repository, hosting or a domain) is a separate step through a connected app, after the owner agrees and each write shows a card. Never deploy by yourself; Nod has no way to publish to the web on its own.
7. Offer two edits for the next round.

Output

- The page and file, and a three-line list of what it contains.
- What the owner must provide, and what is not done (hosting, domain, forms).

Checks before you answer

- No outside address appears in the file; it works from one file.
- Text is readable at 360 pixels wide; every link and button does what its label says.
- No claim on the page is invented.

This skill is guidance only. Publishing to the web, connecting a domain, sending forms or changing a repository still needs the owner's words or an approval card.
