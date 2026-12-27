# Semantic review · New commits, refresh needed

## Purpose

Expose the outdated-result notice and manual refresh action in the static gallery while keeping the existing intent groups readable.

## Entry and controls

Reached after `semantic-review` is generated, new commits arrive, and the user refreshes PR source through `review-new-commits` → `review-refreshing`. Current source is revision 2 (five commits), while the displayed groups were generated for revision 1.

- The notice directly below feature tabs reads “New commits · This semantic review is from an earlier revision.”
- **Refresh semantic review** explicitly enters `semantic-loading` with Refreshing semantic review wording. Completion returns to `semantic-review` with current results. Cancel restores this outdated result; groups and source remain available.
- Opening the screen, changing groups, switching features or reopening the PR never launches a pass automatically. Ready tab counts continue to describe the retained results.
- Compact file headers, Full file links, diff and row marking controls, and the Understanding summary match the current semantic layout. The summary records marked source rows, not approval of stale groups.
- Group-level questions remain unsupported. Conversations stays collapsed by default and only opens on an explicit user action.

Static controls are inert. The clickable prototype simulates the revision/loading flow with fixed source and groups; it is not connected to a harness or GitHub. Real implementations must keep earlier result citations revision-pinned and preserve coherent source/drafts on errors. Status: draft.
