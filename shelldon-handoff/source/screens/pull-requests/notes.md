# Pull requests

## Purpose

Find a PR and inspect it before opening a workspace. The desktop library docks a 200px scope column next to a 96px-row results list and a flexible detail pane. The selected result and the preview show the same PR. The status line keeps keyboard actions visible.

## Controls and transitions

- All is selected initially. Repository and status filters intersect and preserve search. `/` focuses search by title, repository, author or PR number. No match clears the preview.
- Click or use Up/Down to select. Double-click or Enter opens a workspace, reusing an existing tab. #248 is the full walkthrough. Continue review enters `review` via `review-loading` on first access; selecting a file from the preview jumps directly to that file after loading. Other PRs offer Overview only. The diff preview is read-only.
- Workspace tabs preserve file, feature, questions and quiz state. Close affects only the local tab, not the source PR; home remains available.
- Local harness/Demo is a status label, not a live connection or configuration control.

## Non-visible behavior

Prototype data is fictional and page-memory only. No live sync/import. A future implementation should show initial fetching, retained cached results with refresh errors, and retry without removing existing work. These are not implemented or approved states. Static gallery controls are inert. Native 1440 × 960, desktop targets below 44px intentionally accepted for this draft; keyboard focus must remain visible.
