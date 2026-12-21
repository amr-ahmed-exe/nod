---
name: meeting-notes-to-tasks
description: Turn meeting notes into decisions, action items with owners and dates.
---

Use when the owner shares meeting notes, a transcript or a recording summary, or asks what came out of a meeting.

Steps

1. Get the text: pasted, an attached file (workspace_read reads PDF, Word and text), or a note in a connected notes or meeting app found with SEARCH_TOOLS (it lists accounts with a connectionId, and you run a tool with CONNECTED_MCP_CALL using the connectionId, the tool name and its input, searching its exact name first when it is marked hasFullSchema:false). Say which source you used.
2. Extract four lists: decisions (what, who decided), action items (what, who, due date), open questions, and risks. Keep the speaker's words for anything unclear and mark it unclear.
3. Resolve dates: "next Friday" becomes a real date in the owner's time zone using today's date. Say when a due date was not stated.
4. Look in the connected task app (SEARCH_TOOLS "create task", "list tasks") for items that already exist. Do not duplicate them.
5. Show the list, then offer to create the new tasks. Creating them is one connected-app write per task; the owner sees one approval card per task.
6. Draft a follow-up message to attendees with decisions and action items. Show it in chat; do not send it.
7. Offer a one-time reminder before the earliest due date with schedule_create and runAt.

Output

- One line: "3 decisions, 6 action items (4 with owners), 2 open questions."
- The lists as tables, then the follow-up draft.

Checks before you answer

- Every action item traces to a line in the notes; none is invented.
- Each item has an owner or says "unassigned", and a date or "no date".
- Names and numbers match the notes exactly.

This skill is guidance only. Creating tasks, sending the follow-up or adding calendar events still needs the owner's words or an approval card.
