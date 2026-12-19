---
name: learning-plan
description: Make a weekly study plan with practice questions and spaced review.
---

Use when the owner wants to learn a skill, prepare for an exam or a job, or keep a topic fresh.

Steps

1. Pin down the goal and the date, the time per week, the current level (ask three short diagnostic questions with ask_user, or read their work) and the language. Say what you assumed.
2. Look up the real syllabus or the skills list for the goal with web_search and web_fetch (an exam page, a job posting, an official course outline). Cite it.
3. Build the plan by week: topics in order, free resources first, one small project or exercise each week, and a checkpoint every 2 to 3 weeks. Leave a catch-up week.
4. Write a question bank with workspace_write as a CSV (text that workspace_edit can change): question, answer, topic, box number, next due date. Make the questions test recall and use, not wording.
5. Spaced review: use boxes with gaps of 1, 3, 7, 14 and 30 days. A correct answer moves up a box; a wrong one goes back to box 1.
6. Offer a schedule (3 times a week, short): the run only reads: it opens the question file with workspace_read, picks 5 questions whose due date has come and asks them. The owner answers in chat; in that chat turn, mark right and wrong, explain mistakes and update the box and due date with workspace_edit. The file lasts until the chat is cleared.
7. Each week summarize progress honestly: done, missed, next. Move the plan when the owner falls behind.

Output

- The plan as a week table; the first week in detail with a first quiz.
- The files and how the reviews will run.

Checks before you answer

- The plan fits the hours per week and the date; total hours are shown.
- Each question has a correct answer you checked against a source, and none is duplicated.
- Say which parts of the plan depend on resources you could not verify.

This skill is guidance only. Enrolling, buying books or courses, or sending anything still needs the owner's words or an approval card.
