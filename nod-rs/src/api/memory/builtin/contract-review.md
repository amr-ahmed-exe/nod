---
name: contract-review
description: Read a contract and list risky clauses and questions to ask. Not legal advice.
---

Use when the owner shares a contract, lease, offer letter, NDA, terms of service or invoice terms and asks if it is safe to sign.

Steps

1. Read the whole file with workspace_read (PDF, Word and text work). A scanned PDF has no text: say so and ask for a text version, or offer OCR (pdftoppm and tesseract) as a command, which shows an approval card.
2. State the type, the parties, the dates, the money, the term and the governing law in five lines.
3. Go clause by clause through: payment and late fees, term and auto-renewal, termination and notice, liability and indemnity, intellectual property, confidentiality, non-compete and exclusivity, data and privacy, changes by one side, dispute resolution, penalties.
4. For each risk: quote the clause (short), name the page or section, say in plain words what it means for the owner, rate it low, medium or high, and suggest wording or a question to ask the other side.
5. List standard protections that are missing.
6. Say what depends on local law and that a lawyer should review high-stakes or high-value contracts. This is not legal advice.
7. Offer a Word file of the review with workspace_write and share_file. Offer a draft email asking for the changes; do not send it.

Output

- A line: "2 high risks, 4 medium, 3 missing protections."
- A table: section, quote, meaning, rating, suggested change. Then questions to ask.

Checks before you answer

- Every flagged risk quotes the text and its place; no risk comes from memory of a "typical" contract.
- Dates, amounts and names are copied exactly and checked against the file.
- You said what you could not read.

This skill is guidance only. Signing, sending changes or replying still needs the owner's words or an approval card.
