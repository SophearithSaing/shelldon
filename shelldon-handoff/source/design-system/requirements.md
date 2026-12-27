# Design-system expectations

## Shelldon product brief

Desktop PR comprehension workspace. Keep the turtle identity and its shell-green/lime/amber family. Keep controls compact, chrome quiet, file tree small, and prioritize the source diff and right conversation panel. Provide a PR list, PR workspace tabs, GitHub-like overview, file changes, a harness-sized MCQ quiz and semantic hunk groups. The harness decides the number of quiz questions; five is only example data. Counts, progress, last-question navigation and results derive from the returned array, with no fixed-count promises before generation. Ask from one or multiple selected lines. Terminology: Conversation (agent exchange), Inline conversation (code view), Conversations (right panel), Open in panel and Show inline (actions). Both views reference the same conversation and synchronize replies/drafts; nothing is moved or copied. The user's installed harness is the future brain; the clickable prototype is fictional and must label simulated responses. No hosted AI backend or credential/model-picker UI. Establish representative static screens before expanding visual direction. See README and spec for chosen foundations.

The supplied values are a starter, not an approved design. Set `status` in `spec.json` and `project.json` to `draft` or `ready` when appropriate. Never imply that starter values were user-approved.

## Generation behavior

Quiz and Semantic review generation is manual for now: an explicit Generate action, cancellable loading state, then retained results. Entering a tab must not start an agent job. Show result counts on the feature tabs only after generation is ready; Semantic review counts actual groups. Prototype loading/results are simulated, not real harness work. Any future switch to automatic generation requires a deliberate product change.

## Source loading and updates

Files changed loads automatically on first visit, with skeletons and a 1.4-second mock delay. Refresh PR retains cached code until completion. New commits require explicit refresh, clear the demo's understood line marks, and mark earlier Quiz/Semantic results outdated without starting agent work. Each outdated feature has its own manual Refresh action; cancelling returns to its earlier readable results. Jobs remain scoped to the originating PR. The prototype's source fixture stays unchanged across revisions; metadata/revision transitions are simulated, not a live GitHub or harness connection. Real implementations must fetch revision-pinned source and preserve retrievable old anchors/drafts.

## Understanding progress

Mark a single diff block or selected rows in that block as understood. Marked runs collapse in place and can be revealed without unmarking; both marking actions are reversible. Files changed and Semantic review share the same source-line marks, so overlapping excerpts count once. Progress counts marked rows divided by all rows displayed in the PR diff, including context. Conversation markers and explicit source links remain usable when rows are folded.

## Colors

The GPUI desktop direction supersedes the earlier glass treatment. Use solid paired surfaces, docked panes, thin dividers, compact tabs and a bottom status line. Keep the light and charcoal themes and reserve bright green for actions, selection, and change states. Preview the library and dark code review before developing this direction further. The HTML fixtures document the intended Rust workspace; see [GPUI handoff](gpui-handoff.md).

Diff contrast refinement: use dedicated stronger addition/deletion fills and distinct gutters with readable, bold plus/minus markers in both themes. Limit this color intensity to actual changed source lines; keep the surrounding app neutral and feedback washes subtle. Preserve syntax contrast, selection/focus visibility and compact dimensions. This supersedes the earlier preference for very subtle diff washes only.

Dark mode is requested, but the initial green-tinted direction was rejected. Keep the preferred neutral charcoal surfaces, cool-gray text/borders and neutral active/selection backgrounds. Green accents should be vibrant and high-contrast rather than muted sage; do not spread that saturation into the large surfaces. Keep only subtle green/red diff washes, not green-tinted application chrome. Provide a manual prototype light/dark switch and two representative dark gallery screens for feedback. Keep dimensions/type unchanged, maintain visible focus and contrast for source/diff/selection/feedback, and use native form color-scheme. Theme selection must not reset review or agent-task state, and must not theme the Workbench shell. Palette remains draft until visually reviewed and approved.

For the new logo trial, use the evergreen and leaf-green SVG turtle marks with live wordmark text, directly on the themed toolbar. Use the rounded tile only for the favicon or standalone app icon. See the [brand guide](brand/README.md) for sizing, colors and accessible names. The supplied illustrated logos are preserved in `shelldon-archived`.

Use two matching terminal-shell turtle illustrations for generation: thinking for Quiz, and at a laptop for Semantic review. Keep the art decorative at 144px between the description and action, on the same transparent canvas in both themes. Loading status remains in text and native progress.

Define brand, surface, content, border, and semantic-feedback roles. Store values in `tokens.css`; `spec.json` describes names and intended usage without duplicating color values. Verify normal text at 4.5:1 contrast and large text at 3:1. Pair status colors with labels or icons. Document dark mode only if requested.

## Typography

For every role define family, size, weight, line height, tracking, and purpose. Test long text and supported languages. Supply local font files and CSS in the project's source list if using fonts beyond the bundled DM Sans and Lora families.

## Foundations

Document spacing scale, padding, borders, corner radius, elevation, safe areas, responsive behavior, and touch targets (at least 44 × 44 CSS pixels for touch interfaces). Use tokens consistently.

## Components

Create reusable CSS under a project-specific scope. Specify buttons, fields, navigation, cards, badges, feedback, and overlays as needed. Include focus, disabled, loading, selected, validation, and destructive states. The workbench's components page is a baseline specimen, not a substitute for app-specific component design. Register any custom components stylesheet under `project.styles` and include it in `sources`.

## Screens

Use HTML fragments, not full documents or scripts. Each screen has its own folder containing `screen.html`, `screen.css`, and `notes.md`. Scope all screen-specific styles to `[data-screen="SCREEN_ID"]`. Use `--ds-` variables. Workbench owns the outer viewport, navigation, labels, zoom, and exports. Never change workbench source to add a screen.

Notes should describe the user's goal, entry/exit points, control behavior, validation, and relationships to other screen IDs. Do not silently invent live behavior in a static mockup.
