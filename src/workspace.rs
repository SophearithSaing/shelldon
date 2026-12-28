use std::{
    cell::Cell,
    collections::HashSet,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{
    Div, EventEmitter, FontWeight, Hsla, Role, ScrollHandle, Task, Window, div, prelude::*, px,
    relative,
};
use gpui_component::{
    Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    spinner::Spinner,
    tooltip::Tooltip,
};
use shelldon::{
    agent, demo,
    model::{Anchor, Pr, ReviewState, Snapshot},
    repository,
};

use crate::{
    chat::ChatUi,
    diff::DiffUi,
    study::StudyUi,
    theme::{MONO_FONT, MaterialIcon, Palette, SANS_FONT, STATUS_BAR_HEIGHT},
};

const DEMO_NEW_COMMITS: usize = 2;
const DEMO_UPDATED_COMMIT_COUNT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feature {
    Overview,
    Files,
    Quiz,
    Semantic,
}

impl Feature {
    fn tab(self) -> (&'static str, &'static str, MaterialIcon) {
        match self {
            Self::Overview => ("overview", "Overview", MaterialIcon::LibraryBooks),
            Self::Files => ("files", "Files changed", MaterialIcon::Difference),
            Self::Quiz => ("quiz", "Quiz", MaterialIcon::Quiz),
            Self::Semantic => ("semantic", "Semantic review", MaterialIcon::AccountTree),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Updates {
    #[default]
    Unchecked,
    Checking,
    Current,
    Available {
        new_commits: usize,
    },
    Failed(String),
}

impl Updates {
    fn compare(current: &Pr, remote: &Pr) -> Self {
        if same_source_metadata(current, remote) {
            return Self::Current;
        }
        let known: HashSet<&str> = current
            .commits
            .iter()
            .map(|commit| commit.oid.as_str())
            .collect();
        Self::Available {
            new_commits: remote
                .commits
                .iter()
                .filter(|commit| !known.contains(commit.oid.as_str()))
                .count(),
        }
    }

    fn refresh_label(&self) -> String {
        match self {
            Self::Available { new_commits: 0 } => "Source changed · Refresh".into(),
            Self::Available { new_commits: 1 } => "1 new commit · Refresh".into(),
            Self::Available { new_commits } => format!("{new_commits} new commits · Refresh"),
            _ => "Refresh".into(),
        }
    }
}

fn same_source_metadata(left: &Pr, right: &Pr) -> bool {
    left.head == right.head && left.base == right.base && left.files == right.files
}

enum FileJump {
    Preview(PreviewTarget),
    Changed(String),
    Missing(String),
}

struct PreviewTarget {
    path: String,
    expected: Box<Pr>,
    fetched_for_target: bool,
}

impl PreviewTarget {
    fn matches(&self, pr: &Pr) -> bool {
        same_source_metadata(&self.expected, pr)
    }
}

/// Orders metadata observations for one PR across library imports and source loads.
#[derive(Default)]
pub(crate) struct MetadataObservations {
    started: Cell<u64>,
    published: Cell<u64>,
}

impl MetadataObservations {
    pub(crate) fn start(&self) -> u64 {
        let version = self.started.get() + 1;
        self.started.set(version);
        version
    }

    pub(crate) fn publish(&self, version: u64) -> bool {
        if version <= self.published.get() {
            return false;
        }
        self.published.set(version);
        true
    }
}

pub struct Workspace {
    pub(crate) pr: Pr,
    pub(crate) demo: bool,
    pub(crate) feature: Feature,
    pub(crate) review: Option<ReviewState>,
    pub(crate) loading: bool,
    pub(crate) historical: Option<Arc<Snapshot>>,
    pub(crate) diff: DiffUi,
    pub(crate) chat: ChatUi,
    pub(crate) study: StudyUi,
    file_jump: Option<FileJump>,
    source_error: Option<String>,
    updates: Updates,
    demo_pending: bool,
    metadata: Rc<MetadataObservations>,
    source_observation: Option<u64>,
    source_cancel: Arc<AtomicBool>,
    source_job: Option<Task<()>>,
    update_job: Option<Task<()>>,
    overview_scroll: ScrollHandle,
    harness: String,
}

impl EventEmitter<Pr> for Workspace {}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Dropping a task cannot interrupt synchronous repository work that
        // has already started. Notify the worker before dropping its task.
        self.source_cancel.store(true, Ordering::Release);
    }
}

impl Workspace {
    pub fn new(pr: Pr, demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            pr,
            demo,
            feature: Feature::Overview,
            review: None,
            loading: false,
            historical: None,
            diff: DiffUi::default(),
            chat: ChatUi::new(window, cx),
            study: StudyUi::default(),
            file_jump: None,
            source_error: None,
            updates: Updates::Unchecked,
            demo_pending: false,
            metadata: Rc::default(),
            source_observation: None,
            source_cancel: Arc::new(AtomicBool::new(false)),
            source_job: None,
            update_job: None,
            overview_scroll: ScrollHandle::new(),
            harness: if demo { String::new() } else { agent::name() },
        }
    }

    pub(crate) fn with_metadata_observations(mut self, metadata: Rc<MetadataObservations>) -> Self {
        self.metadata = metadata;
        self
    }

    pub fn open_files(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        if !self.supports_source() {
            return;
        }
        if let Some(path) = path {
            self.open_preview(&self.pr.clone(), path, cx);
        } else {
            self.enter_files(cx);
        }
    }

    fn enter_files(&mut self, cx: &mut Context<Self>) {
        self.feature = Feature::Files;
        if self.review.is_none() && self.source_error.is_none() {
            self.load(cx);
        }
        cx.notify();
    }

    /// Open a file against the revision described by the library preview.
    /// Cached source may still be readable even when it cannot serve this link.
    pub(crate) fn open_preview(&mut self, pr: &Pr, path: String, cx: &mut Context<Self>) {
        if pr.key != self.pr.key || !self.supports_source() {
            return;
        }
        self.historical = None;
        self.file_jump = Some(FileJump::Preview(PreviewTarget {
            path,
            expected: Box::new(pr.clone()),
            fetched_for_target: false,
        }));
        if let Some(path) = self.resolve_file_jump() {
            self.source_loaded(Some(path), cx);
        }
        self.enter_files(cx);
    }

    fn resolve_file_jump(&mut self) -> Option<String> {
        let source = self.review.as_ref()?.snapshot();
        let remaining = match self.file_jump.take()? {
            FileJump::Preview(target) => {
                let exists = source.files.iter().any(|file| {
                    file.path == target.path || file.old_path.as_deref() == Some(&target.path)
                });
                if target.matches(&source.pr) && exists {
                    return Some(target.path);
                }
                if target.fetched_for_target {
                    if exists {
                        FileJump::Changed(target.path)
                    } else {
                        FileJump::Missing(target.path)
                    }
                } else {
                    FileJump::Preview(target)
                }
            }
            notice => notice,
        };
        self.file_jump = Some(remaining);
        None
    }

    fn open_changed_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(FileJump::Changed(path)) = &self.file_jump {
            let path = path.clone();
            self.file_jump = None;
            self.source_loaded(Some(path), cx);
        }
    }

    /// The current review source, even when Files is showing a pinned revision.
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.review
            .as_ref()
            .map(|review| review.snapshot().as_ref())
    }

    pub(crate) fn jump(&mut self, snapshot: Arc<Snapshot>, anchor: Anchor, cx: &mut Context<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        if snapshot.pr.key != self.pr.key || snapshot.resolve(anchor).is_none() {
            return;
        }
        self.feature = Feature::Files;
        self.file_jump = None;
        self.historical = (!review.snapshot().same_revision(&snapshot)).then_some(snapshot);
        self.reveal(anchor, cx);
        cx.notify();
    }

    /// Start the initial source load without changing the selected feature.
    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        if self.review.is_none() {
            self.start_source(false, cx);
        }
    }

    fn supports_source(&self) -> bool {
        !self.demo || self.pr.key.number == 248
    }

    fn start_source(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if self.loading || !self.supports_source() {
            return;
        }
        // A source fetch supersedes any in-flight metadata-only check.
        if self.updates == Updates::Checking {
            self.update_job.take();
            self.updates = Updates::Unchecked;
        }
        self.loading = true;
        self.source_error = None;
        self.source_observation = Some(self.metadata.start());
        match &mut self.file_jump {
            Some(FileJump::Preview(target)) => target.fetched_for_target = true,
            Some(FileJump::Changed(_) | FileJump::Missing(_)) => self.file_jump = None,
            None => {}
        }
        let demo = self.demo;
        // The fixture has two revisions. Don't consume the simulated remote
        // commits on automatic source load: apply them only on explicit refresh.
        let demo_updated =
            self.pr.commits.len() >= DEMO_UPDATED_COMMIT_COUNT || (refresh && self.demo_pending);
        let pr = self.pr.clone();
        let cancel = Arc::clone(&self.source_cancel);
        let executor = cx.background_executor().clone();
        self.source_job = Some(cx.spawn(async move |workspace, cx| {
            if demo {
                executor.timer(Duration::from_millis(1400)).await;
            }
            let result = executor
                .spawn(async move {
                    if demo {
                        Ok(demo::source(&pr, demo_updated))
                    } else {
                        repository::load_source(&pr.key, &cancel)
                    }
                })
                .await;
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.finish_source(result, demo_updated, cx);
            });
        }));
        cx.notify();
    }

    fn finish_source(
        &mut self,
        result: anyhow::Result<Snapshot>,
        demo_updated: bool,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        let observation = self.source_observation.take();
        match result.and_then(|snapshot| self.adopt_source(snapshot)) {
            Ok(()) => {
                if self.demo && demo_updated {
                    self.demo_pending = false;
                }
                self.updates = if self.demo_pending {
                    Updates::Available {
                        new_commits: DEMO_NEW_COMMITS,
                    }
                } else {
                    Updates::Unchecked
                };
                // A fetch started before the preview was opened may contain
                // older metadata. A fetch started for it is authoritative,
                // even if the remote rolled back to a previously cached head.
                let stale_preview_result = matches!(
                    &self.file_jump,
                    Some(FileJump::Preview(target))
                        if !target.fetched_for_target && !target.matches(&self.pr)
                );
                let path = self.resolve_file_jump();
                self.source_loaded(path, cx);
                if !stale_preview_result
                    && observation.is_some_and(|version| self.metadata.publish(version))
                {
                    cx.emit(self.pr.clone());
                }
            }
            Err(error) => self.source_error = Some(format!("{error:#}")),
        }
        self.study_loaded(cx);
        cx.notify();
    }

    fn adopt_source(&mut self, snapshot: Snapshot) -> anyhow::Result<()> {
        anyhow::ensure!(
            snapshot.pr.key == self.pr.key,
            "source belongs to a different pull request"
        );
        let snapshot = Arc::new(snapshot);
        if let Some(review) = &mut self.review {
            review.refresh(Arc::clone(&snapshot))?;
        } else {
            self.review = Some(ReviewState::new(Arc::clone(&snapshot)));
        }
        if self
            .historical
            .as_ref()
            .is_some_and(|old| old.same_revision(&snapshot))
        {
            self.historical = None;
        }
        self.pr = snapshot.pr.clone();
        Ok(())
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.updates == Updates::Checking {
            return;
        }
        if self.demo {
            self.updates = if self.demo_pending {
                Updates::Available {
                    new_commits: DEMO_NEW_COMMITS,
                }
            } else {
                Updates::Current
            };
            cx.notify();
            return;
        }

        self.updates = Updates::Checking;
        let pr = self.pr.clone();
        let key = pr.key.clone();
        let fetch = cx
            .background_executor()
            .spawn(async move { repository::metadata(&key) });
        self.update_job = Some(cx.spawn(async move |workspace, cx| {
            let result = fetch.await;
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.updates = match result {
                    Ok(remote) => Updates::compare(&pr, &remote),
                    Err(error) => Updates::Failed(format!("{error:#}")),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_feature(&mut self, feature: Feature, cx: &mut Context<Self>) {
        if feature == Feature::Files {
            self.open_files(None, cx);
        } else {
            self.feature = feature;
            cx.notify();
        }
    }

    fn return_to_current(&mut self, cx: &mut Context<Self>) {
        self.historical = None;
        self.source_loaded(None, cx);
        cx.notify();
    }

    fn simulate_commits(&mut self, cx: &mut Context<Self>) {
        self.demo_pending = true;
        self.updates = Updates::Available {
            new_commits: DEMO_NEW_COMMITS,
        };
        cx.notify();
    }

    fn render_header(&self, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let pr = &self.pr;
        let title = format!("{} · #{}", pr.title, pr.key.number);
        let refresh = if self.loading {
            if self.review.is_some() {
                "Refreshing…"
            } else {
                "Loading…"
            }
            .into()
        } else {
            self.updates.refresh_label()
        };
        let check_busy = self.updates == Updates::Checking;
        let available = matches!(self.updates, Updates::Available { .. });
        let source_controls = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(
                Button::new("check-updates")
                    .ghost()
                    .small()
                    .disabled(self.loading)
                    .loading(check_busy)
                    .label(if check_busy {
                        "Checking…"
                    } else {
                        "Check for updates"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
            )
            .child(
                Button::new("refresh-source")
                    .small()
                    .icon(material(MaterialIcon::Refresh))
                    .loading(self.loading)
                    .label(refresh)
                    .tooltip("Refresh PR source")
                    .when(available, |button| {
                        button.bg(palette.accent_soft).text_color(palette.accent)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.start_source(true, cx))),
            );
        let state_ink = if pr.state.eq_ignore_ascii_case("open") {
            palette.accent
        } else {
            palette.muted
        };
        div()
            .flex_none()
            .bg(palette.paper)
            .border_b_1()
            .border_color(palette.border)
            .px_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(40.))
                    .child(
                        div()
                            .max_w(px(270.))
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .truncate()
                            .child(format!("{}  /", pr.key.repo)),
                    )
                    .child(
                        div()
                            .id("pr-title")
                            .min_w_0()
                            .flex_1()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title.clone())
                            .tooltip(move |window, cx| {
                                Tooltip::new(title.clone()).build(window, cx)
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .rounded(px(5.))
                            .px_2()
                            .py_0p5()
                            .text_size(px(11.))
                            .bg(if state_ink == palette.accent {
                                palette.accent_soft
                            } else {
                                palette.surface
                            })
                            .text_color(state_ink)
                            .child(MaterialIcon::Merge.render(px(13.), state_ink))
                            .child(pr.state.clone()),
                    )
                    .when(self.supports_source(), |bar| bar.child(source_controls)),
            )
            .child(self.render_feature_tabs(palette, cx))
    }

    fn render_feature_tabs(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let features = if self.supports_source() {
            &[
                Feature::Overview,
                Feature::Files,
                Feature::Quiz,
                Feature::Semantic,
            ][..]
        } else {
            &[Feature::Overview][..]
        };
        div()
            .id("feature-tabs")
            .role(Role::TabList)
            .aria_label("PR features")
            .flex()
            .items_center()
            .gap(px(24.))
            .h(px(32.))
            .children(features.iter().copied().map(|feature| {
                let (id, label, icon) = feature.tab();
                let active = self.feature == feature;
                let color = if active {
                    palette.accent
                } else {
                    palette.muted
                };
                let count = self.review.as_ref().and_then(|review| match feature {
                    Feature::Overview => None,
                    Feature::Files => Some(review.snapshot().files.len()),
                    Feature::Quiz => review.quiz().map(|quiz| quiz.questions().len()),
                    Feature::Semantic => review.semantic().map(|semantic| semantic.groups().len()),
                });
                div()
                    .h_full()
                    .border_b_2()
                    .border_color(if active {
                        palette.accent
                    } else {
                        palette.paper
                    })
                    .child(
                        Button::new(id)
                            .small()
                            .ghost()
                            .compact()
                            .px_0p5()
                            .text_color(color)
                            .role(Role::Tab)
                            .aria_selected(active)
                            .icon(material(icon))
                            .label(label)
                            .when(active, |button| button.font_weight(FontWeight::SEMIBOLD))
                            .when_some(count, |button, count| {
                                button.child(
                                    div()
                                        .px_1()
                                        .rounded(px(4.))
                                        .bg(palette.surface)
                                        .text_color(palette.muted)
                                        .text_size(px(10.))
                                        .child(count.to_string()),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_feature(feature, cx);
                            })),
                    )
            }))
    }

    fn render_overview(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let pr = &self.pr;
        let initials: String = pr
            .author
            .chars()
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        let count = pr.commits.len();
        let open = self.supports_source();
        let author = div()
            .flex()
            .gap_2()
            .items_center()
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .rounded_full()
                    .bg(palette.navigation)
                    .text_color(palette.accent)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(initials),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(pr.author.clone()),
            )
            .child(
                div()
                    .text_color(palette.muted)
                    .child("opened this pull request"),
            );
        let description = card(palette)
            .child(author)
            .child(
                div()
                    .text_size(px(23.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(pr.title.clone()),
            )
            .child(if pr.body.trim().is_empty() {
                "No description provided.".to_string()
            } else {
                pr.body.clone()
            })
            .when(open, |description| {
                description.child(
                    div().child(
                        Button::new("overview-files")
                            .primary()
                            .label("Read the changes")
                            .icon(material(MaterialIcon::ArrowForward))
                            .on_click(cx.listener(|this, _, _, cx| this.open_files(None, cx))),
                    ),
                )
            })
            .when(!open, |description| {
                description.child(
                    div()
                        .text_color(palette.muted)
                        .child("The full review demo is available in PR #248."),
                )
            });
        let timeline = div()
            .flex()
            .flex_col()
            .gap_3()
            .pl_5()
            .border_l_1()
            .border_color(palette.border)
            .text_color(palette.muted)
            .text_size(px(12.))
            .child(status_item(
                MaterialIcon::Commit,
                format!("{count} {}", if count == 1 { "commit" } else { "commits" }),
                palette.muted,
            ))
            .children(pr.commits.iter().map(|commit| {
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .min_w_0()
                    .child(
                        div()
                            .flex_none()
                            .font_family(MONO_FONT)
                            .text_color(palette.accent)
                            .child(short_oid(&commit.oid)),
                    )
                    .child(div().min_w_0().child(commit.title.clone()))
            }))
            .child(status_item(
                MaterialIcon::CheckCircle,
                if pr.checks.is_empty() {
                    "No check status reported".into()
                } else {
                    pr.checks.clone()
                },
                palette.muted,
            ));
        let details = card(palette)
            .flex_none()
            .w(px(280.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Review details"),
            )
            .child(detail("Author", pr.author.clone(), false, palette))
            .child(detail("Repository", pr.key.repo.clone(), false, palette))
            .child(detail("Merge into", pr.base.clone(), true, palette))
            .child(detail("From branch", pr.branch.clone(), true, palette))
            .when(!pr.updated.is_empty(), |details| {
                details.child(detail("Updated", pr.updated.clone(), false, palette))
            })
            .when(!pr.files.is_empty(), |details| {
                details.child(
                    div()
                        .flex()
                        .gap_2()
                        .text_size(px(12.))
                        .child(format!("{} files", pr.files.len()))
                        .child(
                            div()
                                .text_color(palette.success)
                                .child(format!("+{}", pr.additions)),
                        )
                        .child(
                            div()
                                .text_color(palette.error)
                                .child(format!("−{}", pr.deletions)),
                        ),
                )
            })
            .when(open, |details| {
                details.child(
                    div()
                        .rounded(px(6.))
                        .bg(palette.canvas)
                        .text_size(px(12.))
                        .p_3()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Your harness is the brain."),
                        )
                        .child(div().text_color(palette.muted).child(if self.demo {
                            "Demo · No GitHub or harness connection".to_string()
                        } else {
                            format!("Local harness · {}", self.harness)
                        })),
                )
            })
            .when(open && self.demo, |details| {
                details.child(
                    Button::new("demo-add-commits")
                        .small()
                        .label("Demo: add 2 commits")
                        .disabled(
                            self.loading
                                || self.demo_pending
                                || pr.commits.len() >= DEMO_UPDATED_COMMIT_COUNT,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.simulate_commits(cx))),
                )
            });
        div()
            .id("overview")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.overview_scroll)
            .px(px(40.))
            .py(px(36.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .mx_auto()
                    .max_w(px(1120.))
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_5()
                            .child(description)
                            .child(timeline),
                    )
                    .child(details),
            )
    }

    fn render_initial_source(
        &mut self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tree = div()
            .flex_none()
            .w(px(190.))
            .border_r_1()
            .border_color(palette.border)
            .px_3()
            .py_2()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .child("Files changed")
            .children((0..4).filter(|_| self.loading).map(|row| {
                div()
                    .mt_4()
                    .h(px(10.))
                    .w(relative(if row % 2 == 0 { 1. } else { 0.75 }))
                    .rounded(px(4.))
                    .bg(palette.border)
            }));
        let center = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .bg(palette.paper)
            .child(
                div()
                    .id("source-loading-status")
                    .role(Role::Status)
                    .p(px(18.))
                    .border_b_1()
                    .border_color(palette.border)
                    .text_size(px(12.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if self.loading {
                                "Loading file changes…"
                            } else {
                                "No source loaded"
                            }),
                    )
                    .when(self.loading, |status| {
                        status.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .pt_1()
                                .text_size(px(11.))
                                .text_color(palette.muted)
                                .child(Spinner::new().xsmall().color(palette.accent))
                                .child("Fetching the PR diff"),
                        )
                    }),
            )
            .when(self.loading, |center| {
                center.child(
                    div()
                        .m_4()
                        .pb_4()
                        .border_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .h(px(32.))
                                .bg(palette.surface)
                                .border_b_1()
                                .border_color(palette.border),
                        )
                        .children((0..12).map(|row| {
                            div()
                                .mt(px(17.))
                                .mx_6()
                                .h(px(10.))
                                .w(relative([0.65, 0.45, 0.75, 0.65][row % 4]))
                                .bg(palette.surface)
                        })),
                )
            });
        div()
            .flex()
            .size_full()
            .child(tree)
            .child(center)
            .child(self.render_chat(window, cx))
    }

    fn render_status(&self, palette: &Palette) -> Div {
        let pr = if self.feature == Feature::Files {
            self.historical
                .as_ref()
                .map_or(&self.pr, |snapshot| &snapshot.pr)
        } else {
            &self.pr
        };
        div()
            .flex()
            .flex_none()
            .h(STATUS_BAR_HEIGHT)
            .px(px(14.))
            .items_center()
            .gap(px(18.))
            .border_t_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .text_size(px(11.))
            .text_color(palette.muted)
            .when(!pr.branch.is_empty(), |bar| {
                bar.child(status_item(
                    MaterialIcon::AccountTree,
                    pr.branch.clone(),
                    palette.muted,
                ))
            })
            .when(!pr.head.is_empty(), |bar| {
                bar.child(status_item(
                    MaterialIcon::Commit,
                    short_oid(&pr.head),
                    palette.muted,
                ))
            })
            .when(self.updates == Updates::Current, |bar| {
                bar.child("No source updates found")
            })
            .child(div().ml_auto().child(if self.demo {
                "Demo workspace · Sample data".to_string()
            } else {
                format!("Local harness · {}", self.harness)
            }))
    }

    fn render_file_jump_notice(&self, palette: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.feature != Feature::Files || self.loading || self.source_error.is_some() {
            return None;
        }
        let (message, action) = match self.file_jump.as_ref()? {
            FileJump::Preview(target) => (
                format!(
                    "Refresh source to open {} from the library preview. Showing cached source.",
                    target.path
                ),
                Button::new("refresh-preview-source")
                    .small()
                    .label("Refresh source")
                    .on_click(cx.listener(|this, _, _, cx| this.start_source(true, cx))),
            ),
            FileJump::Changed(path) => (
                format!(
                    "Source changed since the library preview. Open {path} on the current revision?"
                ),
                Button::new("open-preview-on-current-source")
                    .small()
                    .label("Open in current source")
                    .on_click(cx.listener(|this, _, _, cx| this.open_changed_preview(cx))),
            ),
            FileJump::Missing(path) => (
                format!("{path} is not in the changed files for the refreshed revision."),
                Button::new("dismiss-missing-preview-file")
                    .small()
                    .label("Dismiss")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.file_jump = None;
                        cx.notify();
                    })),
            ),
        };
        Some(notice(
            palette.warning_soft,
            palette.warning,
            palette,
            message,
            action,
        ))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::current(cx);
        let error = self
            .source_error
            .as_ref()
            .map(|error| {
                (
                    if self.review.is_some() {
                        "Could not refresh source (showing cached source)"
                    } else {
                        "Could not load source"
                    },
                    error,
                    true,
                )
            })
            .or(match &self.updates {
                Updates::Failed(error) => Some(("Could not check for updates", error, false)),
                _ => None,
            });
        let error = error.map(|(title, message, retry_source)| {
            notice(
                palette.error_soft,
                palette.error,
                palette,
                format!("{title} · {message}"),
                Button::new("retry-source-operation")
                    .small()
                    .label("Retry")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if retry_source {
                            this.start_source(true, cx);
                        } else {
                            this.check_updates(cx);
                        }
                    })),
            )
        });
        let historical = self
            .historical
            .as_ref()
            .filter(|_| self.feature == Feature::Files)
            .map(|old| {
                notice(
                    palette.warning_soft,
                    palette.warning,
                    palette,
                    format!("Viewing earlier source · {}", short_oid(&old.pr.head)),
                    Button::new("return-to-current")
                        .small()
                        .label("Return to current source")
                        .on_click(cx.listener(|this, _, _, cx| this.return_to_current(cx))),
                )
            });
        let file_jump = self.render_file_jump_notice(palette, cx);
        let header = self.render_header(palette, cx);
        let body = match self.feature {
            Feature::Overview => self.render_overview(palette, cx).into_any_element(),
            Feature::Files if self.review.is_none() => self
                .render_initial_source(palette, window, cx)
                .into_any_element(),
            Feature::Files => self.render_diff(window, cx),
            Feature::Quiz | Feature::Semantic => self.render_study(window, cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(palette.canvas)
            .font_family(SANS_FONT)
            .text_color(palette.ink)
            .child(header)
            .children(error)
            .children(historical)
            .children(file_jump)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            )
            .child(self.render_status(palette))
    }
}

fn material(icon: MaterialIcon) -> Icon {
    Icon::empty().path(icon.path())
}

fn short_oid(oid: &str) -> String {
    oid.chars().take(7).collect()
}

fn card(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.paper)
        .p_6()
        .gap_3()
        .text_size(px(13.))
}

fn detail(label: &'static str, value: String, mono: bool, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(px(11.))
                .text_color(palette.muted)
                .child(label),
        )
        .child(
            div()
                .when(mono, |value| value.font_family(MONO_FONT))
                .child(value),
        )
}

fn status_item(icon: MaterialIcon, text: String, color: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .gap(px(5.))
        .child(icon.render(px(13.), color).flex_none())
        .child(div().min_w_0().truncate().child(text))
}

fn notice(bg: Hsla, ink: Hsla, palette: &Palette, message: String, action: Button) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(bg)
        .text_color(ink)
        .border_b_1()
        .border_color(palette.border)
        .px_4()
        .py_1()
        .text_size(px(12.))
        .child(div().min_w_0().flex_1().child(message))
        .child(action.flex_none())
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use gpui::{AppContext, Entity, TestAppContext, size};
    use gpui_component::Root;
    use shelldon::model::{Commit, DiffFile, FileStat};

    fn pr(head: &str, commits: &[&str]) -> Pr {
        Pr {
            head: head.into(),
            commits: commits
                .iter()
                .map(|oid| Commit {
                    oid: (*oid).into(),
                    title: String::new(),
                })
                .collect(),
            ..Pr::default()
        }
    }

    #[test]
    fn update_detection_counts_unseen_commits_even_after_a_force_push() {
        let current = pr("b", &["a", "b"]);
        let remote = pr("d", &["c", "d"]);
        assert_eq!(
            Updates::compare(&current, &remote).refresh_label(),
            "2 new commits · Refresh"
        );
    }

    #[test]
    fn update_detection_distinguishes_source_changes_from_metadata_changes() {
        let current = pr("a", &["a"]);
        let mut remote = current.clone();
        remote.title = "New title".into();
        assert_eq!(Updates::compare(&current, &remote), Updates::Current);
        remote.files.push(FileStat {
            path: "src/lib.rs".into(),
            additions: 1,
            deletions: 0,
        });
        assert_eq!(
            Updates::compare(&current, &remote).refresh_label(),
            "Source changed · Refresh"
        );
    }

    fn demo_workspace(cx: &mut TestAppContext) -> Entity<Workspace> {
        cx.update(gpui_component::init);
        let mut workspace = None;
        cx.open_window(size(px(1120.), px(720.)), |window, cx| {
            let pr = demo::library().remove(0);
            let view = cx.new(|cx| Workspace::new(pr, true, window, cx));
            workspace = Some(view.clone());
            Root::new(view, window, cx)
        });
        workspace.unwrap()
    }

    #[gpui::test]
    fn failed_refresh_keeps_source_and_older_links_do_not_repoint_library(cx: &mut TestAppContext) {
        let workspace = demo_workspace(cx);
        let emitted = Rc::new(RefCell::new(Vec::new()));
        let _source_events = cx.update(|cx| {
            let emitted = Rc::clone(&emitted);
            cx.subscribe(&workspace, move |view, pr: &Pr, cx| {
                assert_eq!(view.read(cx).snapshot().map(|source| &source.pr), Some(pr));
                emitted.borrow_mut().push(pr.commits.len());
            })
        });

        workspace.update(cx, |view, cx| {
            assert_eq!(view.feature, Feature::Overview);
            assert!(view.snapshot().is_none());
            view.simulate_commits(cx);
            view.open_preview(&view.pr.clone(), "src/auth/refresh.ts".into(), cx);
            assert!(view.loading);
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();

        let old = workspace.update(cx, |view, cx| {
            assert_eq!(view.pr.commits.len(), 3, "automatic load is not refresh");
            assert_eq!(view.updates.refresh_label(), "2 new commits · Refresh");
            assert!(view.file_jump.is_none());
            let original = Arc::clone(view.review.as_ref().unwrap().snapshot());
            view.finish_source(Err(anyhow::anyhow!("Offline")), false, cx);
            assert!(Arc::ptr_eq(
                &original,
                view.review.as_ref().unwrap().snapshot()
            ));
            assert_eq!(view.source_error.as_deref(), Some("Offline"));
            view.start_source(true, cx);
            assert!(view.loading);
            assert!(view.source_error.is_none());
            assert_eq!(view.snapshot(), Some(original.as_ref()));
            original
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();

        workspace.update(cx, |view, cx| {
            assert!(!view.loading);
            assert_eq!(view.pr.commits.len(), DEMO_UPDATED_COMMIT_COUNT);
            assert_eq!(view.updates, Updates::Unchecked);
            view.jump(Arc::clone(&old), old.hunk_anchor(0, 0).unwrap(), cx);
            assert_eq!(view.historical.as_ref(), Some(&old));
            assert!(!view.snapshot().unwrap().same_revision(&old));
            view.return_to_current(cx);
            assert!(view.historical.is_none());
        });
        assert_eq!(&*emitted.borrow(), &[3, DEMO_UPDATED_COMMIT_COUNT]);
    }

    #[gpui::test]
    fn newer_preview_waits_for_explicit_refresh_and_retries_without_losing_target(
        cx: &mut TestAppContext,
    ) {
        let workspace = demo_workspace(cx);
        let emitted = Rc::new(RefCell::new(Vec::new()));
        let _source_events = cx.update(|cx| {
            let emitted = Rc::clone(&emitted);
            cx.subscribe(&workspace, move |_, pr: &Pr, _| {
                emitted.borrow_mut().push(pr.commits.len());
            })
        });
        workspace.update(cx, |view, cx| {
            let original = demo::source(&view.pr, false);
            view.start_source(false, cx);
            view.source_job.take();
            view.finish_source(Ok(original.clone()), false, cx);
            let original_arc = view.review.as_ref().unwrap().snapshot().clone();
            let mut latest = demo::source(&view.pr, true);
            let new_path = "src/auth/new.ts";
            latest.pr.files.push(FileStat {
                path: new_path.into(),
                ..FileStat::default()
            });
            latest.files.push(DiffFile {
                path: new_path.into(),
                ..DiffFile::default()
            });

            view.open_preview(&original.pr, new_path.into(), cx);
            assert!(!view.loading, "a missing path waits for explicit refresh");
            assert!(matches!(view.file_jump, Some(FileJump::Preview(_))));

            // A matching path in the cached source does not make the cached
            // revision safe to navigate to from this preview.
            view.open_preview(&latest.pr, "src/auth/refresh.ts".into(), cx);
            assert!(matches!(view.file_jump, Some(FileJump::Preview(_))));
            view.open_preview(&latest.pr, new_path.into(), cx);
            assert_eq!(view.feature, Feature::Files);
            assert!(!view.loading);
            assert!(Arc::ptr_eq(
                &original_arc,
                view.review.as_ref().unwrap().snapshot()
            ));

            view.start_source(true, cx);
            assert!(view.loading);
            view.source_job.take();
            view.finish_source(Err(anyhow::anyhow!("offline")), false, cx);
            assert_eq!(view.source_error.as_deref(), Some("offline"));
            assert!(matches!(view.file_jump, Some(FileJump::Preview(ref target)) if target.path == new_path));
            assert!(Arc::ptr_eq(
                &original_arc,
                view.review.as_ref().unwrap().snapshot()
            ));

            view.start_source(true, cx);
            view.source_job.take();
            view.finish_source(Ok(latest.clone()), true, cx);
            assert!(view.file_jump.is_none());
            assert_eq!(view.snapshot(), Some(&latest));
        });
        assert_eq!(&*emitted.borrow(), &[3, DEMO_UPDATED_COMMIT_COUNT]);
    }

    #[gpui::test]
    fn explicit_preview_refresh_publishes_rollback_and_offers_current_file(
        cx: &mut TestAppContext,
    ) {
        let workspace = demo_workspace(cx);
        let emitted = Rc::new(RefCell::new(Vec::new()));
        let _source_events = cx.update(|cx| {
            let emitted = Rc::clone(&emitted);
            cx.subscribe(&workspace, move |_, pr: &Pr, _| {
                emitted.borrow_mut().push(pr.head.clone());
            })
        });
        let head = workspace.update(cx, |view, cx| {
            let original = demo::source(&view.pr, false);
            view.start_source(false, cx);
            view.source_job.take();
            view.finish_source(Ok(original.clone()), false, cx);
            let preview = demo::source(&view.pr, true);
            let path = "src/auth/refresh.ts";

            // A fetch already in flight when the file is requested must not
            // claim that the imported revision was rolled back.
            view.start_source(true, cx);
            view.open_preview(&preview.pr, path.into(), cx);
            view.source_job.take();
            view.finish_source(Ok(original.clone()), false, cx);
            assert!(matches!(view.file_jump, Some(FileJump::Preview(_))));

            // The explicit refresh observes a rollback to the cached source.
            // It no longer requires refresh and doesn't jump without consent.
            view.start_source(true, cx);
            view.source_job.take();
            view.finish_source(Ok(original.clone()), false, cx);
            assert!(
                matches!(view.file_jump, Some(FileJump::Changed(ref changed)) if changed == path)
            );
            assert_eq!(view.snapshot(), Some(&original));
            view.open_changed_preview(cx);
            assert!(view.file_jump.is_none());
            original.pr.head
        });
        assert_eq!(&*emitted.borrow(), &[head.clone(), head]);
    }

    #[gpui::test]
    fn refresh_to_later_revision_reports_missing_preview_file(cx: &mut TestAppContext) {
        let workspace = demo_workspace(cx);
        workspace.update(cx, |view, cx| {
            let original = demo::source(&view.pr, false);
            view.start_source(false, cx);
            view.source_job.take();
            view.finish_source(Ok(original), false, cx);
            let preview = demo::source(&view.pr, true);
            let path = "src/auth/refresh.ts";
            let mut later = preview.clone();
            later.pr.head = "latest".into();
            later.pr.files.retain(|file| file.path != path);
            later.files.retain(|file| file.path != path);

            // An earlier in-flight fetch is not proof that the selected file
            // is absent; the user must be able to refresh for this target.
            view.start_source(true, cx);
            view.open_preview(&preview.pr, path.into(), cx);
            view.source_job.take();
            view.finish_source(Ok(later.clone()), true, cx);
            assert!(matches!(view.file_jump, Some(FileJump::Preview(_))));

            view.start_source(true, cx);
            view.source_job.take();
            view.finish_source(Ok(later.clone()), true, cx);
            assert!(
                matches!(view.file_jump, Some(FileJump::Missing(ref missing)) if missing == path)
            );
            assert_eq!(view.snapshot(), Some(&later));
        });
    }

    #[gpui::test]
    fn dropped_workspace_cancels_a_blocked_source_worker(cx: &mut TestAppContext) {
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        cx.update(gpui_component::init);
        let pr = demo::library().remove(0);
        let window = cx.open_window(size(px(1120.), px(720.)), |_, _| Host);
        let workspace = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| Workspace::new(pr.clone(), true, window, cx))
            })
            .unwrap();
        let cancel = workspace.update(cx, |view, cx| {
            view.load(cx);
            Arc::clone(&view.source_cancel)
        });
        cx.run_until_parked(); // The real source task is waiting on the demo timer.
        assert!(!cancel.load(Ordering::Acquire));
        let weak = workspace.downgrade();

        std::thread::scope(|scope| {
            // Stand in for a synchronous repository worker blocked on the PR
            // checkout lock. It owns only a clone of the task's cancel flag.
            let worker_cancel = Arc::clone(&cancel);
            let (entered, ready) = std::sync::mpsc::channel();
            let (unlock, acquired) = std::sync::mpsc::channel();
            let worker = scope.spawn(move || {
                entered.send(()).unwrap();
                acquired.recv().unwrap();
                worker_cancel.load(Ordering::Acquire)
            });
            ready.recv_timeout(Duration::from_secs(2)).unwrap();
            cx.update(|_| drop(workspace));
            cx.run_until_parked();
            let dropped = weak.upgrade().is_none();
            let cancelled_before_unlock = cancel.load(Ordering::Acquire);
            let reopened = window
                .update(cx, |_, window, cx| {
                    cx.new(|cx| Workspace::new(pr, true, window, cx))
                })
                .unwrap();
            unlock.send(()).unwrap();

            assert!(dropped);
            assert!(cancelled_before_unlock);
            assert!(worker.join().unwrap());
            assert!(!cx.read(|cx| reopened.read(cx).source_cancel.load(Ordering::Acquire)));
        });
    }
}
