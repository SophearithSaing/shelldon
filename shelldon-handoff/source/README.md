# Shelldon

Shelldon is a desktop PR review workspace for developers reading unfamiliar changes. It helps reviewers follow the source, ask questions at a line or range, and track what they understand. A future implementation would use the reviewer’s installed harness. The prototype runs locally with fictional PRs and clearly labeled scripted results.

## GPUI desktop direction

The **Pull requests** library and **Dark · Review with conversation open** are the two visual references for the Rust/GPUI implementation. Solid panes dock directly beneath workspace tabs. A 28px status line shows contextual shortcuts or branch and revision. The review uses 11px monospaced paths, 12px source on 27px rows, and dedicated addition/deletion fills. The HTML prototype is an interaction reference.

The native preview is 1440 × 960, with a 112px toolbar stack, 190px file tree, flexible code pane and 350px Conversations panel in Files changed. Independent 40px rails free up room for the code. This is a mouse-and-keyboard desktop design; the prototype minimum width is 1120px.

The trial identity pairs a compact vector turtle with a terminal cutout and live lettering. Evergreen and leaf-green variants sit directly on the light and dark toolbars; a tile version is used as the favicon. The same turtle thinks on the Quiz card and works at a laptop on the Semantic review card. Both illustrations, DM Sans, JetBrains Mono, and Google Material Symbols Outlined are local. See [Brand identity](design-system/brand/README.md) and [Design requirements](design-system/requirements.md).

## Review flow

1. In Workbench, select **Shelldon**. Use **Open prototype** or visit `/designs/shelldon/index.html`. The new and archived workspaces have separate theme preferences. The prototype opens dark on a first visit; the theme toggle keeps the current review state.
2. Filter by repository and status, or press `/` to search. Select a result to preview it with the mouse or arrow keys. Double-click or press Enter to open it. **Continue review** opens the complete demo, **#248 — Deduplicate concurrent session refreshes**. Its preview also links to individual files. PR workspace tabs retain their own active features and drafts. The Overview includes branches, author and commits.
3. **Files changed** shows a loading state on first entry and then one continuous diff. Click to expand or collapse a folder, or select a file to jump to its diff. Choose **Mark block understood** for one diff block, or select lines and choose **Mark N lines understood**. Marked lines fold into a summary; **Show lines** reveals them without clearing progress. The progress bar counts unique marked lines across the PR.
4. Ask about a line or range in the diff. **Open in panel** opens the same conversation in the right panel; **Show inline** restores the range and transcript below the source. Replies and unsent follow-ups are shared. The right panel starts collapsed and empty.
5. **Quiz** and **Semantic review** generate only on explicit request. Jobs can be cancelled; results remain in their originating PR. Quiz length is driven by the returned questions; Semantic review groups related excerpts with links back to the full files. The review tab counts are based on generated results.
6. In Overview, **Demo: add 2 commits** lets you try refreshing. Source stays readable while refresh is in progress. A new revision clears the line marks, keeps conversations and drafts, and marks generated results outdated; refreshing results is a separate manual action.

Other PRs demonstrate workspace tabs and Overview. The demo has no GitHub connection or real agent calls. Review state resets on reload; the theme choice is saved locally.

## Sources and checks

- [Rust/GPUI handoff](design-system/gpui-handoff.md) maps the browser-dependent parts of the mockups to native layout, controls, state, and rendering.
- `design-system/tokens.css` and `design-system/spec.json` define both appearances. `design-system/ui.css` styles the prototype and gallery fragments.
- Eighteen gallery snapshots include **Review · Inline composer** and **Review · Inline conversation** under Desktop workspace. The separate prototype also includes Overview and quiz results. Regenerate fragments with `node public/designs/shelldon/prototype/build-screens.mjs`.
- Run `npm run check:designs -- --project shelldon`, `npm run test:designs -- --project shelldon`, and `node --test public/designs/shelldon/prototype/conversations.test.js`.
- See [validation](design-system/validation.md). This is a draft for visual feedback.
