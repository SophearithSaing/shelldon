# Shelldon Requirements

## Core Features

- Control existing agent via command line (opencode, claude, etc)
- PR reviews focusing on understanding
  - Regular reviews
  - Semantic reviews
  - Quiz
  - Asking questions based on selected lines
- Each PR is a worktree

## Technical Designs

- There should be an index file storing all the PRs to be displayed in a list.
- Get each PR info via `git` or `gh`
  - Clone new bare repo if needed
  - Create a worktree for that PR using `pr-{PRNumber}` as the name
- All questions within a PR are in the same session, just send the whole thread every time. A thread is a conversation started by user highlighted lines and ask questions. So sending the whole thread for every message is to avoid having to create a new session for each thread.
- Quiz are generated as MCQs, don't make the correct answer obvious. The number of questions depends on the scope of the PR.
- Semantic reviews are reviews grouped together by different hunks and files for specific features within the PR.
