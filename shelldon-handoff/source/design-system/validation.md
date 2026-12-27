# Validation

Status: draft. The PR library and dark code review are the visual references for the GPUI implementation. Checks here exercise the design exports and browser prototype. No native renderer is included.

## Checks

- Managed browser checks cover the gallery screens, both appearance palettes and brand references, PNG and handoff exports, and prototype navigation.
- Inspected the desktop PR library, dark review, grouped review, and quiz at 1440 × 960. Checked that source rows stay on one line and syntax runs retain indentation after formatting.
- The desktop report flags compact controls. It reports no computed contrast or layout warnings.
- The desktop prototype walkthrough covered repository filtering, arrow-key selection, `/` search, pressing Enter to open #248, double-clicking another PR for Overview, initial source loading, opening Conversations and selecting a line to invoke an inline question.

## Earlier interaction checks

- The row-marking walkthrough selected 15 lines by dragging, marked them, and reopened the fold with Enter. Marking and unmarking a second diff in the same file left the original selection intact. Semantic review reflected the same marked rows; **Full file** revealed the folded source target. Refreshing a new revision cleared all folds and reset progress to zero.
- The new mascot SVGs rendered at 144px in the native Generate screens and in the dark prototype. Generate/loading previews and handoff source exports passed; ready quiz and semantic states omit the illustrations.
- Verified that toggling `src/auth` leaves `tests/auth` open and all three diffs present. The choice survives PR tab switches and collapsing/reopening the panel. Space reopens the focused branch, and selecting `store.ts` jumps to its diff.

Compact controls and 27px source targets are intentional desktop density. Results are for this draft and do not constitute an accessibility audit.
