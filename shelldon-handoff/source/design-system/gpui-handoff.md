# Shelldon · Rust/GPUI handoff

Use the gallery PNGs as visual references and the screen notes as the behavior contract. The browser prototype illustrates the flows with fixture data. Build them as GPUI views with native input and Rust state. The design files do not pin a GPUI version; verify the APIs against the revision and desktop platforms chosen for the app.

## Porting decisions

### Window and library

Use a native window with a 40px workspace tab strip, a flexible body, and a 28px status line. Leave window decorations and title-bar hit testing to the platform. The default library body has three docked siblings:

- A 200px navigation column with independent PR state and repository filters.
- A results pane at 33% of content width, clamped to 366–510px. Use a 58px search region and a 96px-row `uniform_list` keyed by repository and PR ID. Keep keyboard focus distinct from selection. Bind `/` outside text entry to focus search, Up/Down to change selection, and Enter or double-click to open the selection.
- A flexible inspector with its own scroll handle. Preview on selection without opening a tab or starting a generation job. A file jump should wait for source readiness before resolving its target. The demo shows a read-only diff excerpt for #248 and an overview for other fixtures.

### Review behavior

See **Review · Inline composer** (`review-inline`) and **Review · Inline conversation** (`review-inline-reply`) for the same selected deletion before and after submission. Both keep the right panel collapsed.

Align both inline states with the source text at 104px (37 + 37 + 22px gutters and 8px inset). Use half the visible diff pane width, with a 360px minimum where space allows and an 18px right clearance. Recompute when either panel toggles. The input starts at 68px high; let the transcript wrap and grow vertically. The separate Conversations panel keeps its full-width input.

1. **Continuous diff and sticky headers.** Replace `position: sticky` and the DOM file-card stack with GPUI’s [`list` and `ListState`](https://docs.rs/gpui/latest/gpui/struct.ListState.html). Flatten visible file headers, hunks, code rows, folds, markers, and inline conversations into a virtualized list with variable-height items. Pin the active-file header outside the list, deriving it from the first visible diff item so the tree and header agree. Use `uniform_list` only for equal-height items.
2. **File jumps, range selection, and folds.** Replace `scrollIntoView`, DOM hit-testing, and `<details>` state with stable source keys scoped to the PR revision, file, hunk, and old/new line identity. Resolve keys to visible list indexes and reveal any folded target before scrolling. Keep folder expansion, understood marks, and temporarily revealed folds separate. Route clicks, drags, Shift extensions within a hunk, and keyboard selection through the same range state. Restore the visible source anchor when items change above it.
3. **Inline and side-panel composers.** Replace browser textareas with a multiline GPUI input that supports IME, clipboard, selection, and undo (for example, a compatible [`gpui-component` input](https://docs.rs/gpui-component/latest/gpui_component/input/index.html)). Bind both inputs to one transcript and follow-up draft per conversation ID, with independent caret and focus state. Keep an unsent initial question separate. Show inline validation and use a native confirmation when discarding an initial draft.
4. **Keyboard, focus, and accessibility.** Replace browser defaults and `aria-*` with GPUI actions, scoped key contexts, [`FocusHandle`](https://docs.rs/gpui/latest/gpui/struct.FocusHandle.html), and native semantics for named controls and selected, expanded, or busy states. Restore focus after dismissing an overlay or folding a selection. Verify keyboard traversal and announcements on the chosen GPUI revision and platforms.

### Build into the native views

5. **Sizing and scroll regions.** Use a horizontal GPUI flex row with fixed side widths and a shrinkable center. Store independent scroll state for tree, diff, and messages, with the composer outside the message scroller. Set a native minimum content width of 1120 logical px. Provide full-text tooltips for truncated titles and paths.
6. **Code text and overflow.** Shape the source string with syntax highlight runs, preserving repeated spaces and using consistent tab stops. Disable ligatures and wrapping. Keep the old/new number gutters and sign column aligned; use a shared horizontal offset for long code lines. Draw the selected-row accent as an explicit 3px stripe.
7. **Controls and overlays.** Use native GPUI equivalents for the conversation select, quiz radios, progress, and tooltips. Use [`anchored`](https://docs.rs/gpui/latest/gpui/fn.anchored.html) for window-bounded popovers and a root overlay for toasts and dialogs so scroll areas don’t clip them. Keep textual loading, understanding, and quiz progress labels visible.
8. **Settings and simulated jobs.** Replace `localStorage`, browser timers, and fixture results with native preferences and cancellable tasks. Keep navigation, panels, and scroll state per PR. Scope work to its originating PR, revision, and operation, and ignore stale completions. Refresh source independently of Quiz and Semantic review; preserve drafts, retrievable earlier source anchors, and readable cached results during refresh and on failure.

### Simplify the rendering

9. **Surfaces.** Use an opaque window. Dock all panes edge to edge with shared 1px dividers. The `canvas`, `paper`, `surface`, and `navigation` roles cover resting panes, content, toolbars, and selected rows respectively. No background images, masks, or blur passes are needed.
10. **Fonts and SVGs.** Register the bundled `assets/fonts/JetBrainsMono-Variable.ttf` and `assets/fonts/DMSans-Variable.ttf` with the text system. Tint the local monochrome Material icons; use a full-color image path for gradient mascots if the selected SVG element flattens colors. Reuse the original artwork, licenses, and live wordmark.

## Visual and behavior anchors

- Compare the native **Pull requests** library and **Dark · Review with conversation open** at 1440 × 960 logical px. Also verify the 1120px minimum width and both appearances.
- Keep the review chrome at **40 + 40 + 32px**. Files changed uses a **190px** tree, a flexible center, and a **350px** Conversations panel; Semantic review uses **235px** and **320px** side widths. Either side can collapse to a **40px** icon rail. Keep **32px** file headers, **27px** code rows with **12px** mono text, and **37 + 37 + 22px** gutters for old/new line numbers and signs.
- Use [theme tokens](tokens.css) for the light and dark color roles, including distinct addition and deletion gutters and a separate selection state. Preserve bold plus/minus markers and readable focus indicators.
- Test the review pane with a realistically large fixture and long paths/lines. Verify file jumps, active-file tracking, drag and keyboard range selection, fold/reveal, and scroll/focus restoration when opening inline conversations or collapsing either panel.
- Confirm that **Open in panel** and **Show inline** select the same conversation and draft. Test cancelling generation and refreshing source after new commits: retain prior conversations, clear understood marks for the new revision, and mark older generated results outdated. Generated counts and quiz progress come from returned data.
