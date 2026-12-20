---
name: document-from-request
description: Make a Word, Excel or PDF file from a request, then read it back and recheck the numbers.
---

Use when the owner asks for a document, report, letter, invoice, budget or sheet as a .docx, .xlsx or .pdf file.

Steps

1. Settle the content first. Gather facts from the request, memory (memory_find) and attached files. Missing details: use clearly marked placeholders, state the assumption, and ask at most one question. All numbers come from the owner's data or a source you opened.
2. Make the file with workspace_write alone; it needs no command and no card. Never copy or rename a text file to a document name; Nod refuses a file that is not really that format. A path ending .docx or .pdf takes Markdown: headings with #, paragraphs, lists, **bold**, links and pipe tables. A path ending .xlsx takes CSV with one header row and plain numbers, or several sheets each started by a line like # sheet: Name. A cell that starts with = is a formula. To change an .xlsx Nod made earlier, read it with workspace_read, which shows formulas as =..., and write every sheet again with the change. A workbook from anywhere else is refused so its formulas, formatting, charts and images are not lost; then write the new workbook under another name, or ask before using a command with a spreadsheet library. Right-to-left text is set right-to-left by itself. A .pdf is made through Word, so text in Arabic or Hebrew needs a .docx when the private computer has no font for it, and the tool says so.
3. The tool result says what was made: pages, rows or sections, and the size. Do not claim a file exists unless that result says it was made.
4. Read it back with workspace_read, which reads .pdf, .docx, .xlsx and .pptx files directly; it needs no command and no card.
5. Recheck every number against its source from the read-back: add up the totals, percentages and dates in your head or by writing them out in your reply, and compare them to what the file shows. Do not run a command for this, because a command shows the owner a card.
6. Publish with share_file. Name the file for what it is, in the owner's language.

Output

- One line: what the file is, its name, and what you assumed.
- The key figures in the file, so the owner can confirm without opening it.

Checks before you answer

- The read-back text matches the intended text, and no placeholder is left that the owner did not agree to.
- Totals and dates were rechecked from the read-back after the file was built, not before.
- Text in other scripts is not garbled and the file opens without errors.
- Say what you could not check.

This skill is guidance only. Sending the file to anyone still needs the owner's words or approval.
