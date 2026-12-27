# Files changed · New commits available

The compact PR header shows **2 new commits · Refresh**, without increasing the 112px persistent chrome. Current code, Understanding and conversations stay unchanged until Refresh is explicitly clicked. A normal Refresh button is also available when no new commits are known.

To reproduce in the clickable prototype: open PR #248, enter Overview and click **Demo: add 2 commits**, then return to Files changed. This is a demo-only control, not real polling/GitHub integration. Refresh enters `review-refreshing` for 1.4 seconds. Duplicate refresh requests are disabled while pending.

Applying the new mock revision changes the commit count from three to five and the revision label. File understanding resets for the newly changed source; conversations and drafts remain, with inline older-revision labels. Ready Quiz/Semantic results remain readable but are explicitly outdated and offer separate manual Refresh buttons. They never rerun automatically. A pending old-revision generation also becomes outdated if it completes after the source update.

The actual three-file diff fixture is unchanged in this mock. Production must fetch new source, reset understanding only for changed files, and pin old conversations/anchors to retrievable revisions rather than assuming line coordinates remain stable.
