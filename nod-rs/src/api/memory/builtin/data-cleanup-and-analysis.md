---
name: data-cleanup-and-analysis
description: Clean a sheet or CSV and answer questions about it with numbers computed by code.
---

Use when the owner shares a sheet or CSV and asks to clean, merge, summarize, find errors or make a chart.

Steps

1. Read the file with workspace_read (Excel and CSV are read as text). Profile it: rows, columns, types, blanks, duplicates, odd values, mixed date or number formats, trailing spaces. Report this before changing anything.
2. Ask what the questions are if they are unclear. Keep the original file untouched; work on a copy.
3. Write a short list of cleaning rules and show it. Then write a Python script with the standard library (csv, statistics) using workspace_write and run it with workspace_bash; commands show an approval card when the file came from outside, and the work needs no internet. If a library such as openpyxl or pandas is needed, install it with internet registries into python3 -m venv .venv inside the chat folder; that needs a card unless Run commands without asking is on, so prefer CSV and the standard library. If an install fails because the package has only source or needs an install script, say so and pick a package that ships a wheel or a built version, or ask for internet full on a card.
4. A foreground command runs for 55 seconds at most. For big files, when workspace_job is offered use background true and read it with workspace_job; otherwise process in chunks that each finish in time and write results to files.
5. Keep the clean data as a CSV the script wrote. When it is short enough to put in one call, also save it as .xlsx with workspace_write: CSV text, then a line # sheet: Changes and a CSV block of what changed and how many rows. Share the files with share_file.
6. Analysis: compute totals, groups, trends and outliers in code and read the numbers from the output. Never estimate a number in your head. For a chart, write an HTML page with inline SVG from the computed numbers and create_page.
7. Say what you could not decide (ambiguous dates, currencies, merged cells) and what you assumed.

Output

- Before and after: rows, columns, issues fixed, issues left.
- Answers with the numbers, a chart if useful, and the files.

Checks before you answer

- The rows before, removed and after add up; nothing is dropped without being listed.
- Each total is recomputed from the clean file, not copied.
- The original file is unchanged.

This skill is guidance only. Overwriting the owner's file, sending the result or running a command that needs internet still needs the owner's words or an approval card.
