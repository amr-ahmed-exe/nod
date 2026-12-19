---
name: presentation-from-notes
description: Turn notes into a slide outline, speaker notes and a finished deck file or page.
---

Use when the owner asks for a presentation, a pitch, slides or a talk from notes, a document or a topic.

Steps

1. Pin down the audience, the goal (decide, learn, sell), the time in minutes and the language. Assume one slide per 1 to 2 minutes. Ask at most one question.
2. Read the source notes or files with workspace_read. Pull out the one message, three to five supporting points and the facts and numbers that prove them. Keep each number's source.
3. Write the outline: a title for each slide that says the point, three bullets at most, one visual idea, and speaker notes of 2 to 4 sentences.
4. Build the deliverable. Fastest: an HTML slide page with create_page (one section per slide, arrows to move, no outside links). Also write the outline and speaker notes as a Word or PDF file with workspace_write. A PowerPoint file needs python-pptx installed with pip using internet registries, which needs a card unless Run commands without asking is on; offer it only if asked. If an install fails because the package has only source or needs an install script, say so and pick a package that ships a wheel or a built version, or ask for internet full on a card.
5. Charts: draw small inline SVG in the page from numbers you computed; label axes and units.
6. Share the files with share_file and tell the owner how to export to PDF from the page.

Output

- The outline as a numbered list of slide titles with the one-line point of each.
- The files, and what to change first.

Checks before you answer

- Every number on a slide matches the source and its unit.
- The slide count fits the time; no slide has more than 5 lines.
- Text is readable at a distance: short lines, high contrast.

This skill is guidance only. Sending the deck, publishing it or changing a shared file still needs the owner's words or an approval card.
