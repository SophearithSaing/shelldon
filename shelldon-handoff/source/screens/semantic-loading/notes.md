# Semantic review · Generating

The local Semantic review mascot appears at 144px between the centered heading/description and progress/actions. It is decorative; text and native progress communicate actual prototype status.

Entered by Generate semantic review from `semantic-start`. Indeterminate progress indicates pending grouping; counts and results are not shown prematurely. Cancel returns to `semantic-start`; completion opens `semantic-review`, with three groups counted on the feature tab.

Prototype timer is 1.6 seconds with fixed sample data. Changing features/PR workspaces preserves the pending job and scopes its completion to its originating PR; tab navigation never launches a second pass. Cancel clears the timer, so cancelled generation cannot later show ready results. Reopening after completion reuses the ready groups. Real harness progress, failure/retry, and revision invalidation remain future integration states. Static fragment has no running timer.
