---
name: document-from-request
description: Make a Word, Excel or PDF file from a request, then read it back and recheck the numbers.
---
Use when the owner asks for a document, report, letter, invoice, budget or sheet as a .docx, .xlsx or .pdf file.

Steps
1. Settle the content first. Gather facts from the request, memory (memory_find) and attached files. Missing details: use clearly marked placeholders, state the assumption, and ask at most one question. All numbers come from the owner's data or a source you opened.
2. Write the content in the private computer, not in chat. Pick the route that needs no download:
   - Word: write a clean HTML file with workspace_write, then convert with LibreOffice: soffice --headless --convert-to docx file.html
   - Excel: write a CSV with one header row and plain numbers, then soffice --headless --convert-to xlsx file.csv. For formulas or formatting you control, pip install openpyxl; set internet to true on that command, which shows the owner an approval card.
   - PDF: convert the HTML with soffice --headless --convert-to pdf file.html
3. Shell commands go through the normal approval and run without internet unless you set internet to true. Do not claim a file exists until the command succeeded.
4. Read it back from the file itself with workspace_read, which reads .pdf, .docx, .xlsx and .pptx files directly; it needs no command and no card.
5. Recheck every number against its source: recompute totals, percentages and dates with python3, and compare to what the file shows.
6. Publish with share_file. Name the file for what it is, in the owner's language.

Output
- One line: what the file is, its name, and what you assumed.
- The key figures in the file, so the owner can confirm without opening it.

Checks before you answer
- The read-back text matches the intended text, and no placeholder is left that the owner did not agree to.
- Totals and dates were recomputed after the file was built, not before.
- Text in other scripts is not garbled and the file opens without errors.
- Say what you could not check.

This skill is guidance only. Sending the file to anyone still needs the owner's words or approval.
