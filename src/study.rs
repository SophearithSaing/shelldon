use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use gpui::{
    AnyElement, Context, Div, FontWeight, ScrollHandle, SharedString, Task, Window, div, point,
    prelude::*, px,
};
use gpui_component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    live_region::LiveRegion,
    progress::Progress,
    radio::{Radio, RadioGroup},
};
use shelldon::{
    agent, demo,
    model::{Group, PinnedAnchor, Question, Quiz, Snapshot},
};

use crate::{
    theme::{Mascot, MaterialIcon, Palette},
    workspace::{Feature, Workspace},
};

const DEMO_DELAY: Duration = Duration::from_millis(1600);

#[derive(Clone, Copy)]
enum Study {
    Quiz,
    Semantic,
}

impl Study {
    fn name(self) -> &'static str {
        match self {
            Self::Quiz => "quiz",
            Self::Semantic => "semantic review",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Quiz => "Quiz",
            Self::Semantic => "Semantic review",
        }
    }

    fn description(self, pending: bool) -> &'static str {
        match (self, pending) {
            (Self::Quiz, false) => "Check your understanding with questions about this PR.",
            (Self::Quiz, true) => "Preparing questions and source-backed explanations.",
            (Self::Semantic, false) => {
                "Review related changes together, grouped across files by intent."
            }
            (Self::Semantic, true) => "Connecting related code changes across files.",
        }
    }

    fn mascot(self) -> Mascot {
        match self {
            Self::Quiz => Mascot::Quiz,
            Self::Semantic => Mascot::SemanticReview,
        }
    }

    fn generate(self, snapshot: &Snapshot, demo_mode: bool, cancel: &AtomicBool) -> Result<Output> {
        Ok(match (self, demo_mode) {
            (Self::Quiz, true) => Output::Quiz(demo::quiz(snapshot)),
            (Self::Quiz, false) => Output::Quiz(agent::quiz(snapshot, cancel)?),
            (Self::Semantic, true) => Output::Semantic(demo::semantic(snapshot)),
            (Self::Semantic, false) => Output::Semantic(agent::semantic(snapshot, cancel)?),
        })
    }
}

enum Output {
    Quiz(Vec<Question>),
    Semantic(Vec<Group>),
}

struct Running {
    source: Arc<Snapshot>,
    cancelled: Arc<AtomicBool>,
    // Dropping the task also stops a pending demo timer.
    _task: Task<()>,
}

impl Running {
    fn accepts(&self, request: &Arc<AtomicBool>, current: &Snapshot) -> bool {
        Arc::ptr_eq(&self.cancelled, request)
            && !request.load(Ordering::Relaxed)
            && self.source.pr.key == current.pr.key
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // A subprocess on the background executor may already be polling.
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

enum Pending {
    Source,
    Agent(Running),
}

#[derive(Default)]
struct Generation {
    pending: Option<Pending>,
    error: Option<String>,
}

#[derive(Default)]
pub(crate) struct StudyUi {
    quiz: Generation,
    semantic: Generation,
    question: usize,
    answer_required: bool,
    quiz_scroll: ScrollHandle,
}

impl StudyUi {
    fn generation(&mut self, kind: Study) -> &mut Generation {
        match kind {
            Study::Quiz => &mut self.quiz,
            Study::Semantic => &mut self.semantic,
        }
    }

    fn scroll_to_question(&self) {
        self.quiz_scroll.set_offset(point(px(0.), px(0.)));
    }

    fn reset_practice(&mut self) {
        self.question = 0;
        self.answer_required = false;
        self.scroll_to_question();
    }
}

impl Workspace {
    fn request_study(&mut self, kind: Study, cx: &mut Context<Self>) {
        let generation = self.study.generation(kind);
        if generation.pending.is_some() {
            return;
        }
        generation.error = None;

        if let Some(review) = &self.review {
            self.start_study(kind, Arc::clone(review.snapshot()), cx);
        } else {
            generation.pending = Some(Pending::Source);
            if !self.loading {
                self.load(cx);
            }
        }
        cx.notify();
    }

    fn cancel_study(&mut self, kind: Study, cx: &mut Context<Self>) {
        self.study.generation(kind).pending = None;
        cx.notify();
    }

    /// Source refresh leaves running jobs pinned to their original diff.
    /// Only an explicit Generate that was waiting for source may start a pass.
    pub(crate) fn study_loaded(&mut self, cx: &mut Context<Self>) {
        let current = self
            .review
            .as_ref()
            .map(|review| Arc::clone(review.snapshot()));

        for kind in [Study::Quiz, Study::Semantic] {
            let generation = self.study.generation(kind);
            if matches!(generation.pending, Some(Pending::Source)) {
                generation.pending = None;
                if let Some(snapshot) = &current {
                    self.start_study(kind, Arc::clone(snapshot), cx);
                }
            }
        }
        cx.notify();
    }

    fn start_study(&mut self, kind: Study, snapshot: Arc<Snapshot>, cx: &mut Context<Self>) {
        if snapshot.pr.key != self.pr.key {
            return;
        }
        let demo_mode = self.demo;
        let background = cx.background_executor().clone();
        let request = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&request);
        let source = Arc::clone(&snapshot);
        let task = cx.spawn(async move |view, cx| {
            if demo_mode {
                background.timer(DEMO_DELAY).await;
            }
            let worker_cancel = Arc::clone(&cancel);
            let result = background
                .spawn(async move {
                    anyhow::ensure!(
                        !worker_cancel.load(Ordering::Relaxed),
                        "generation cancelled"
                    );
                    kind.generate(&source, demo_mode, &worker_cancel)
                })
                .await;
            let _ = view.update(cx, |this, cx| this.finish_study(kind, &cancel, result, cx));
        });
        self.study.generation(kind).pending = Some(Pending::Agent(Running {
            source: snapshot,
            cancelled: request,
            _task: task,
        }));
    }

    fn finish_study(
        &mut self,
        kind: Study,
        request: &Arc<AtomicBool>,
        result: Result<Output>,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = &mut self.review else {
            return;
        };
        let generation = self.study.generation(kind);
        let Some(Pending::Agent(run)) = &generation.pending else {
            return;
        };
        if self.pr.key != run.source.pr.key || !run.accepts(request, review.snapshot()) {
            return;
        }

        // Install results against the diff sent to the agent, even if newer
        // source has loaded. The view then offers a separate manual refresh.
        let source = Arc::clone(&run.source);
        generation.pending = None;
        let result = result.and_then(|output| match output {
            Output::Quiz(questions) => review.set_quiz(source, questions),
            Output::Semantic(groups) => review.set_groups(source, groups),
        });
        match result {
            Ok(()) if matches!(kind, Study::Quiz) => self.study.reset_practice(),
            Ok(()) => self.diff.group = 0,
            Err(error) => generation.error = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    pub(crate) fn render_study(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Palette::current(cx);
        let (kind, generation) = match self.feature {
            Feature::Quiz => (Study::Quiz, &self.study.quiz),
            Feature::Semantic => (Study::Semantic, &self.study.semantic),
            _ => return div().into_any_element(),
        };
        let result = self.review.as_ref().and_then(|review| {
            let current = review.snapshot();
            match kind {
                Study::Quiz => review.quiz().map(|quiz| quiz.is_outdated(current)),
                Study::Semantic => review
                    .semantic()
                    .map(|semantic| semantic.is_outdated(current)),
            }
        });
        let page = div()
            .id("study")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(t.canvas)
            .text_color(t.ink);
        if generation.pending.is_some() || result.is_none() {
            return page
                .child(self.render_generation(kind, generation, result.is_some(), cx))
                .into_any_element();
        }

        let notice = (result == Some(true)).then(|| self.study_outdated(kind, cx));
        let error = generation
            .error
            .as_ref()
            .map(|error| generation_error(kind, error, t));
        let content = match kind {
            Study::Quiz => self.render_quiz(cx),
            Study::Semantic => self.render_diff(window, cx),
        };
        page.children(notice)
            .children(error)
            .child(content)
            .into_any_element()
    }

    fn render_generation(
        &self,
        kind: Study,
        generation: &Generation,
        refreshing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Palette::current(cx);
        let pending = generation.pending.is_some();
        let title = if pending {
            let verb = if refreshing {
                "Refreshing"
            } else {
                "Generating"
            };
            format!("{verb} {}…", kind.name())
        } else {
            kind.title().into()
        };
        let action = if pending {
            let status = if matches!(generation.pending, Some(Pending::Source)) {
                "Loading PR source…"
            } else if self.demo {
                "Demo generation in progress"
            } else {
                "Local harness generation in progress"
            };
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    Progress::new("generation-progress")
                        .w(px(180.))
                        .with_size(px(4.))
                        .color(t.accent)
                        .accessibility_label(title.clone())
                        .loading(true),
                )
                .child(
                    LiveRegion::new("generation-status", status)
                        .mt(px(8.))
                        .mb(px(16.))
                        .text_size(px(11.))
                        .text_color(t.muted),
                )
                .child(
                    study_button("cancel-generation", "Cancel")
                        .on_click(cx.listener(move |this, _, _, cx| this.cancel_study(kind, cx))),
                )
                .when(self.demo, |this| {
                    this.child(
                        div()
                            .mt(px(12.))
                            .text_size(px(9.))
                            .text_color(t.muted)
                            .child("Simulated generation · No harness connected"),
                    )
                })
                .into_any_element()
        } else {
            let verb = if generation.error.is_some() {
                "Retry"
            } else {
                "Generate"
            };
            study_button("generate-study", format!("{verb} {}", kind.name()))
                .primary()
                .on_click(cx.listener(move |this, _, _, cx| this.request_study(kind, cx)))
                .into_any_element()
        };

        div()
            .id("study-generation")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .mx_auto()
                    .pt(px(90.))
                    .pb(px(26.))
                    .px(px(26.))
                    .w(px(440.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .child(study_heading(title, 22.))
                    .child(
                        div()
                            .mt(px(8.))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(t.muted)
                            .child(kind.description(pending)),
                    )
                    .child(div().my(px(24.)).child(kind.mascot().render()))
                    .children(
                        generation
                            .error
                            .as_ref()
                            .map(|error| generation_error(kind, error, t).mb(px(12.))),
                    )
                    .child(action),
            )
            .into_any_element()
    }

    fn study_outdated(&self, kind: Study, cx: &mut Context<Self>) -> Div {
        let t = Palette::current(cx);
        let label = format!("Refresh {}", kind.name());
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .min_h(px(36.))
            .px(px(16.))
            .py(px(4.))
            .border_b_1()
            .border_color(t.border)
            .bg(t.warning_soft)
            .text_color(t.warning)
            .text_size(px(11.))
            .child(LiveRegion::new(
                "study-outdated",
                format!(
                    "New commits · This {} is from an earlier revision.",
                    kind.name()
                ),
            ))
            .child(
                study_button_base("refresh-study", &label)
                    .h(px(26.))
                    .px(px(8.))
                    .text_color(t.warning)
                    .icon(Icon::empty().path(MaterialIcon::Refresh.path()))
                    .child(div().text_size(px(11.)).child(label))
                    .on_click(cx.listener(move |this, _, _, cx| this.request_study(kind, cx))),
            )
    }

    fn render_quiz(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Palette::current(cx);
        let Some(quiz) = self.review.as_ref().and_then(|review| review.quiz()) else {
            return div().into_any_element();
        };
        let index = self.study.question;
        let content = if let Some(question) = quiz.questions().get(index) {
            self.render_question(quiz, question, index, cx)
        } else {
            self.render_score(quiz, cx)
        };
        div()
            .id("quiz-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.study.quiz_scroll)
            .px(px(40.))
            .py(px(36.))
            .text_color(t.ink)
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(730.))
                    .flex()
                    .flex_col()
                    .child(content),
            )
            .into_any_element()
    }

    fn render_question(
        &self,
        quiz: &Quiz,
        question: &Question,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Palette::current(cx);
        let count = quiz.questions().len();
        let answer = quiz.answers()[index];
        let question_label = format!("Question {} of {count}", index + 1);
        let mut choices = RadioGroup::vertical(("quiz-choices", index))
            .gap(px(10.))
            .selected_index(answer.selected)
            .disabled(answer.checked)
            .on_change(cx.listener(move |this, choice, _, cx| {
                if let Some(quiz) = this.review.as_mut().and_then(|review| review.quiz_mut())
                    && quiz.select_answer(index, *choice).is_ok()
                {
                    this.study.answer_required = false;
                    cx.notify();
                }
            }));
        for (i, choice) in question.choices.iter().enumerate() {
            let selected = answer.selected == Some(i);
            choices = choices.child(
                Radio::new(("choice", i))
                    .with_size(px(13.))
                    .label(choice.clone())
                    .tab_stop(!answer.checked)
                    .w_full()
                    .min_h(px(49.))
                    .items_center()
                    .px(px(20.))
                    .py(px(13.))
                    .gap(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if selected { t.accent } else { t.border })
                    .text_size(px(13.))
                    .when(i == 0, |this| {
                        this.debug_selector(|| "quiz-first-choice".into())
                    })
                    .when(selected, |this| this.bg(t.accent_soft))
                    .when(!answer.checked, |this| this.cursor_pointer()),
            );
        }

        let validation = self.study.answer_required.then(|| {
            LiveRegion::new("quiz-validation", "Choose an answer before checking.")
                .assertive()
                .text_size(px(12.))
                .text_color(t.error)
        });
        let feedback = answer.checked.then(|| {
            self.quiz_feedback(
                question,
                answer.selected == Some(question.correct),
                quiz.source(index).expect("rendered question exists"),
                cx,
            )
        });
        let action_label = if !answer.checked {
            "Check answer"
        } else if index + 1 == count {
            "See results"
        } else {
            "Next question"
        };
        let action = study_button("quiz-action", action_label)
            .primary()
            .when(answer.checked, |this| {
                this.child(MaterialIcon::ArrowForward.render(px(14.), t.on_accent))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.study.question != index {
                    return;
                }
                let Some(quiz) = this.review.as_mut().and_then(|review| review.quiz_mut()) else {
                    return;
                };
                if answer.checked {
                    if quiz
                        .answers()
                        .get(index)
                        .is_some_and(|answer| answer.checked)
                    {
                        this.study.question += 1;
                        this.study.scroll_to_question();
                    }
                } else {
                    this.study.answer_required = quiz.check_answer(index).is_err();
                }
                cx.notify();
            }));
        let based_on = if self.demo {
            format!("Based on demo PR #{}", quiz.snapshot().pr.key.number)
        } else {
            format!(
                "Based on {} #{}",
                quiz.snapshot().pr.key.repo,
                quiz.snapshot().pr.key.number
            )
        };

        div()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .child(study_heading("Know what you’re reviewing.", 23.))
                            .child(study_subtitle(
                                "Source-backed explanations. No pressure.",
                                t,
                            )),
                    )
                    .child(
                        div()
                            .rounded(px(5.))
                            .px(px(9.))
                            .py(px(3.))
                            .bg(t.surface)
                            .text_color(t.muted)
                            .text_size(px(11.))
                            .font_weight(FontWeight(550.))
                            .child("Practice"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(5.))
                    .mt(px(24.))
                    .mb(px(24.))
                    .children((0..count).map(|i| {
                        div().flex_1().h(px(3.)).rounded(px(2.)).bg(if i <= index {
                            t.accent
                        } else {
                            t.border
                        })
                    })),
            )
            .child(
                quiz_card(t)
                    .child(
                        LiveRegion::new("quiz-position", question_label.to_uppercase())
                            .text_size(px(10.))
                            .font_weight(FontWeight(650.))
                            .text_color(t.muted),
                    )
                    .child(
                        div()
                            .mt(px(17.))
                            .mb(px(14.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight(550.))
                            .child(question.prompt.clone()),
                    )
                    .child(choices)
                    .children(validation)
                    .children(feedback)
                    .child(
                        div()
                            .mt(px(10.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_color(t.muted).text_size(px(10.)).child(based_on))
                            .child(action),
                    ),
            )
            .into_any_element()
    }

    fn quiz_feedback(
        &self,
        question: &Question,
        correct: bool,
        source: PinnedAnchor,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = Palette::current(cx);
        let title = if correct {
            "That’s right."
        } else {
            "Not quite. Here’s the reasoning."
        };
        let path = &source.snapshot.files[source.anchor.file].path;
        let file = path.rsplit('/').next().unwrap_or(path);
        let line = source
            .lines()
            .and_then(|lines| lines.first())
            .and_then(|line| line.new.or(line.old));
        let citation = line.map_or_else(|| file.to_owned(), |line| format!("{file}:{line}"));

        div()
            .mt(px(16.))
            .rounded(px(4.))
            .p(px(14.))
            .bg(t.accent_soft)
            .text_size(px(12.))
            .line_height(px(20.))
            .child(LiveRegion::new("quiz-feedback", title).font_weight(FontWeight(650.)))
            .child(question.explanation.clone())
            .child(div().font_weight(FontWeight(550.)).child(format!(
                "Correct answer: {}",
                question.choices[question.correct]
            )))
            .child(
                study_button_base("quiz-source", &format!("View source · {citation}"))
                    .text()
                    .px(px(0.))
                    .h(px(24.))
                    .text_color(t.accent)
                    .child(div().text_size(px(12.)).child("View source"))
                    .child(MaterialIcon::NorthEast.render(px(13.), t.accent))
                    .child(div().text_size(px(12.)).child(citation))
                    .tooltip(line.map_or_else(|| path.clone(), |line| format!("{path}:{line}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.jump(Arc::clone(&source.snapshot), source.anchor, cx);
                    })),
            )
    }

    fn render_score(&self, quiz: &Quiz, cx: &mut Context<Self>) -> AnyElement {
        let t = Palette::current(cx);
        let score = quiz.score();
        let summary = format!(
            "{} of {} answers correct. This is practice, not a safety verdict.",
            score.correct, score.total
        );
        div()
            .child(
                div()
                    .mb(px(24.))
                    .child(eyebrow("PRACTICE COMPLETE", t))
                    .child(study_heading("You made time to understand.", 23.))
                    .child(
                        LiveRegion::new("quiz-score", summary)
                            .mt(px(7.))
                            .text_color(t.muted)
                            .text_size(px(12.)),
                    ),
            )
            .child(
                quiz_card(t)
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .text_size(px(13.))
                    .line_height(px(22.))
                    .children(quiz.questions().iter().zip(quiz.answers()).enumerate().map(
                        |(i, (question, answer))| {
                            let correct =
                                answer.checked && answer.selected == Some(question.correct);
                            div()
                                .child(div().font_weight(FontWeight(650.)).child(format!(
                                    "{}. {}",
                                    i + 1,
                                    question.prompt
                                )))
                                .child(
                                    div()
                                        .text_color(if correct { t.success } else { t.error })
                                        .child(if correct { "Correct" } else { "Revisit" }),
                                )
                                .child(question.explanation.clone())
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                study_button("quiz-retry", "Try again").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if let Some(quiz) = this
                                            .review
                                            .as_mut()
                                            .and_then(|review| review.quiz_mut())
                                        {
                                            quiz.reset_answers();
                                        }
                                        this.study.reset_practice();
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                study_button("quiz-back-to-code", "Back to code")
                                    .primary()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_files(None, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn study_button(id: &'static str, label: impl Into<SharedString>) -> Button {
    let label = label.into();
    study_button_base(id, &label).child(div().text_size(px(12.)).child(label))
}

fn study_button_base(id: &'static str, label: &str) -> Button {
    Button::new(id)
        .debug_selector(move || id.into())
        .small()
        .h(px(32.))
        .px(px(12.))
        .rounded(px(4.))
        .font_weight(FontWeight(550.))
        .accessibility_label(label.to_string())
}

fn study_heading(label: impl Into<SharedString>, size: f32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(30.))
        .font_weight(FontWeight(550.))
        .child(label.into())
}

fn study_subtitle(label: &'static str, t: &Palette) -> Div {
    div()
        .mt(px(7.))
        .text_color(t.muted)
        .text_size(px(12.))
        .line_height(px(18.))
        .child(label)
}

fn eyebrow(label: &'static str, t: &Palette) -> Div {
    div()
        .text_size(px(10.))
        .font_weight(FontWeight(650.))
        .text_color(t.muted)
        .child(label)
}

fn quiz_card(t: &Palette) -> Div {
    div()
        .p(px(25.))
        .rounded(px(8.))
        .border_1()
        .border_color(t.border)
        .bg(t.paper)
}

fn generation_error(kind: Study, error: &str, t: &Palette) -> LiveRegion {
    LiveRegion::new(
        "generation-error",
        format!("Couldn’t generate {}. {error}", kind.name()),
    )
    .p(px(12.))
    .text_size(px(12.))
    .text_color(t.error)
    .bg(t.error_soft)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Entity, Modifiers, TestAppContext, VisualTestContext, size};
    use gpui_component::Root;
    use shelldon::model::{Pr, ReviewState};

    fn demo_pr() -> Pr {
        demo::library()
            .into_iter()
            .find(|pr| pr.key.number == 248)
            .expect("review demo PR")
    }

    fn open_workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, VisualTestContext) {
        cx.update(gpui_component::init);
        let mut workspace = None;
        let window = cx.open_window(size(px(1440.), px(960.)), |window, cx| {
            let child = cx.new(|cx| Workspace::new(demo_pr(), true, window, cx));
            workspace = Some(child.clone());
            Root::new(child, window, cx)
        });
        (
            workspace.expect("workspace"),
            VisualTestContext::from_window(*window, cx),
        )
    }

    fn elapse(cx: &mut VisualTestContext, duration: Duration) {
        cx.run_until_parked();
        cx.executor().advance_clock(duration);
        cx.run_until_parked();
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn manual_demo_jobs_wait_for_source_and_cancel_independently(cx: &mut TestAppContext) {
        let (workspace, mut cx) = open_workspace(cx);
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                view.feature = Feature::Quiz;
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = workspace.read(cx);
            assert!(!view.loading && view.review.is_none());
            assert!(view.study.quiz.pending.is_none());
        });

        click(&mut cx, "generate-study");
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                view.request_study(Study::Semantic, cx);
                assert!(view.loading);
                assert!(matches!(view.study.quiz.pending, Some(Pending::Source)));
                assert!(matches!(view.study.semantic.pending, Some(Pending::Source)));
                view.cancel_study(Study::Quiz, cx);
                view.feature = Feature::Overview;
            });
        });
        elapse(&mut cx, Duration::from_millis(1400));
        cx.read(|cx| {
            let view = workspace.read(cx);
            assert!(!view.loading && view.review.is_some());
            assert!(view.study.quiz.pending.is_none());
            assert!(matches!(
                view.study.semantic.pending,
                Some(Pending::Agent(_))
            ));
        });

        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                view.feature = Feature::Quiz;
                cx.notify();
            });
        });
        click(&mut cx, "generate-study");
        let cancelled = cx.read(|cx| {
            let Some(Pending::Agent(run)) = &workspace.read(cx).study.quiz.pending else {
                panic!("expected a running quiz");
            };
            Arc::clone(&run.cancelled)
        });
        let just_started = Duration::from_millis(400);
        elapse(&mut cx, just_started);
        click(&mut cx, "cancel-generation");
        assert!(cancelled.load(Ordering::Relaxed));
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                view.feature = Feature::Overview;
                cx.notify();
            });
        });
        elapse(&mut cx, DEMO_DELAY - just_started);
        cx.read(|cx| {
            let view = workspace.read(cx);
            let review = view.review.as_ref().unwrap();
            assert_eq!(view.feature, Feature::Overview);
            assert!(review.quiz().is_none());
            assert_eq!(review.semantic().unwrap().groups().len(), 3);
        });
    }

    #[gpui::test]
    fn generation_completed_after_source_refresh_is_shown_as_outdated(cx: &mut TestAppContext) {
        let (workspace, mut cx) = open_workspace(cx);
        let pr = demo_pr();
        let old = Arc::new(demo::source(&pr, false));
        let current = Arc::new(demo::source(&pr, true));
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                view.review = Some(ReviewState::new(Arc::clone(&old)));
                view.request_study(Study::Quiz, cx);
                view.request_study(Study::Semantic, cx);
            });
        });

        let elapsed = Duration::from_millis(400);
        elapse(&mut cx, elapsed);
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                view.pr = current.pr.clone();
                view.review
                    .as_mut()
                    .unwrap()
                    .refresh(Arc::clone(&current))
                    .unwrap();
                view.study_loaded(cx);
            });
        });
        elapse(&mut cx, DEMO_DELAY - elapsed);

        cx.read(|cx| {
            let view = workspace.read(cx);
            let review = view.review.as_ref().unwrap();
            let quiz = review
                .quiz()
                .expect("Quiz completes on the original revision");
            let semantic = review
                .semantic()
                .expect("Semantic review completes on the original revision");
            assert!(Arc::ptr_eq(review.snapshot(), &current));
            assert!(Arc::ptr_eq(quiz.snapshot(), &old));
            assert!(Arc::ptr_eq(semantic.snapshot(), &old));
            assert!(quiz.is_outdated(&current) && semantic.is_outdated(&current));
            assert!(view.study.quiz.pending.is_none() && view.study.semantic.pending.is_none());
        });

        cx.simulate_accessibility_activation();
        for (feature, kind) in [
            (Feature::Quiz, Study::Quiz),
            (Feature::Semantic, Study::Semantic),
        ] {
            cx.update(|_, cx| {
                workspace.update(cx, |view, cx| {
                    view.feature = feature;
                    cx.notify();
                });
            });
            let tree = cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let tree = window.debug_a11y_tree_json().unwrap();
                serde_json::from_str::<serde_json::Value>(&tree).unwrap()
            });
            let nodes = tree["nodes"].as_object().unwrap();
            let has_label = |label: &str| {
                nodes
                    .values()
                    .any(|node| node["aria"]["label"].as_str() == Some(label))
            };
            assert!(has_label(&format!(
                "New commits · This {} is from an earlier revision.",
                kind.name()
            )));
            assert!(has_label(&format!("Refresh {}", kind.name())));
        }
    }

    #[gpui::test]
    fn cancelled_and_failed_refreshes_preserve_quiz_until_success(cx: &mut TestAppContext) {
        let (workspace, mut cx) = open_workspace(cx);
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                let pr = demo_pr();
                let old = Arc::new(demo::source(&pr, false));
                let mut review = ReviewState::new(Arc::clone(&old));
                let questions = demo::quiz(&old);
                let correct = questions[0].correct;
                review.set_quiz(Arc::clone(&old), questions).unwrap();
                let quiz = review.quiz_mut().unwrap();
                quiz.select_answer(0, correct).unwrap();
                assert!(quiz.check_answer(0).unwrap());
                view.study.question = 1;
                view.review = Some(review);
                let current = Arc::new(demo::source(&pr, true));
                view.review
                    .as_mut()
                    .unwrap()
                    .refresh(Arc::clone(&current))
                    .unwrap();
                view.study_loaded(cx);
                assert!(view.study.quiz.pending.is_none());

                view.request_study(Study::Quiz, cx);
                let Some(Pending::Agent(run)) = &view.study.quiz.pending else {
                    panic!("expected a running refresh");
                };
                let cancelled = Arc::clone(&run.cancelled);
                view.cancel_study(Study::Quiz, cx);
                assert!(cancelled.load(Ordering::Relaxed));
                let quiz = view.review.as_ref().unwrap().quiz().unwrap();
                assert!(Arc::ptr_eq(quiz.snapshot(), &old));
                assert_eq!(quiz.score().correct, 1);
                assert_eq!(view.study.question, 1);

                view.request_study(Study::Quiz, cx);
                let Some(Pending::Agent(run)) = &view.study.quiz.pending else {
                    panic!("expected a running refresh");
                };
                let refresh = Arc::clone(&run.cancelled);
                view.finish_study(
                    Study::Quiz,
                    &cancelled,
                    Ok(Output::Quiz(demo::quiz(&current))),
                    cx,
                );
                assert!(
                    view.study.quiz.pending.is_some(),
                    "wrong operation must not clear the pending refresh"
                );
                // Invalid output must not erase outdated questions or practice position.
                view.finish_study(Study::Quiz, &refresh, Ok(Output::Quiz(Vec::new())), cx);
                assert!(view.study.quiz.error.is_some());
                let quiz = view.review.as_ref().unwrap().quiz().unwrap();
                assert!(quiz.is_outdated(&current));
                assert_eq!(quiz.score().correct, 1);
                assert_eq!(view.study.question, 1);

                view.request_study(Study::Quiz, cx);
                let Some(Pending::Agent(run)) = &view.study.quiz.pending else {
                    panic!("expected a running retry");
                };
                let retry = Arc::clone(&run.cancelled);
                let mut questions = demo::quiz(&current);
                questions.truncate(1);
                view.finish_study(Study::Quiz, &retry, Ok(Output::Quiz(questions)), cx);
                let quiz = view.review.as_ref().unwrap().quiz().unwrap();
                assert!(!quiz.is_outdated(&current));
                assert_eq!(quiz.score().total, 1);
                assert_eq!(quiz.score().answered, 0);
                assert_eq!(view.study.question, 0);
                assert!(view.study.quiz.error.is_none());
            });
        });
    }

    #[gpui::test]
    fn single_question_quiz_validates_checks_shows_results_and_restarts(cx: &mut TestAppContext) {
        let (workspace, mut cx) = open_workspace(cx);
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                let snapshot = Arc::new(demo::source(&demo_pr(), false));
                let mut review = ReviewState::new(Arc::clone(&snapshot));
                let mut questions = demo::quiz(&snapshot);
                questions.truncate(1);
                questions[0].correct = 0;
                review.set_quiz(snapshot, questions).unwrap();
                review.refresh(demo::source(&demo_pr(), true)).unwrap();
                view.review = Some(review);
                view.feature = Feature::Quiz;
                cx.notify();
            });
        });

        click(&mut cx, "quiz-action");
        cx.read(|cx| {
            let view = workspace.read(cx);
            assert!(view.study.answer_required);
            assert_eq!(view.study.question, 0);
        });

        click(&mut cx, "quiz-first-choice");
        click(&mut cx, "quiz-action");
        cx.read(|cx| {
            let view = workspace.read(cx);
            assert!(!view.study.answer_required);
            let quiz = view.review.as_ref().unwrap().quiz().unwrap();
            assert_eq!(quiz.score().correct, 1);
        });

        click(&mut cx, "quiz-source");
        cx.update(|_, cx| {
            workspace.update(cx, |view, cx| {
                assert_eq!(view.feature, Feature::Files);
                let earlier = view.historical.as_ref().expect("pinned earlier source");
                let quiz = view.review.as_ref().unwrap().quiz().unwrap();
                assert!(Arc::ptr_eq(earlier, quiz.snapshot()));
                view.feature = Feature::Quiz;
                cx.notify();
            });
        });
        click(&mut cx, "quiz-action");
        cx.read(|cx| assert_eq!(workspace.read(cx).study.question, 1));
        click(&mut cx, "quiz-retry");
        cx.read(|cx| {
            let view = workspace.read(cx);
            let quiz = view.review.as_ref().unwrap().quiz().unwrap();
            assert_eq!(quiz.score().answered, 0);
            assert_eq!(quiz.score().total, 1);
            assert_eq!(view.study.question, 0);
            assert!(view.study.quiz.pending.is_none());
        });
    }
}
