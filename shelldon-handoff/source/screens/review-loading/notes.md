# Files changed · Loading

## Purpose

First source load after entering Files changed in a new PR workspace. Source loading is automatic and not agent generation. The prototype uses a 1.4-second `setTimeout`; no network request, harness invocation, token charge or failure timeout is claimed.

## Behavior

Skeleton tree and source rows replace unknown file data, with an indeterminate progress/status message. Loaded file counts, code lines and Understanding are not shown prematurely. Existing PR navigation and collapse controls remain usable. Conversations stays collapsed by default; loading/completion never forces it open. Completion opens `review` automatically, including a pending source citation or inline conversation if one was requested.

Repeated entry/reopening while pending reuses the PR's single load. Switching PRs or closing a tab never allows completion to overwrite another workspace. Reload resets page-memory state. The static snapshot has no timer. Real network error/retry/timeout screens remain future integration work; no successful source should be erased on refresh failure.
