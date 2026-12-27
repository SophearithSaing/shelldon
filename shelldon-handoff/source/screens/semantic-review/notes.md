# Semantic review · Grouped changes

## Purpose and layout

Ready results follow `semantic-start` → `semantic-loading` → `semantic-review`. Opening the tab never generates automatically. Once ready, Semantic review shows the actual group count (three in the demo), including when another PR feature is selected. Revisiting restores groups without regeneration.
Review related changed hunks together across files. The left panel selects intent groups, the center shows excerpts, and Conversations stays on the right. This is not the whole-file Files changed view.
Conversations is collapsed by default with no sample transcript. Asking from a source excerpt stays inline until the user chooses Open in panel. Generating groups does not expand the panel; a prior explicit user choice remains PR-local.

File excerpts share the 32px pinned header, 11px monospaced path and 1px dividers from `review`. **Mark block understood** sits on the excerpt header and applies only to that excerpt. **Full file** opens the source line in the continuous Files changed view, revealing it if folded.

## Controls and state

- Select a group to see its rationale and related source/test/store ranges. Groups can overlap; a file is counted once in Understanding.
- Group list entries show number and title side by side, with only the unique file count beneath, aligned to the title. Long titles deliberately ellipsize; the full title is available on hover and in the selected group heading.
- Marked rows fold and stay in sync with Files changed and any overlapping groups. Select rows for finer control. The green Understanding bar counts unique marked rows across the PR, not the number of excerpts.
- No group-level question action is provided: backend support is not available yet. Questions from individual lines/ranges retain the same inline/panel views as `review`, without copying transcripts. Show inline returns to the source range in Files changed.
- Group and Conversations panels collapse independently; expanded/collapsed state and drafts are shared across PR features. PR feature navigation returns to Files changed, Overview or Quiz; global navigation returns to `pull-requests`.

Static gallery controls are inert. Prototype uses fictional, precomputed groups, simulated loading/cancellation and labeled simulated replies, not a connected harness. Real harness generation/error/outdated-revision integration remains future work; preserve source, groups and drafts on errors rather than treating a failed pass as an empty successful result. Status remains draft.
