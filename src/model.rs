use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PrKey {
    pub repo: String,
    pub number: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pr {
    pub key: PrKey,
    pub title: String,
    pub author: String,
    pub body: String,
    pub state: String,
    pub branch: String,
    pub base: String,
    pub head: String,
    pub updated: String,
    pub additions: usize,
    pub deletions: usize,
    pub commits: Vec<Commit>,
    pub files: Vec<FileStat>,
    pub checks: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub oid: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub pr: Pr,
    pub files: Vec<DiffFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    /// File-level changes that are not source rows, such as mode or EOF changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
    pub hunks: Vec<Hunk>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

/// Zero-based inclusive row range within a single diff hunk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Anchor {
    pub file: usize,
    pub hunk: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub user: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub prompt: String,
    pub choices: Vec<String>,
    pub correct: usize,
    pub explanation: String,
    pub source: Anchor,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub title: String,
    pub rationale: String,
    pub ranges: Vec<Anchor>,
}

impl Snapshot {
    pub fn resolve(&self, anchor: Anchor) -> Option<&[Line]> {
        self.files
            .get(anchor.file)?
            .hunks
            .get(anchor.hunk)?
            .lines
            .get(anchor.rows()?)
    }

    pub fn hunk_anchor(&self, file: usize, hunk: usize) -> Option<Anchor> {
        let len = self.files.get(file)?.hunks.get(hunk)?.lines.len();
        Some(Anchor {
            file,
            hunk,
            start: 0,
            end: len.checked_sub(1)?,
        })
    }

    /// Ignore metadata-only updates, but compare the addressable diff as well as
    /// the head: the base can move without changing the head OID.
    pub fn same_revision(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
            || (self.pr.key == other.pr.key
                && self.pr.head == other.pr.head
                && self.files == other.files)
    }
}

impl Anchor {
    fn rows(self) -> Option<std::ops::RangeInclusive<usize>> {
        (self.start <= self.end).then_some(self.start..=self.end)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedAnchor {
    pub snapshot: Arc<Snapshot>,
    pub anchor: Anchor,
}

impl PinnedAnchor {
    pub fn new(snapshot: Arc<Snapshot>, anchor: Anchor) -> Result<Self> {
        ensure!(snapshot.resolve(anchor).is_some(), "invalid source range");
        Ok(Self { snapshot, anchor })
    }

    pub fn lines(&self) -> Option<&[Line]> {
        self.snapshot.resolve(self.anchor)
    }

    pub fn is_outdated(&self, current: &Snapshot) -> bool {
        !self.snapshot.same_revision(current)
    }
}

/// Append-only index within a PR's conversations.
pub type ConversationId = usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub source: PinnedAnchor,
    pub messages: Vec<Message>,
    pub draft: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitialDraft {
    pub source: PinnedAnchor,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuizAnswer {
    pub selected: Option<usize>,
    pub checked: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuizScore {
    pub correct: usize,
    pub answered: usize,
    pub total: usize,
}

#[derive(Debug, Clone)]
pub struct Quiz {
    snapshot: Arc<Snapshot>,
    questions: Vec<Question>,
    answers: Vec<QuizAnswer>,
}

impl Quiz {
    pub fn snapshot(&self) -> &Arc<Snapshot> {
        &self.snapshot
    }

    pub fn is_outdated(&self, current: &Snapshot) -> bool {
        !self.snapshot.same_revision(current)
    }

    pub fn questions(&self) -> &[Question] {
        &self.questions
    }

    pub fn answers(&self) -> &[QuizAnswer] {
        &self.answers
    }

    pub fn source(&self, question: usize) -> Option<PinnedAnchor> {
        Some(PinnedAnchor {
            snapshot: Arc::clone(&self.snapshot),
            anchor: self.questions.get(question)?.source,
        })
    }

    pub fn select_answer(&mut self, question: usize, choice: usize) -> Result<()> {
        let prompt = self
            .questions
            .get(question)
            .ok_or_else(|| anyhow::anyhow!("invalid quiz question"))?;
        ensure!(choice < prompt.choices.len(), "invalid quiz choice");
        let answer = &mut self.answers[question];
        ensure!(!answer.checked, "answer already checked");
        answer.selected = Some(choice);
        Ok(())
    }

    pub fn check_answer(&mut self, question: usize) -> Result<bool> {
        let answer = self
            .answers
            .get_mut(question)
            .ok_or_else(|| anyhow::anyhow!("invalid quiz question"))?;
        let choice = answer
            .selected
            .ok_or_else(|| anyhow::anyhow!("select an answer first"))?;
        answer.checked = true;
        Ok(choice == self.questions[question].correct)
    }

    pub fn score(&self) -> QuizScore {
        let mut score = QuizScore {
            total: self.questions.len(),
            ..QuizScore::default()
        };
        for (question, answer) in self.questions.iter().zip(&self.answers) {
            if answer.checked {
                score.answered += 1;
                score.correct += usize::from(answer.selected == Some(question.correct));
            }
        }
        score
    }

    pub fn reset_answers(&mut self) {
        self.answers.fill(QuizAnswer::default());
    }
}

#[derive(Debug, Clone)]
pub struct SemanticReview {
    snapshot: Arc<Snapshot>,
    groups: Vec<Group>,
}

impl SemanticReview {
    pub fn snapshot(&self) -> &Arc<Snapshot> {
        &self.snapshot
    }

    pub fn is_outdated(&self, current: &Snapshot) -> bool {
        !self.snapshot.same_revision(current)
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn source(&self, group: usize, range: usize) -> Option<PinnedAnchor> {
        Some(PinnedAnchor {
            snapshot: Arc::clone(&self.snapshot),
            anchor: *self.groups.get(group)?.ranges.get(range)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Unmarked,
    Folded,
    Revealed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub marked: usize,
    pub total: usize,
}

impl Progress {
    pub fn percent(self) -> usize {
        if self.total == 0 {
            return 0;
        }
        (100.0 * self.marked as f64 / self.total as f64).round() as usize
    }

    pub fn is_complete(self) -> bool {
        self.total != 0 && self.marked == self.total
    }
}

/// Data shared by all views of one loaded PR. Jobs, routing, and input focus
/// belong to the caller; only apply successful updates to this state.
#[derive(Debug, Clone)]
pub struct ReviewState {
    snapshot: Arc<Snapshot>,
    rows: Vec<Vec<Vec<RowState>>>,
    conversations: Vec<Conversation>,
    initial_draft: Option<InitialDraft>,
    quiz: Option<Quiz>,
    semantic: Option<SemanticReview>,
}

impl ReviewState {
    pub fn new(snapshot: impl Into<Arc<Snapshot>>) -> Self {
        let snapshot = snapshot.into();
        let rows = snapshot.files.iter().map(unmarked_file).collect();
        Self {
            snapshot,
            rows,
            conversations: Vec::new(),
            initial_draft: None,
            quiz: None,
            semantic: None,
        }
    }

    pub fn snapshot(&self) -> &Arc<Snapshot> {
        &self.snapshot
    }

    /// Adopt new source and preserve understanding only for identical file diffs.
    /// Existing drafts, conversations and generated results keep their own source.
    pub fn refresh(&mut self, snapshot: impl Into<Arc<Snapshot>>) -> Result<()> {
        let snapshot = snapshot.into();
        self.ensure_same_pr(&snapshot)?;
        let mut previous: HashMap<_, _> = self
            .snapshot
            .files
            .iter()
            .zip(std::mem::take(&mut self.rows))
            .map(|(file, rows)| (file.path.as_str(), (file, rows)))
            .collect();
        self.rows = snapshot
            .files
            .iter()
            .map(|file| match previous.remove(file.path.as_str()) {
                Some((old, rows)) if old == file => rows,
                _ => unmarked_file(file),
            })
            .collect();
        self.snapshot = snapshot;
        Ok(())
    }

    pub fn pin(&self, anchor: Anchor) -> Result<PinnedAnchor> {
        PinnedAnchor::new(Arc::clone(&self.snapshot), anchor)
    }

    pub fn conversations(&self) -> &[Conversation] {
        &self.conversations
    }

    pub fn conversation(&self, id: ConversationId) -> Option<&Conversation> {
        self.conversations.get(id)
    }

    pub fn initial_draft(&self) -> Option<&InitialDraft> {
        self.initial_draft.as_ref()
    }

    /// The UI must confirm discarding a nonempty draft before switching source.
    pub fn begin_draft(&mut self, source: PinnedAnchor) -> Result<()> {
        self.ensure_same_pr(&source.snapshot)?;
        ensure!(source.lines().is_some(), "invalid source range");
        if let Some(draft) = &self.initial_draft {
            if draft.source.anchor == source.anchor
                && draft.source.snapshot.same_revision(&source.snapshot)
            {
                return Ok(());
            }
            ensure!(draft.text.is_empty(), "discard the initial draft first");
        }
        self.initial_draft = Some(InitialDraft {
            source,
            text: String::new(),
        });
        Ok(())
    }

    pub fn set_initial_draft(&mut self, text: impl Into<String>) -> Result<()> {
        let Some(draft) = &mut self.initial_draft else {
            bail!("no initial draft");
        };
        draft.text = text.into();
        Ok(())
    }

    pub fn discard_initial_draft(&mut self) {
        self.initial_draft = None;
    }

    /// Record a successful question/response exchange using the draft captured
    /// when sending. Failure needs no model update. A later edit is left intact.
    pub fn submit_question(
        &mut self,
        sent: &InitialDraft,
        response: impl Into<String>,
    ) -> Result<ConversationId> {
        self.ensure_same_pr(&sent.source.snapshot)?;
        ensure!(sent.source.lines().is_some(), "invalid source range");
        let messages = exchange(&sent.text, response.into())?;
        let id = self.conversations.len();
        self.conversations.push(Conversation {
            source: sent.source.clone(),
            messages: messages.into(),
            draft: String::new(),
        });
        if self.initial_draft.as_ref() == Some(sent) {
            self.discard_initial_draft();
        }
        Ok(id)
    }

    pub fn set_reply_draft(&mut self, id: ConversationId, text: impl Into<String>) -> Result<()> {
        self.conversation_mut(id)?.draft = text.into();
        Ok(())
    }

    /// Record a successful follow-up on its original thread, leaving any text
    /// typed since sending in the shared draft.
    pub fn submit_reply(
        &mut self,
        id: ConversationId,
        sent: &str,
        response: impl Into<String>,
    ) -> Result<()> {
        let conversation = self.conversation_mut(id)?;
        conversation
            .messages
            .extend(exchange(sent, response.into())?);
        if conversation.draft == sent {
            conversation.draft.clear();
        }
        Ok(())
    }

    pub fn quiz(&self) -> Option<&Quiz> {
        self.quiz.as_ref()
    }

    pub fn quiz_mut(&mut self) -> Option<&mut Quiz> {
        self.quiz.as_mut()
    }

    /// Use the snapshot sent to the harness, which may no longer be current.
    /// Invalid output leaves the previously generated quiz intact.
    pub fn set_quiz(&mut self, snapshot: Arc<Snapshot>, questions: Vec<Question>) -> Result<()> {
        self.ensure_same_pr(&snapshot)?;
        ensure!(!questions.is_empty(), "Agent returned no quiz questions");
        for (index, question) in questions.iter().enumerate() {
            let number = index + 1;
            ensure!(
                !question.prompt.trim().is_empty() && !question.explanation.trim().is_empty(),
                "Quiz question {number} has an empty prompt or explanation"
            );
            ensure!(
                question.choices.len() >= 2 && question.correct < question.choices.len(),
                "Quiz question {number} has invalid choices or correct answer index"
            );
            let mut seen = HashSet::new();
            ensure!(
                question.choices.iter().all(|choice| {
                    let choice = choice.trim();
                    !choice.is_empty() && seen.insert(choice.to_lowercase())
                }),
                "Quiz question {number} has blank or duplicate choices"
            );
            ensure!(
                snapshot.resolve(question.source).is_some(),
                "Invalid source for quiz question {number}"
            );
        }
        self.quiz = Some(Quiz {
            snapshot,
            answers: vec![QuizAnswer::default(); questions.len()],
            questions,
        });
        Ok(())
    }

    pub fn semantic(&self) -> Option<&SemanticReview> {
        self.semantic.as_ref()
    }

    /// Use the snapshot sent to the harness, which may no longer be current.
    /// Invalid output leaves the previous groups intact.
    pub fn set_groups(&mut self, snapshot: Arc<Snapshot>, groups: Vec<Group>) -> Result<()> {
        self.ensure_same_pr(&snapshot)?;
        ensure!(!groups.is_empty(), "Agent returned no semantic groups");
        for (index, group) in groups.iter().enumerate() {
            let number = index + 1;
            ensure!(
                !group.title.trim().is_empty() && !group.rationale.trim().is_empty(),
                "Semantic group {number} has an empty title or rationale"
            );
            ensure!(
                !group.ranges.is_empty(),
                "Semantic group {number} has no source ranges"
            );
            ensure!(
                group
                    .ranges
                    .iter()
                    .all(|&anchor| snapshot.resolve(anchor).is_some()),
                "Invalid source for semantic group {number}"
            );
        }
        self.semantic = Some(SemanticReview { snapshot, groups });
        Ok(())
    }

    pub fn progress(&self) -> Progress {
        progress(self.rows.iter().flatten().map(Vec::as_slice))
    }

    pub fn file_progress(&self, file: usize) -> Option<Progress> {
        Some(progress(self.rows.get(file)?.iter().map(Vec::as_slice)))
    }

    pub fn row_state(&self, file: usize, hunk: usize, row: usize) -> Option<RowState> {
        self.rows.get(file)?.get(hunk)?.get(row).copied()
    }

    pub fn is_understood(&self, anchor: Anchor) -> bool {
        self.rows(anchor)
            .is_some_and(|rows| rows.iter().all(|row| *row != RowState::Unmarked))
    }

    pub fn set_understood(&mut self, anchor: Anchor, understood: bool) -> Result<()> {
        for row in self.rows_mut(anchor)? {
            if !understood {
                *row = RowState::Unmarked;
            } else if *row == RowState::Unmarked {
                *row = RowState::Folded;
            }
        }
        Ok(())
    }

    /// A partially marked selection becomes fully marked; a fully marked one
    /// becomes unmarked. Returns the new understood state of the selection.
    pub fn toggle_understood(&mut self, anchor: Anchor) -> Result<bool> {
        let understood = !self.is_understood(anchor);
        self.set_understood(anchor, understood)?;
        Ok(understood)
    }

    /// Reveal or refold marked rows without changing understanding progress.
    pub fn set_revealed(&mut self, anchor: Anchor, revealed: bool) -> Result<()> {
        for row in self.rows_mut(anchor)? {
            if *row != RowState::Unmarked {
                *row = if revealed {
                    RowState::Revealed
                } else {
                    RowState::Folded
                };
            }
        }
        Ok(())
    }

    fn ensure_same_pr(&self, snapshot: &Snapshot) -> Result<()> {
        ensure!(
            self.snapshot.pr.key == snapshot.pr.key,
            "snapshot belongs to a different pull request"
        );
        Ok(())
    }

    fn conversation_mut(&mut self, id: ConversationId) -> Result<&mut Conversation> {
        self.conversations
            .get_mut(id)
            .ok_or_else(|| anyhow::anyhow!("invalid conversation"))
    }

    fn rows(&self, anchor: Anchor) -> Option<&[RowState]> {
        self.rows
            .get(anchor.file)?
            .get(anchor.hunk)?
            .get(anchor.rows()?)
    }

    fn rows_mut(&mut self, anchor: Anchor) -> Result<&mut [RowState]> {
        self.rows
            .get_mut(anchor.file)
            .and_then(|file| file.get_mut(anchor.hunk))
            .and_then(|hunk| hunk.get_mut(anchor.rows()?))
            .ok_or_else(|| anyhow::anyhow!("invalid source range"))
    }
}

fn exchange(question: &str, response: String) -> Result<[Message; 2]> {
    let question = question.trim();
    ensure!(!question.is_empty(), "enter a question");
    ensure!(!response.trim().is_empty(), "empty response");
    Ok([
        Message {
            user: true,
            text: question.to_owned(),
        },
        Message {
            user: false,
            text: response,
        },
    ])
}

fn unmarked_file(file: &DiffFile) -> Vec<Vec<RowState>> {
    file.hunks
        .iter()
        .map(|hunk| vec![RowState::Unmarked; hunk.lines.len()])
        .collect()
}

fn progress<'a>(hunks: impl Iterator<Item = &'a [RowState]>) -> Progress {
    let mut progress = Progress::default();
    for hunk in hunks {
        progress.total += hunk.len();
        progress.marked += hunk
            .iter()
            .filter(|row| **row != RowState::Unmarked)
            .count();
    }
    progress
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Arc<Snapshot> {
        Arc::new(Snapshot {
            pr: Pr {
                key: PrKey {
                    repo: "owner/project".into(),
                    number: 42,
                },
                head: "a".repeat(40),
                ..Pr::default()
            },
            files: ["src/lib.rs", "tests/check.rs"]
                .into_iter()
                .map(|path| DiffFile {
                    path: path.into(),
                    status: "modified".into(),
                    hunks: vec![Hunk {
                        header: "@@ -4,3 +4,3 @@".into(),
                        lines: vec![
                            Line {
                                old: Some(4),
                                new: Some(4),
                                text: "context".into(),
                            },
                            Line {
                                old: Some(5),
                                new: None,
                                text: "old".into(),
                            },
                            Line {
                                old: None,
                                new: Some(5),
                                text: "new".into(),
                            },
                            Line {
                                old: Some(6),
                                new: Some(6),
                                text: "context".into(),
                            },
                        ],
                    }],
                    ..DiffFile::default()
                })
                .collect(),
        })
    }

    fn anchor(file: usize, start: usize, end: usize) -> Anchor {
        Anchor {
            file,
            hunk: 0,
            start,
            end,
        }
    }

    fn question() -> Question {
        Question {
            prompt: "Which source row was removed?".into(),
            choices: vec!["The context row".into(), "The old declaration".into()],
            correct: 1,
            explanation: "It has no new line number.".into(),
            source: anchor(0, 1, 1),
        }
    }

    fn groups() -> Vec<Group> {
        vec![
            Group {
                title: "Implementation".into(),
                rationale: "Connects the source and its test.".into(),
                ranges: vec![anchor(0, 0, 2), anchor(1, 0, 0)],
            },
            Group {
                title: "Behavior".into(),
                rationale: "Shows the effect of the change.".into(),
                ranges: vec![anchor(0, 1, 3)],
            },
        ]
    }

    #[test]
    fn anchors_resolve_inclusive_rows_and_reject_invalid_bounds() {
        let snapshot = snapshot();
        assert_eq!(snapshot.hunk_anchor(0, 0), Some(anchor(0, 0, 3)));
        assert!(snapshot.resolve(anchor(0, 2, 1)).is_none());
        assert!(snapshot.resolve(anchor(0, 2, usize::MAX)).is_none());
        assert!(snapshot.resolve(anchor(2, 0, 0)).is_none());
        assert!(
            PinnedAnchor::new(
                Arc::clone(&snapshot),
                Anchor {
                    hunk: 1,
                    ..anchor(0, 0, 0)
                }
            )
            .is_err()
        );
        let source = PinnedAnchor::new(snapshot, anchor(0, 1, 2)).unwrap();
        let lines = source.lines().unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].old, lines[0].new), (Some(5), None));
        assert_eq!((lines[1].old, lines[1].new), (None, Some(5)));
    }

    #[test]
    fn overlapping_groups_share_unique_marks_and_reversible_reveals() {
        let snapshot = snapshot();
        let mut review = ReviewState::new(Arc::clone(&snapshot));
        review.set_groups(snapshot, groups()).unwrap();
        let groups = review.semantic().unwrap().groups();
        let first = groups[0].ranges[0];
        let second = groups[1].ranges[0];
        assert!(review.toggle_understood(first).unwrap());
        assert!(review.toggle_understood(second).unwrap());
        assert_eq!(
            review.progress(),
            Progress {
                marked: 4,
                total: 8
            }
        );
        assert_eq!(review.progress().percent(), 50);
        assert!(review.file_progress(0).unwrap().is_complete());

        let row = anchor(0, 1, 1);
        assert_eq!(review.row_state(0, 0, 1), Some(RowState::Folded));
        review.set_revealed(row, true).unwrap();
        assert!(review.is_understood(row));
        assert_eq!(review.row_state(0, 0, 1), Some(RowState::Revealed));
        assert_eq!(review.row_state(0, 0, 2), Some(RowState::Folded));
        assert_eq!(review.progress().marked, 4);
        review.set_revealed(row, false).unwrap();
        assert_eq!(review.row_state(0, 0, 1), Some(RowState::Folded));
        assert!(!review.toggle_understood(second).unwrap());
        assert_eq!(review.row_state(0, 0, 0), Some(RowState::Folded));
        assert_eq!(review.row_state(0, 0, 1), Some(RowState::Unmarked));
        assert!(!review.file_progress(0).unwrap().is_complete());
        assert!(review.set_understood(anchor(0, 1, 4), true).is_err());
        assert_eq!(review.progress().percent(), 13);
        assert_eq!(
            ReviewState::new(Snapshot::default()).progress().percent(),
            0
        );
    }

    #[test]
    fn refresh_only_copies_state_for_identical_files_and_keeps_old_citations() {
        let old = snapshot();
        let mut review = ReviewState::new(Arc::clone(&old));
        let changed = review.pin(anchor(0, 1, 2)).unwrap();
        let unchanged = anchor(1, 0, 0);
        review.begin_draft(changed.clone()).unwrap();
        review.set_initial_draft("What changed?").unwrap();
        let sent = review.initial_draft().unwrap().clone();
        let id = review.submit_question(&sent, "The declaration.").unwrap();
        review.set_reply_draft(id, "Why?").unwrap();
        review.begin_draft(changed.clone()).unwrap();
        review.set_initial_draft("Another question").unwrap();
        review.set_quiz(Arc::clone(&old), vec![question()]).unwrap();
        review.set_groups(Arc::clone(&old), groups()).unwrap();
        let quiz = review.quiz_mut().unwrap();
        quiz.select_answer(0, 1).unwrap();
        quiz.check_answer(0).unwrap();
        review.set_understood(changed.anchor, true).unwrap();
        review.set_understood(unchanged, true).unwrap();
        review.set_revealed(unchanged, true).unwrap();

        let mut metadata_update = old.as_ref().clone();
        metadata_update.pr.title = "Updated title".into();
        review.refresh(metadata_update).unwrap();
        assert_eq!(review.progress().marked, 3);
        assert!(!review.quiz().unwrap().is_outdated(review.snapshot()));
        assert!(!changed.is_outdated(review.snapshot()));

        let mut next = old.as_ref().clone();
        next.pr.head = "b".repeat(40);
        next.files[0].hunks[0].lines[2].text = "updated".into();
        next.files.swap(0, 1);
        review.refresh(next).unwrap();
        assert_eq!(review.progress().marked, 1);
        assert_eq!(review.row_state(0, 0, 0), Some(RowState::Revealed));
        assert_eq!(review.row_state(1, 0, 1), Some(RowState::Unmarked));

        let conversation = review.conversation(id).unwrap();
        assert!(conversation.source.is_outdated(review.snapshot()));
        assert_eq!(conversation.source.lines().unwrap()[1].text, "new");
        assert_eq!(conversation.draft, "Why?");
        let draft = review.initial_draft().unwrap();
        assert_eq!(draft.text, "Another question");
        assert!(Arc::ptr_eq(&draft.source.snapshot, &old));
        let quiz = review.quiz().unwrap();
        assert!(quiz.is_outdated(review.snapshot()));
        assert_eq!(quiz.score().correct, 1);
        assert!(Arc::ptr_eq(&quiz.source(0).unwrap().snapshot, &old));
        let semantic = review.semantic().unwrap();
        assert!(semantic.is_outdated(review.snapshot()));
        assert!(Arc::ptr_eq(&semantic.source(1, 0).unwrap().snapshot, &old));

        let mut foreign = old.as_ref().clone();
        foreign.pr.key.number += 1;
        assert!(review.refresh(foreign).is_err());
        assert_eq!(review.progress().marked, 1);
    }

    #[test]
    fn drafts_are_independent_and_success_only_clears_submitted_text() {
        let mut review = ReviewState::new(snapshot());
        let first = review.pin(anchor(0, 0, 0)).unwrap();
        let second = review.pin(anchor(1, 0, 0)).unwrap();
        review.begin_draft(first.clone()).unwrap();
        review.set_initial_draft(" \n ").unwrap();
        let draft = review.initial_draft().unwrap().clone();
        assert!(review.submit_question(&draft, "Response").is_err());
        assert!(review.conversations().is_empty());
        assert_eq!(review.initial_draft(), Some(&draft));

        review.set_initial_draft(" Initial question ").unwrap();
        let sent = review.initial_draft().unwrap().clone();
        assert!(review.submit_question(&sent, "").is_err());
        assert!(review.begin_draft(second.clone()).is_err());
        review.begin_draft(first).unwrap();
        assert_eq!(review.initial_draft(), Some(&sent));
        let first_id = review.submit_question(&sent, "First answer").unwrap();
        assert!(review.initial_draft().is_none());
        review.begin_draft(second).unwrap();
        review.set_initial_draft("Another question").unwrap();
        let sent = review.initial_draft().unwrap().clone();
        let second_id = review.submit_question(&sent, "Another answer").unwrap();
        assert_ne!(first_id, second_id);

        review.set_reply_draft(first_id, "A follow-up").unwrap();
        review.set_reply_draft(second_id, "Second draft").unwrap();
        assert!(review.submit_reply(first_id, "A follow-up", "").is_err());
        assert_eq!(review.conversation(first_id).unwrap().draft, "A follow-up");
        review.set_reply_draft(first_id, "New text").unwrap();
        review
            .submit_reply(first_id, "A follow-up", "Reply")
            .unwrap();
        let first = review.conversation(first_id).unwrap();
        assert_eq!(first.messages.len(), 4);
        assert_eq!(first.messages[0].text, "Initial question");
        assert!(first.messages[2].user);
        assert!(!first.messages[3].user);
        assert_eq!(first.draft, "New text");
        assert_eq!(
            review.conversation(second_id).unwrap().draft,
            "Second draft"
        );
        review.submit_reply(first_id, "New text", "Answer").unwrap();
        assert!(review.conversation(first_id).unwrap().draft.is_empty());
    }

    #[test]
    fn quiz_checks_and_resets_without_marking_source() {
        let snapshot = snapshot();
        let mut review = ReviewState::new(Arc::clone(&snapshot));
        review
            .set_quiz(snapshot, vec![question(), question()])
            .unwrap();
        let quiz = review.quiz_mut().unwrap();
        assert!(quiz.check_answer(0).is_err());
        assert!(quiz.select_answer(0, 2).is_err());
        quiz.select_answer(0, 0).unwrap();
        assert!(!quiz.check_answer(0).unwrap());
        assert!(quiz.select_answer(0, 1).is_err());
        quiz.select_answer(1, 1).unwrap();
        assert_eq!(quiz.score().answered, 1);
        assert!(quiz.check_answer(1).unwrap());
        assert_eq!(
            quiz.score(),
            QuizScore {
                correct: 1,
                answered: 2,
                total: 2
            }
        );
        assert_eq!(review.progress().marked, 0);
        let quiz = review.quiz_mut().unwrap();
        quiz.reset_answers();
        assert_eq!(quiz.score().answered, 0);
        assert_eq!(quiz.questions().len(), 2);
    }

    #[test]
    fn invalid_quiz_regeneration_preserves_pinned_questions_and_answers() {
        let old = snapshot();
        let mut review = ReviewState::new(Arc::clone(&old));
        review.set_quiz(Arc::clone(&old), vec![question()]).unwrap();
        let quiz = review.quiz_mut().unwrap();
        quiz.select_answer(0, 1).unwrap();
        quiz.check_answer(0).unwrap();
        let mut next = old.as_ref().clone();
        next.pr.head = "b".repeat(40);
        let next = Arc::new(next);
        review.refresh(Arc::clone(&next)).unwrap();

        let invalid = [
            Question {
                prompt: "\t".into(),
                ..question()
            },
            Question {
                explanation: "\n ".into(),
                ..question()
            },
            Question {
                choices: vec!["Only answer".into()],
                correct: 0,
                ..question()
            },
            Question {
                correct: usize::MAX,
                ..question()
            },
            Question {
                choices: vec!["One choice".into(), "\t".into()],
                ..question()
            },
            Question {
                choices: vec!["One choice".into(), "  ONE CHOICE  ".into()],
                ..question()
            },
            Question {
                source: anchor(0, 1, 4),
                ..question()
            },
        ];
        let batches = std::iter::once(vec![])
            .chain(invalid.into_iter().map(|invalid| vec![question(), invalid]));
        for batch in batches {
            assert!(review.set_quiz(Arc::clone(&next), batch).is_err());
            let quiz = review.quiz().unwrap();
            assert!(Arc::ptr_eq(quiz.snapshot(), &old));
            assert_eq!(quiz.questions(), &[question()]);
            assert_eq!(
                quiz.answers(),
                &[QuizAnswer {
                    selected: Some(1),
                    checked: true,
                }]
            );
        }
    }

    #[test]
    fn invalid_semantic_regeneration_preserves_pinned_groups() {
        let old = snapshot();
        let mut review = ReviewState::new(Arc::clone(&old));
        review.set_groups(Arc::clone(&old), groups()).unwrap();
        let mut next = old.as_ref().clone();
        next.pr.head = "b".repeat(40);
        let next = Arc::new(next);
        review.refresh(Arc::clone(&next)).unwrap();

        let [first, second]: [Group; 2] = groups().try_into().unwrap();
        let invalid = [
            Group {
                title: "\t".into(),
                ..second.clone()
            },
            Group {
                rationale: "\n ".into(),
                ..second.clone()
            },
            Group {
                ranges: vec![],
                ..second.clone()
            },
            Group {
                ranges: vec![anchor(0, 0, 1), anchor(1, 4, 4)],
                ..second
            },
        ];
        let batches = std::iter::once(vec![]).chain(
            invalid
                .into_iter()
                .map(|invalid| vec![first.clone(), invalid]),
        );
        for batch in batches {
            assert!(review.set_groups(Arc::clone(&next), batch).is_err());
            let semantic = review.semantic().unwrap();
            assert!(Arc::ptr_eq(semantic.snapshot(), &old));
            assert_eq!(semantic.groups(), groups());
        }
    }

    #[test]
    fn late_generation_stays_pinned_even_when_head_is_unchanged_but_diff_moves() {
        let old = snapshot();
        let mut review = ReviewState::new(Arc::clone(&old));
        let mut next = old.as_ref().clone();
        next.files.remove(0);
        review.refresh(next).unwrap();
        review.set_quiz(Arc::clone(&old), vec![question()]).unwrap();
        review.set_groups(old, groups()).unwrap();
        assert!(review.quiz().unwrap().is_outdated(review.snapshot()));
        assert!(review.semantic().unwrap().is_outdated(review.snapshot()));
        let source = review.quiz().unwrap().source(0).unwrap();
        assert_eq!(source.snapshot.files[0].path, "src/lib.rs");
        assert_eq!(source.lines().unwrap()[0].text, "old");
    }
}
