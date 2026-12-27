# Files changed · Refreshing

Entered by Refresh from `review-new-commits` or the normal header Refresh control. Existing code remains visible and the reading position is retained; the disabled header action reads Refreshing. Understood toggles are temporarily disabled to avoid recording progress against a changing revision. Conversations and drafts are not deleted.

After the 1.4-second mock delay, a pending new revision is applied: metadata advances, file-understanding state resets, and generated results are marked outdated until the user chooses Refresh quiz / Refresh semantic review. Refresh without new commits preserves both understanding and current generated results. Initial-load and refresh timers are independent from manual agent-generation timers and stay scoped to their originating PR.

Refresh cancellation/network errors are not simulated. A real implementation should preserve coherent cached source on failure, show an error and offer retry. Static snapshot has no running request. Demo uses the same diff fixture after refresh; it does not claim a live GitHub/harness connection or actual new source content.
