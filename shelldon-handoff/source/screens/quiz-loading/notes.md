# Quiz · Generating

The same local Quiz mascot appears at 144px between the centered heading/description and progress/actions. It is decorative; status remains announced through text and native progress, not image meaning or animation.

Entered only after Generate quiz on `quiz-start`. Indeterminate progress and a status announcement indicate work; no fabricated percentage or question count. Generate is absent while pending to prevent duplicate requests. Cancel returns to `quiz-start`; completion opens `quiz` with the question list returned by the harness, of any positive length. The prototype fixture happens to contain five.

In the prototype the loading state lasts 1.6 seconds and returns fixed demo data. Switching tabs or PR workspaces does not start another job or cancel the current one. The pending/ready state is scoped to the originating PR, so background completion never replaces a different PR's screen. Cancelling clears the timer and prevents a late completion. Real error/retry state remains future integration work, not a claimed completed state. Static screenshot has no running timer.
