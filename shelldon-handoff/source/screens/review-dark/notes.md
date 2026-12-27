# Dark · Review with conversation open

## Purpose

Dark desktop reference. A 190px file tree and 350px conversation pane dock against a continuous diff. Use solid charcoal surfaces separated by 1px dividers, dedicated green/red diff fills, a 112px toolbar stack and a 28px status line.

In the file tree, `src/auth/store.ts` has a checkmark because all eight diff rows are understood. `refresh.ts` still shows M: 15 rows in its first hunk and all four in its second are marked. Together they account for 27 of 52 rows (52%). Revealing folded lines preserves the checkmark; unmarking any row in `store.ts` removes it.

This later-state fixture has an existing conversation open and the `tests` folder collapsed. The actual app starts with folders expanded, zero lines understood and Conversations collapsed and empty. The draft leaf-green turtle and live wordmark sit directly on the dark header.

## Controls and transitions

Same behavior as `review`: file jumps, line/range questions, shared inline/panel replies, Understood, source Refresh and panel collapse. The sun control switches to light mode in the clickable prototype, keeping drafts, selections, timers and scroll. Theme choice is global across PRs and stored locally; other work is page-memory only. Static gallery controls are inert.

Review text/diff/selection/focus contrast and original image edges at native size. Status stays draft pending visual feedback; this is not a full accessibility audit. The Workbench shell theme is separate.
