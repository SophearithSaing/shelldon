use crate::model::*;

const REPO: &str = "acme/platform";
const PR_NUMBER: u64 = 248;
const REFRESH: &str = "src/auth/refresh.ts";
const STORE: &str = "src/auth/store.ts";
const TESTS: &str = "tests/auth/refresh.test.ts";

// Kept in the same order as the desktop walkthrough.
pub fn library() -> Vec<Pr> {
    [
        (248, REPO, "Deduplicate concurrent session refreshes", "maya", "24 min ago", 32, 5, "Open", "fix/single-flight-refresh",
            "Share one in-flight refresh across concurrent callers. Clear the pending request after success or failure so the next caller can retry."),
        (247, REPO, "Add cursor pagination to the activity feed", "alex", "1 hour ago", 124, 18, "Open", "feat/feed-cursor",
            "Use a cursor for the next page of events so activity arriving during a request does not shift the current page."),
        (245, "acme/web", "Respect reduced motion in transitions", "jules", "2 hours ago", 42, 12, "Open", "fix/reduced-motion",
            "Read the system motion preference and skip animated transitions when reduced motion is enabled."),
        (243, REPO, "Validate webhook signatures before parsing", "sam", "Yesterday", 68, 9, "Open", "fix/webhook-signature",
            "Verify the original request body before parsing the event or passing it to a handler."),
        (241, REPO, "Normalize timestamps at the API boundary", "maya", "Yesterday", 31, 20, "Merged", "fix/timestamps",
            "Convert incoming timestamps to UTC before passing values on to the rest of the application."),
        (239, "acme/web", "Move feature flags into typed configuration", "alex", "2 days ago", 94, 56, "Merged", "refactor/flags",
            "Keep flag names and defaults together and validate their values when loading the application configuration."),
    ]
    .into_iter()
    .map(|(number, repo, title, author, updated, additions, deletions, state, branch, body)| {
        let pr = Pr {
            key: PrKey { repo: repo.into(), number },
            title: title.into(),
            author: author.into(),
            body: body.into(),
            state: state.into(),
            branch: branch.into(),
            base: "main".into(),
            updated: updated.into(),
            additions,
            deletions,
            ..Pr::default()
        };
        source(&pr, false).pr
    })
    .collect()
}

fn is_walkthrough(pr: &Pr) -> bool {
    pr.key.number == PR_NUMBER && pr.key.repo == REPO
}

const REFRESH_BODY: &str = r#" import { sessionStore } from "./store";
 import { requestToken } from "./client";

+let inFlight: Promise<Session> | null = null;

 export async function refreshSession() {
-  const session = await requestToken();
-  sessionStore.set(session);
-  return session;
+  if (inFlight) return inFlight;
+
+  inFlight = requestToken()
+    .then((session) => {
+      sessionStore.set(session);
+      return session;
+    })
+    .finally(() => {
+      inFlight = null;
+    });
+
+  return inFlight;
 }

 export function getSession() {
   return sessionStore.get();
 }"#;

const CACHE_BODY: &str = r#" export function getCachedSession() {
-  return sessionStore.get() || null;
+  return sessionStore.get() ?? null;
 }"#;

const STORE_BODY: &str = r#" export const sessionStore = {
   get: () => currentSession,
-  set: (session) => currentSession = session,
+  set: (session: Session) => {
+    currentSession = session;
+    listeners.forEach((fn) => fn(session));
+  },
 };"#;

const TEST_BODY: &str = r#"+it("shares one refresh request", async () => {
+  const [a, b] = await Promise.all([
+    refreshSession(), refreshSession(),
+  ]);
+  expect(requestToken).toHaveBeenCalledTimes(1);
+  expect(a).toBe(b);
+});
+
+it("can retry after rejection", async () => {
+  requestToken.mockRejectedValueOnce(error);
+  await expect(refreshSession()).rejects.toThrow();
+  await refreshSession();
+  expect(requestToken).toHaveBeenCalledTimes(2);
+});"#;

// Unlike the static gallery, revision 2 really changes one diff file.
const EXTRA_TEST: &str = r#"+
+it("shares a rejection and retries with a fresh request", async () => {
+  requestToken.mockRejectedValueOnce(error);
+  const [first, second] = await Promise.allSettled([
+    refreshSession(), refreshSession(),
+  ]);
+  expect(first).toEqual({ status: "rejected", reason: error });
+  expect(second).toEqual(first);
+  expect(requestToken).toHaveBeenCalledTimes(1);
+  await refreshSession();
+  expect(requestToken).toHaveBeenCalledTimes(2);
+});"#;

fn hunk(old_start: u32, new_start: u32, body: &str) -> Hunk {
    let (mut old, mut new) = (old_start, new_start);
    let lines = body
        .lines()
        .map(|row| {
            // An empty fixture row denotes blank context.
            let (kind, text) = if row.is_empty() {
                (" ", "")
            } else {
                row.split_at(1)
            };
            let line = Line {
                old: (kind != "+").then_some(old),
                new: (kind != "-").then_some(new),
                text: text.into(),
            };
            old += u32::from(line.old.is_some());
            new += u32::from(line.new.is_some());
            line
        })
        .collect();
    Hunk {
        header: format!(
            "@@ -{old_start},{} +{new_start},{} @@",
            old - old_start,
            new - new_start
        ),
        lines,
    }
}

fn modified(path: &str, hunks: Vec<Hunk>) -> DiffFile {
    DiffFile {
        path: path.into(),
        status: "modified".into(),
        hunks,
        ..DiffFile::default()
    }
}

pub fn source(pr: &Pr, updated: bool) -> Snapshot {
    let mut pr = pr.clone();
    if !is_walkthrough(&pr) {
        return Snapshot { pr, files: vec![] };
    }

    let mut commits = vec![
        ("5df012a", "Share the in-flight session refresh"),
        ("761bf20", "Publish the refreshed session to listeners"),
        ("a91c7e2", "Test concurrent refresh and retry"),
    ];
    let mut tests = TEST_BODY.to_owned();
    if updated {
        commits.extend([
            ("ad27817", "Cover concurrent callers on rejection"),
            ("b72e0d4", "Assert a later call starts a fresh request"),
        ]);
        tests.push('\n');
        tests.push_str(EXTRA_TEST);
    }

    pr.head = commits.last().unwrap().0.into();
    pr.commits = commits
        .into_iter()
        .map(|(oid, title)| Commit {
            oid: oid.into(),
            title: title.into(),
        })
        .collect();
    pr.updated = if updated { "Just now" } else { "24 min ago" }.into();
    pr.checks = if updated {
        "All checks passed · 25 tests"
    } else {
        "All checks passed · 24 tests"
    }
    .into();
    let files = vec![
        modified(
            REFRESH,
            vec![hunk(12, 12, REFRESH_BODY), hunk(82, 92, CACHE_BODY)],
        ),
        modified(STORE, vec![hunk(8, 8, STORE_BODY)]),
        modified(TESTS, vec![hunk(17, 18, &tests)]),
    ];
    pr.files = files
        .iter()
        .map(|file| {
            let lines = || file.hunks.iter().flat_map(|hunk| &hunk.lines);
            FileStat {
                path: file.path.clone(),
                additions: lines().filter(|line| line.old.is_none()).count(),
                deletions: lines().filter(|line| line.new.is_none()).count(),
            }
        })
        .collect();
    pr.additions = pr.files.iter().map(|file| file.additions).sum();
    pr.deletions = pr.files.iter().map(|file| file.deletions).sum();
    Snapshot { pr, files }
}

// Resolve fixture citations by head line, not by displayed row: deleted lines
// occupy rows too, and adjacent hunks have independent row indexes.
fn anchor(snapshot: &Snapshot, path: &str, from: u32, to: u32) -> Option<Anchor> {
    let file = snapshot.files.iter().position(|file| file.path == path)?;
    snapshot.files[file]
        .hunks
        .iter()
        .enumerate()
        .find_map(|(hunk, diff)| {
            let start = diff.lines.iter().position(|line| line.new == Some(from))?;
            let end = diff.lines.iter().position(|line| line.new == Some(to))?;
            (start <= end).then_some(Anchor {
                file,
                hunk,
                start,
                end,
            })
        })
}

pub fn quiz(snapshot: &Snapshot) -> Vec<Question> {
    if !is_walkthrough(&snapshot.pr) {
        return vec![];
    }

    [
        ("What happens when two callers refresh at the same time?",
            ["Each starts a separate network request.", "Both await the same in-flight refresh operation.", "The second request is rejected.", "The first request is cancelled."],
            1, "The inFlight guard returns the pending operation to later callers, so only one requestToken call is made.", REFRESH, 18),
        ("Why is inFlight cleared in finally?",
            ["To clear it only after success.", "To discard the returned session.", "To allow another refresh after success or failure.", "To cancel other callers."],
            2, "finally runs on both settlement paths. A rejected request must not leave a rejected operation cached forever.", REFRESH, 25),
        ("When is the session store updated?",
            ["Once when the shared request succeeds.", "Before the network request starts.", "Separately for every caller.", "Only when all callers disconnect."],
            0, "The store update is inside the shared request’s then callback, not in each caller.", REFRESH, 22),
        ("What does the concurrent-call test verify?",
            ["Refreshes never fail.", "Tokens have no expiry.", "The store is persistent.", "One request runs and both callers receive the same session."],
            3, "The test checks the request count and returned session identity. It does not prove all concurrency behavior is safe.", TESTS, 22),
        ("Which regression does the retry test protect against?",
            ["A missing event listener.", "A rejected operation permanently blocking future refreshes.", "An expired cookie being deleted.", "A pagination cursor being reused."],
            1, "After one rejection, a later call must start a new request. Clearing inFlight is what allows this.", TESTS, 26),
    ]
    .into_iter()
    .filter_map(|(prompt, choices, correct, explanation, path, line)| {
        Some(Question {
            prompt: prompt.into(),
            choices: choices.into_iter().map(String::from).collect(),
            correct,
            explanation: explanation.into(),
            source: anchor(snapshot, path, line, line)?,
        })
    })
    .collect()
}

pub fn semantic(snapshot: &Snapshot) -> Vec<Group> {
    if !is_walkthrough(&snapshot.pr) {
        return vec![];
    }
    let retry_end = if snapshot.pr.head == "b72e0d4" {
        43
    } else {
        31
    };
    [
        ("One refresh, many callers",
            "The request guard and its concurrency test describe the same single-flight contract.",
            [(REFRESH, 15, 24), (TESTS, 18, 24)]),
        ("Recover after a failed refresh",
            "The cleanup and retry test belong together: a rejected operation must not block future refreshes.",
            [(REFRESH, 25, 29), (TESTS, 26, retry_end)]),
        ("Publish the refreshed session",
            "The successful response updates the store, which notifies subscribers.",
            [(REFRESH, 21, 23), (STORE, 10, 13)]),
    ]
    .into_iter()
    .filter_map(|(title, rationale, spans)| {
        let ranges = spans.into_iter().map(|(path, from, to)| anchor(snapshot, path, from, to))
            .collect::<Option<Vec<_>>>()?;
        Some(Group { title: title.into(), rationale: rationale.into(), ranges })
    })
    .collect()
}

pub fn reply(snapshot: &Snapshot, source: Anchor, messages: &[Message]) -> String {
    let Some(lines) = snapshot
        .resolve(source)
        .filter(|_| is_walkthrough(&snapshot.pr))
    else {
        return "Demo reply: No code is available at this selection. The full walkthrough is in #248. No harness was called.".into();
    };
    let question = messages
        .iter()
        .rev()
        .find(|message| message.user)
        .map(|message| message.text.to_ascii_lowercase())
        .unwrap_or_default();
    let asks = |words: &[&str]| words.iter().any(|word| question.contains(word));
    let shows = |text| lines.iter().any(|line| line.text.contains(text));
    let explanation = if asks(&["finally", "fail", "reject", "retry", "clear"])
        || shows(".finally")
        || shows("inFlight = null")
        || shows("RejectedValue")
    {
        "A failed refresh needs cleanup too. finally clears inFlight after either success or failure. If cleanup only lived in then, a rejection would leave the failed operation cached. The retry test checks that a later caller starts a fresh request."
    } else if asks(&["concurr", "share", "same", "request", "flight"])
        || shows("requestToken")
        || shows("inFlight")
    {
        "refreshSession checks inFlight before calling requestToken. Concurrent callers reuse that pending operation instead of making separate requests. The concurrency test checks for one request and verifies that both callers receive the same session."
    } else if snapshot.files[source.file].path == STORE || shows("sessionStore.set") {
        "The store saves the refreshed session and notifies its subscribers. The refresh calls the setter once from the shared success callback."
    } else if shows("getCachedSession") || shows("?? null") {
        "The nullish coalescing operator supplies null only if the store returns null or undefined, unlike the previous truthiness check."
    } else {
        "Inspect the shared operation in refresh.ts and the concurrency and retry assertions in refresh.test.ts."
    };
    format!(
        "Demo explanation: {explanation}\nThis is a scripted example, not a response from your agent."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_has_one_walkthrough_and_five_overviews() {
        let prs = library();
        assert_eq!(
            prs.iter().map(|pr| pr.key.number).collect::<Vec<_>>(),
            [248, 247, 245, 243, 241, 239]
        );
        assert_eq!(prs.iter().filter(|pr| pr.state == "Open").count(), 4);
        assert_eq!(prs.iter().filter(|pr| pr.state == "Merged").count(), 2);
        for pr in &prs[1..] {
            let snapshot = source(pr, true);
            assert_eq!(&snapshot.pr, pr);
            assert!(snapshot.files.is_empty());
            assert!(quiz(&snapshot).is_empty());
            assert!(semantic(&snapshot).is_empty());
            assert!(reply(&snapshot, Anchor::default(), &[]).contains("No code"));
        }
    }

    #[test]
    fn walkthrough_citations_resolve_in_both_revisions() {
        let pr = &library()[0];
        for updated in [false, true] {
            let snapshot = source(pr, updated);
            let questions = quiz(&snapshot);
            assert_eq!(questions.len(), 5);
            for (question, (path, line)) in questions.iter().zip([
                (REFRESH, 18),
                (REFRESH, 25),
                (REFRESH, 22),
                (TESTS, 22),
                (TESTS, 26),
            ]) {
                assert_eq!(question.choices.len(), 4);
                assert!(question.correct < question.choices.len());
                assert_eq!(snapshot.files[question.source.file].path, path);
                let lines = snapshot.resolve(question.source).unwrap();
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].new, Some(line));
            }
            let groups = semantic(&snapshot);
            assert_eq!(groups.len(), 3);
            for group in &groups {
                assert_eq!(group.ranges.len(), 2);
                assert_ne!(group.ranges[0].file, group.ranges[1].file);
                for &range in &group.ranges {
                    assert!(snapshot.resolve(range).is_some_and(|rows| !rows.is_empty()));
                }
            }
            let retry = snapshot.resolve(groups[1].ranges[1]).unwrap();
            assert_eq!(retry.first().unwrap().new, Some(26));
            assert_eq!(
                retry.last().unwrap().new,
                Some(if updated { 43 } else { 31 })
            );
        }
    }

    #[test]
    fn extra_commits_reset_progress_only_for_the_changed_file() {
        let pr = &library()[0];
        let first = source(pr, false);
        let next = source(pr, true);
        assert_eq!((first.pr.additions, first.pr.deletions), (32, 5));
        assert_eq!((next.pr.additions, next.pr.deletions), (44, 5));
        assert_eq!(first.pr.commits.len(), 3);
        assert_eq!(next.pr.commits.len(), 5);
        assert_eq!(first.pr.head, "a91c7e2");
        assert_eq!(next.pr.head, "b72e0d4");
        assert_eq!(&next.pr.commits[..3], first.pr.commits.as_slice());
        assert_eq!(&first.files[..2], &next.files[..2]);
        assert_ne!(first.files[2], next.files[2]);
        assert_eq!(source(&next.pr, true), next);

        let removed = Anchor {
            file: 0,
            hunk: 0,
            start: 6,
            end: 8,
        };
        let lines = first.resolve(removed).unwrap();
        assert_eq!(
            lines.iter().map(|line| line.old).collect::<Vec<_>>(),
            [Some(17), Some(18), Some(19)]
        );
        assert!(lines.iter().all(|line| line.new.is_none()));
        let excerpt = semantic(&first)[0].ranges[0];
        let test_block = first.hunk_anchor(2, 0).unwrap();
        let mut state = ReviewState::new(first.clone());
        assert_eq!(state.progress().total, 52);
        state.set_understood(removed, true).unwrap();
        assert_eq!(state.progress().percent(), 6);
        state.set_understood(excerpt, true).unwrap();
        state.set_understood(test_block, true).unwrap();
        assert_eq!(state.progress().marked, 27);
        state.refresh(first).unwrap();
        assert_eq!(state.progress().marked, 27);
        state.refresh(next).unwrap();
        assert_eq!(
            state.progress(),
            Progress {
                marked: 13,
                total: 64
            }
        );
        assert_eq!(
            state.file_progress(2),
            Some(Progress {
                marked: 0,
                total: 26
            })
        );
    }

    #[test]
    fn reply_uses_the_latest_question_and_handles_invalid_ranges() {
        let snapshot = source(&library()[0], false);
        let source = anchor(&snapshot, REFRESH, 25, 27).unwrap();
        let messages = [
            Message {
                user: true,
                text: "Why clear inFlight in finally?".into(),
            },
            Message {
                user: false,
                text: "What about the store?".into(),
            },
        ];
        assert!(reply(&snapshot, source, &messages).contains("after either success or failure"));
        let invalid = Anchor {
            end: usize::MAX,
            ..source
        };
        assert!(reply(&snapshot, invalid, &messages).contains("No code"));
    }
}
