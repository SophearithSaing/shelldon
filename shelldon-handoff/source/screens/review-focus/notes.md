# Review · Panels collapsed

Same review as `review`, with both side panels collapsed to independent 40px rails. Code receives all remaining width; global and PR feature navigation remain unchanged. Each rail has an accessible Expand control using the same Material chevron as the expanded-panel Collapse control.

In the prototype, reopening either panel restores its selected item, draft and transcript; toggling also preserves scroll. Collapse preferences are PR-local and shared between Files changed and Semantic review. Open in panel reopens Conversations explicitly. Code markers and Show inline reopen the same conversation beneath its primary source range. Replies and drafts are shared, not moved/copied between views. No empty, loading or error state is implied by collapse. This gallery fragment is static; use the prototype to test toggles. The expanded counterpart is `review`; the home destination is `pull-requests`.
