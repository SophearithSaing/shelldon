# Quiz · New commits, refresh needed

## Purpose

Make the earlier-revision notice and manual refresh action visible in the static gallery. Existing questions remain readable; they are not silently replaced or presented as current after source updates.

## Entry and controls

Reached after a generated `quiz` exists, new commits are simulated/detected, and the user explicitly refreshes PR source through `review-new-commits` → `review-refreshing`. The snapshot has source revision 2 (five commits), with generated results still pinned to revision 1.

- The notice directly below feature tabs reads “New commits · This quiz is from an earlier revision.”
- **Refresh quiz** explicitly starts `quiz-loading` with Refreshing quiz wording. Completion replaces the result for the new revision and returns to `quiz`; practice answers reset only after successful completion.
- Cancel during refresh restores this outdated readable result and retains answers. Merely opening this screen, switching tabs or reentering the PR never starts generation.
- Question counts and navigation still derive from the retained question array, not a fixed question total. Old source links are demo fixtures; real implementations must retain revision-pinned source rather than reinterpret old coordinates.
- Conversations remains collapsed by default; the refresh action never expands it. Questions, drafts and the panel choice are independent of the regeneration notice.

Static controls are inert. Use the clickable prototype to test transitions; the demo uses fixed source/questions and timed simulation, not an actual harness or GitHub connection. Network/error/retry integration remains future work. Status: draft.
