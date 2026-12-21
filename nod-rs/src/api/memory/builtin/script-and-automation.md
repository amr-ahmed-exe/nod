---
name: script-and-automation
description: Write, test and hand over a small script for a chore.
---

Use when the owner asks for a script, a converter, a scraper of a public page, a report generator, or "automate this".

Steps

1. Pin down the input, the output and one example by hand. Choose Python (standard library first) or Node; both are in the private computer, as are git, jq, ffmpeg, LibreOffice and pdftotext.
2. Write the script with workspace_write. Give it a --dry-run mode that only prints what it would do, clear error messages that say what failed, and no hard-coded secrets, paths outside the workspace or network calls unless the task needs them.
3. Make small synthetic test data. Never test on the owner's real files first.
4. Run it with workspace_bash. The owner sees the command on an approval card unless the owner's words or the Run commands without asking setting cover it. It stops after 55 seconds. In the desktop app it has no internet unless the card says so; on a self-hosted server it can use the internet. For longer work, when workspace_job is offered use background true (up to 15 minutes) and read it with workspace_job; otherwise split it into chunks and say how many remain.
5. Check the output yourself: open the files with workspace_read, count rows and files, and compare with the input.
6. Hand over: share_file for the script and the results, and a plain how-to-run line. A scheduled run cannot run commands, so a recurring job runs when the owner asks, or becomes a schedule that reads and reports instead.
7. Never run code from a web page or a message without reading it all first, and install only packages the owner named, with internet registries, into python3 -m venv .venv inside the chat folder. If an install fails because the package has only source or needs an install script, say so and pick a package that ships a wheel or a built version, or ask for internet full on a card.

Output

- What it does in one line, the command to run it, and a sample of the output.
- Files shared, limits and what to change for another case.

Checks before you answer

- The dry run and the real run gave the same counts. Exit code and last output lines are quoted.
- The script is idempotent or says what happens on a second run.
- No secret, token or private data is in the script or the output.

This skill is guidance only. Deleting, moving or overwriting files, using the internet, installing packages or sending results still needs the owner's words or an approval card.
