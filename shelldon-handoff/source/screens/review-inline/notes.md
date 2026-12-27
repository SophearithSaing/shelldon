# Review · Inline composer

In `review`, select the deleted lines 17–19 in `src/auth/refresh.ts` by dragging, or activate a line number and Shift-select the range. The old-line anchor identifies the removed code. Insert the composer directly below the selection and focus the question field. Keep Conversations collapsed until explicitly opened.

**Ask question** rejects blank or whitespace-only input. On success show `review-inline-reply`. Preserve the draft when sending fails. **Cancel** and Close return to `review` after confirming discard of a nonempty initial question. **Mark 3 lines understood** toggles progress independently of sending.

In GPUI, keep the composer in the diff list as a variable-height item. Align it with the source text and use half the visible code pane width, keeping at least 360px when space allows. The same sizing applies to `review-inline-reply`. Preserve the selected range and make the actions visible without moving the file tree or overlaying subsequent source rows.
