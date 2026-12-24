# CV PDFs

## The main CV's PDF

Referral requests and anything else the owner sends to people use the main CV unchanged:

- a CV uploaded as a PDF: that original file, whatever happens to its text;
- a CV uploaded as Word: the PDF made from its current text, below. When its text changes, Nod drops the old PDF.

To send it, call `jobs cv_file` (or `jobs cv_file {id}` for another CV), then `share_file` with the `workspaceFile` it returns. If it says the CV has no PDF for its current text, make one first.

## Make the PDF of a Word CV

The workspace `write` tool makes a PDF from Markdown with LibreOffice when the path ends `.pdf`. It needs no command and no card.

1. Call `jobs cv_get {id}`. Note its `revision` and `pdfFile`, the one path Nod accepts the PDF from: `shared/career-ops/output/cv-<id>.pdf`.
2. Write the CV's Markdown to `pdfFile`, unchanged. This is not tailoring: no job keywords, no reordering, no summary rewrite. When the write is refused, tell the owner the reason.
3. Save it with `jobs cv_save {id, pdf: true, revision}`, using the `revision` from step 1. If the text changed since, make the PDF again.

## Tailored CVs

A tailored CV is made only when Nod applies through a company's own application form, as `jobs guide {topic: "apply"}` describes, never while scoring or asking for a referral. It is for that one posting and never replaces the main CV. Below, `<id>` is the posting's id.

1. Call `jobs cv_get` for the main CV's Markdown.
2. Read the posting on the company's own page. Take 15 to 20 keywords from it. Lead with what the main CV already shows, reorder bullets and projects by relevance, and work a keyword into an existing achievement only where the CV supports it. Never add a skill, figure, date, link or result that the CV doesn't have, and keep each job title as the CV writes it.
3. Write the tailored Markdown to `shared/career-ops/output/tailored-<id>.pdf` with the workspace `write` tool.
4. Read that PDF back with the workspace `read` tool and compare every company, title, date, figure and link with the main CV's Markdown. Fix each difference and write it again.
5. Save it with `jobs cv_tailored {postingId}`. Nod keeps it with that posting, shows it on the Jobs page, and returns `uploadFile`, a copy named for the owner, to upload on the form.
