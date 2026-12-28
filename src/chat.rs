use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{
    AnyElement, AppContext as _, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    PromptLevel, ScrollHandle, SharedString, Subscription, Transformation, Window, div, prelude::*,
    px, radians, relative,
};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{InputEvent, Textarea, TextareaState},
    searchable_list::SearchableListItem,
    select::{Select, SelectEvent, SelectState},
    tooltip::Tooltip,
};
use shelldon::{agent, demo, model::*};

use crate::{
    theme::{MONO_FONT, MaterialIcon, Palette},
    workspace::{Feature, Workspace},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Target {
    Initial,
    Reply(ConversationId),
}

enum InlineAction {
    Ask(PinnedAnchor),
    Show { index: ConversationId, jump: bool },
    Close,
}

struct Pending {
    target: Target,
    cancelled: Arc<AtomicBool>,
}

impl Pending {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel();
    }
}

enum Outgoing {
    Question(InitialDraft),
    Reply {
        index: ConversationId,
        source: PinnedAnchor,
        text: String,
    },
}

impl Outgoing {
    fn target(&self) -> Target {
        match self {
            Self::Question(_) => Target::Initial,
            Self::Reply { index, .. } => Target::Reply(*index),
        }
    }

    fn source(&self) -> &PinnedAnchor {
        match self {
            Self::Question(draft) => &draft.source,
            Self::Reply { source, .. } => source,
        }
    }

    fn text(&self) -> &str {
        match self {
            Self::Question(draft) => &draft.text,
            Self::Reply { text, .. } => text,
        }
    }
}

#[derive(Clone)]
struct Choice {
    index: ConversationId,
    title: SharedString,
}

impl SearchableListItem for Choice {
    type Value = ConversationId;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &ConversationId {
        &self.index
    }
}

struct ReplyInputs {
    inline: Entity<TextareaState>,
    panel: Entity<TextareaState>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

pub(crate) struct ChatUi {
    pub(crate) collapsed: bool,
    inline: Option<Target>,
    selected: Option<ConversationId>,
    initial: Entity<TextareaState>,
    replies: HashMap<ConversationId, ReplyInputs>,
    history: Entity<SelectState<Vec<Choice>>>,
    toggle_focus: FocusHandle,
    inline_send_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    confirming: bool,
    errors: HashMap<Target, String>,
    pending: Option<Pending>,
    session: Option<String>,
    _subscriptions: [Subscription; 2],
}

impl ChatUi {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let initial =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("Ask about this code…"));
        let history = cx.new(|cx| SelectState::new(Vec::<Choice>::new(), None, window, cx));
        let on_initial =
            cx.subscribe_in(&initial, window, |this, input, event, _, cx| match event {
                InputEvent::Change => {
                    if let Some(review) = &mut this.review
                        && review
                            .set_initial_draft(input.read(cx).value().to_string())
                            .is_ok()
                    {
                        this.chat.errors.remove(&Target::Initial);
                        cx.notify();
                    }
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
                InputEvent::PressEnter { .. } => {}
            });
        let on_history = cx.subscribe_in(&history, window, |this, _, event, window, cx| {
            if let SelectEvent::Confirm(Some(index)) = event {
                this.select_conversation(*index, window, cx);
            }
        });
        Self {
            collapsed: true,
            inline: None,
            selected: None,
            initial,
            replies: HashMap::new(),
            history,
            toggle_focus: cx.focus_handle(),
            inline_send_focus: cx.focus_handle(),
            return_focus: None,
            confirming: false,
            errors: HashMap::new(),
            pending: None,
            session: None,
            _subscriptions: [on_initial, on_history],
        }
    }

    pub(crate) fn width(&self, feature: Feature) -> f32 {
        if self.collapsed {
            40.
        } else if matches!(feature, Feature::Semantic) {
            320.
        } else {
            350.
        }
    }

    fn is_sending(&self, target: Target) -> bool {
        self.pending_for(target).is_some()
    }

    fn pending_for(&self, target: Target) -> Option<&Pending> {
        self.pending.as_ref().filter(|job| job.target == target)
    }

    fn inputs(&self, target: Target) -> impl Iterator<Item = &Entity<TextareaState>> {
        match target {
            Target::Initial => [Some(&self.initial), None],
            Target::Reply(index) => self.replies.get(&index).map_or([None, None], |inputs| {
                [Some(&inputs.inline), Some(&inputs.panel)]
            }),
        }
        .into_iter()
        .flatten()
    }

    fn set_readonly(&self, target: Target, readonly: bool, cx: &mut Context<Workspace>) {
        for input in self.inputs(target) {
            input.update(cx, |input, cx| input.set_readonly(readonly, cx));
        }
    }

    fn focused_inline(&self, window: &Window, cx: &Context<Workspace>) -> Option<Target> {
        let target = self.inline?;
        let input = match target {
            Target::Initial => &self.initial,
            Target::Reply(index) => &self.replies.get(&index)?.inline,
        };
        let editor = input.read(cx).focus_handle(cx);
        [&editor, &self.inline_send_focus]
            .into_iter()
            .any(|focus| focus.is_focused(window) && focus.is_rendered(window))
            .then_some(target)
    }
}

impl Workspace {
    pub(crate) fn inline_thread(&self) -> Option<ConversationId> {
        match self.chat.inline {
            Some(Target::Reply(index)) => Some(index),
            _ => None,
        }
    }

    pub(crate) fn inline_anchor(&self) -> Option<(Arc<Snapshot>, Anchor)> {
        let review = self.review.as_ref()?;
        let source = match self.chat.inline? {
            Target::Initial => &review.initial_draft()?.source,
            Target::Reply(index) => &review.conversation(index)?.source,
        };
        Some((source.snapshot.clone(), source.anchor))
    }

    pub(crate) fn ask_range(
        &mut self,
        snapshot: Arc<Snapshot>,
        anchor: Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if snapshot.pr.key == self.pr.key
            && let Ok(source) = PinnedAnchor::new(snapshot, anchor)
        {
            self.change_inline(InlineAction::Ask(source), window, cx);
        }
    }

    pub(crate) fn show_thread(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_inline(InlineAction::Show { index, jump: false }, window, cx);
    }

    fn change_inline(&mut self, action: InlineAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.confirming {
            return;
        }
        let draft = self.review.as_ref().and_then(ReviewState::initial_draft);
        let keep_draft = matches!((&action, draft), (InlineAction::Ask(source), Some(draft))
            if same_source(source, &draft.source));
        if !keep_draft
            && draft.is_some_and(|draft| {
                !draft.text.is_empty() || self.chat.initial.read(cx).is_composing()
            })
        {
            self.chat.confirming = true;
            let previous_focus = window.focused(cx);
            let answer = window.prompt(
                PromptLevel::Warning,
                "Discard this question?",
                Some("Your unsent question will be lost."),
                &["Keep editing", "Discard"],
                cx,
            );
            cx.spawn_in(window, async move |view, cx| {
                let discard = matches!(answer.await, Ok(1));
                let _ = cx.update(|window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.chat.confirming = false;
                        if discard {
                            this.apply_inline(action, false, window, cx);
                        } else if let Some(focus) = previous_focus {
                            focus.focus(window, cx);
                        }
                    });
                });
            })
            .detach();
            return;
        }
        self.apply_inline(action, keep_draft, window, cx);
    }

    fn apply_inline(
        &mut self,
        action: InlineAction,
        keep_draft: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = &mut self.review else {
            return;
        };
        if !keep_draft {
            if let Some(job) = self.chat.pending_for(Target::Initial) {
                job.cancel();
            }
            review.discard_initial_draft();
            self.chat.errors.remove(&Target::Initial);
            self.chat
                .initial
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.chat.inline.is_none() && !matches!(action, InlineAction::Close) {
            self.chat.return_focus = window.focused(cx);
        }
        match action {
            InlineAction::Ask(source) => {
                if review.begin_draft(source).is_ok() {
                    self.chat.inline = Some(Target::Initial);
                    self.reveal_inline(cx);
                    focus_input(&self.chat.initial, window, cx);
                }
            }
            InlineAction::Show { index, jump } => {
                if let Some(conversation) = review.conversation(index) {
                    let source = conversation.source.clone();
                    self.chat.inline = Some(Target::Reply(index));
                    self.select_conversation(index, window, cx);
                    if jump
                        || self
                            .displayed_chat_snapshot()
                            .is_none_or(|snapshot| !source.snapshot.same_revision(snapshot))
                    {
                        self.jump(source.snapshot, source.anchor, cx);
                    } else if self.feature == Feature::Files {
                        self.reveal(source.anchor, cx);
                    }
                    self.reveal_inline(cx);
                    if let Some(inputs) = self.chat.replies.get(&index) {
                        focus_input(&inputs.inline, window, cx);
                    }
                }
            }
            InlineAction::Close => {
                self.chat.inline = None;
                if let Some(focus) = self.chat.return_focus.take() {
                    focus.focus(window, cx);
                }
            }
        }
        cx.notify();
    }

    fn ensure_reply_inputs(
        &mut self,
        index: ConversationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chat.replies.contains_key(&index) {
            return;
        }
        let Some(thread) = self.review.as_ref().and_then(|r| r.conversation(index)) else {
            return;
        };
        let make_input = |window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = TextareaState::new(window, cx).placeholder("Ask a follow-up…");
                state.set_value(thread.draft.clone(), window, cx);
                state
            })
        };
        let inline = make_input(window, cx);
        let panel = make_input(window, cx);
        let subscribe =
            |input: &Entity<TextareaState>, peer: Entity<TextareaState>, cx: &mut Context<Self>| {
                cx.subscribe_in(
                    input,
                    window,
                    move |this, input, event, window, cx| match event {
                        InputEvent::Change => {
                            if let Some(review) = &mut this.review {
                                let value = input.read(cx).value().to_string();
                                if review.set_reply_draft(index, value.clone()).is_ok() {
                                    this.chat.errors.remove(&Target::Reply(index));
                                    sync_input(&peer, &value, window, cx);
                                    cx.notify();
                                }
                            }
                        }
                        InputEvent::Focus | InputEvent::Blur => cx.notify(),
                        InputEvent::PressEnter { .. } => {}
                    },
                )
            };
        let subscriptions = [
            subscribe(&inline, panel.clone(), cx),
            subscribe(&panel, inline.clone(), cx),
        ];
        self.chat.replies.insert(
            index,
            ReplyInputs {
                inline,
                panel,
                scroll: ScrollHandle::new(),
                _subscriptions: subscriptions,
            },
        );
    }

    fn select_conversation(
        &mut self,
        index: ConversationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .review
            .as_ref()
            .and_then(|r| r.conversation(index))
            .is_none()
        {
            return;
        }
        self.ensure_reply_inputs(index, window, cx);
        self.chat.selected = Some(index);
        self.chat.history.update(cx, |picker, cx| {
            if picker.selected_value() != Some(&index) {
                picker.set_selected_value(&index, window, cx);
            }
        });
        cx.notify();
    }

    fn update_history(&self, window: &mut Window, cx: &mut Context<Self>) {
        let choices = self
            .review
            .iter()
            .flat_map(|review| review.conversations().iter().enumerate())
            .map(|(index, thread)| Choice {
                index,
                title: thread.messages[0]
                    .text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .into(),
            })
            .collect();
        self.chat
            .history
            .update(cx, |picker, cx| picker.set_items(choices, window, cx));
    }

    fn open_conversation_panel(
        &mut self,
        index: ConversationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chat.collapsed = false;
        self.select_conversation(index, window, cx);
        if let Some(inputs) = self.chat.replies.get(&index) {
            focus_input(&inputs.panel, window, cx);
        }
        cx.notify();
    }

    fn toggle_conversation_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.collapsed = !self.chat.collapsed;
        self.chat.toggle_focus.focus(window, cx);
        cx.notify();
    }

    fn send(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        // One operation at a time: replies from different threads still use
        // the same PR-local harness session.
        if self.chat.pending.is_some() {
            return;
        }
        let composing = self
            .chat
            .inputs(target)
            .find(|input| input.read(cx).is_composing())
            .cloned();
        if let Some(input) = composing {
            self.chat
                .errors
                .insert(target, "Finish composing your text before sending.".into());
            focus_input(&input, window, cx);
            cx.notify();
            return;
        }
        let Some(review) = &self.review else {
            return;
        };
        let (outgoing, mut messages) = match target {
            Target::Initial => {
                let Some(draft) = review.initial_draft() else {
                    return;
                };
                (Outgoing::Question(draft.clone()), Vec::new())
            }
            Target::Reply(index) => {
                let Some(thread) = review.conversation(index) else {
                    return;
                };
                (
                    Outgoing::Reply {
                        index,
                        source: thread.source.clone(),
                        text: thread.draft.clone(),
                    },
                    thread.messages.clone(),
                )
            }
        };
        let text = outgoing.text().trim();
        if text.is_empty() {
            self.chat.errors.insert(
                target,
                match target {
                    Target::Initial => "Enter a question.",
                    Target::Reply(_) => "Enter a follow-up.",
                }
                .into(),
            );
            cx.notify();
            return;
        }
        messages.push(Message {
            user: true,
            text: text.to_owned(),
        });
        self.chat.errors.remove(&target);
        let source = outgoing.source().clone();
        let session = self.chat.session.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.chat.pending = Some(Pending {
            target,
            cancelled: cancelled.clone(),
        });
        // Make the draft non-editable immediately, not only after the next
        // draw. IME preedit does not emit Change until it is committed.
        self.chat.set_readonly(target, true, cx);
        let stop = cancelled.clone();
        let is_demo = self.demo;
        let job = cx.background_spawn(async move {
            if is_demo {
                Ok((
                    demo::reply(&source.snapshot, source.anchor, &messages),
                    None,
                ))
            } else {
                agent::ask(
                    &source.snapshot,
                    source.anchor,
                    &messages,
                    session.as_deref(),
                    &stop,
                )
                .map(|(reply, session)| (reply, Some(session)))
            }
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = cx.update(|window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.finish_send(target, &cancelled, outgoing, result, window, cx);
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_send(
        &mut self,
        target: Target,
        cancelled: &Arc<AtomicBool>,
        outgoing: Outgoing,
        result: anyhow::Result<(String, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .chat
            .pending_for(target)
            .is_some_and(|job| Arc::ptr_eq(&job.cancelled, cancelled))
        {
            return;
        }
        let was_cancelled = cancelled.load(Ordering::Acquire);
        self.chat.pending.take();
        if !was_cancelled && outgoing.source().snapshot.pr.key == self.pr.key {
            match result.and_then(|(reply, session)| {
                self.save_exchange(outgoing, reply, window, cx)?;
                Ok(session)
            }) {
                Ok(Some(session)) => self.chat.session = Some(session),
                Ok(None) => {}
                Err(error) => {
                    self.chat
                        .errors
                        .insert(target, format!("Could not send: {error:#}"));
                }
            }
        }
        self.chat.set_readonly(target, false, cx);
        cx.notify();
    }

    fn save_exchange(
        &mut self,
        outgoing: Outgoing,
        reply: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        // Only follow the answer if this conversation's inline controls still
        // own focus on the displayed source. The user may be in another view.
        let reveal_inline = self.chat.focused_inline(window, cx) == Some(outgoing.target())
            && self
                .displayed_chat_snapshot()
                .is_some_and(|source| source.same_revision(&outgoing.source().snapshot));
        let review = self
            .review
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("review source unavailable"))?;
        match outgoing {
            Outgoing::Question(draft) => {
                let index = review.submit_question(&draft, reply)?;
                let draft_sent = review.initial_draft().is_none();
                self.update_history(window, cx);
                if self.chat.selected.is_none() || self.chat.collapsed {
                    self.select_conversation(index, window, cx);
                }
                if draft_sent {
                    self.chat
                        .initial
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    if self.chat.inline == Some(Target::Initial) {
                        self.chat.inline = Some(Target::Reply(index));
                        self.ensure_reply_inputs(index, window, cx);
                        if reveal_inline {
                            self.reveal_inline(cx);
                            if let Some(inputs) = self.chat.replies.get(&index) {
                                focus_input(&inputs.inline, window, cx);
                            }
                        }
                    }
                }
            }
            Outgoing::Reply { index, text, .. } => {
                review.submit_reply(index, &text, reply)?;
                if let (Some(inputs), Some(thread)) =
                    (self.chat.replies.get(&index), review.conversation(index))
                {
                    sync_input(&inputs.inline, &thread.draft, window, cx);
                    sync_input(&inputs.panel, &thread.draft, window, cx);
                    inputs.scroll.scroll_to_bottom();
                }
                if reveal_inline {
                    self.reveal_inline(cx);
                }
            }
        }
        Ok(())
    }

    fn displayed_chat_snapshot(&self) -> Option<&Snapshot> {
        let review = self.review.as_ref()?;
        match self.feature {
            Feature::Files => Some(self.historical.as_ref().unwrap_or(review.snapshot())),
            Feature::Semantic => Some(
                review
                    .semantic()
                    .map_or(review.snapshot(), |result| result.snapshot()),
            ),
            _ => None,
        }
    }

    /// Recheck the displayed revision at click time; row indexes in a rendered
    /// callback can outlive a source refresh or a switch to read-only source.
    pub(crate) fn editable_review(
        &mut self,
        snapshot: &Snapshot,
        marking: bool,
    ) -> Option<&mut ReviewState> {
        if (marking && self.loading)
            || (self.feature == Feature::Files && self.historical.is_some())
        {
            return None;
        }
        if !self.displayed_chat_snapshot()?.same_revision(snapshot) {
            return None;
        }
        self.review
            .as_mut()
            .filter(|review| review.snapshot().same_revision(snapshot))
    }

    pub(crate) fn render_inline(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((snapshot, anchor)) = self.inline_anchor() else {
            return div().into_any_element();
        };
        let target = self.chat.inline.unwrap_or(Target::Initial);
        let p = Palette::current(cx);
        let editable = self.editable_review(&snapshot, true);
        let can_mark = editable.is_some();
        let marked = editable.is_some_and(|review| review.is_understood(anchor));
        let count = anchor.end - anchor.start + 1;
        let noun = if count == 1 { "line" } else { "lines" };
        let mark_label = if marked {
            format!("Unmark {count} {noun}")
        } else {
            format!("Mark {count} {noun} understood")
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(match target {
                Target::Initial => "Ask about this code",
                Target::Reply(_) => "Inline conversation",
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Button::new("chat-mark")
                            .ghost()
                            .small()
                            .disabled(!can_mark)
                            .label(mark_label)
                            .child(
                                if marked {
                                    MaterialIcon::CheckCircle
                                } else {
                                    MaterialIcon::Circle
                                }
                                .render(px(13.), if marked { p.accent } else { p.muted }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(review) = this.editable_review(&snapshot, true)
                                    && review.toggle_understood(anchor).is_ok()
                                {
                                    this.diff.invalidate();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("chat-close-inline")
                            .ghost()
                            .small()
                            .tooltip("Close inline")
                            .accessibility_label("Close inline")
                            .child(MaterialIcon::Close.render(px(15.), p.ink))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.change_inline(InlineAction::Close, window, cx);
                            })),
                    ),
            );
        let source = match target {
            Target::Initial => self
                .review
                .as_ref()
                .and_then(|r| r.initial_draft())
                .map(|d| &d.source),
            Target::Reply(index) => self
                .review
                .as_ref()
                .and_then(|r| r.conversation(index))
                .map(|c| &c.source),
        };
        let Some(source) = source.cloned() else {
            return div().into_any_element();
        };
        let mut card = div()
            .w(relative(0.5))
            .min_w(px(360.))
            .ml(px(104.))
            .mr(px(18.))
            .flex_shrink(1.)
            .flex()
            .flex_col()
            .gap(px(12.))
            .bg(p.paper)
            .rounded(px(6.))
            .border_1()
            .border_color(p.accent)
            .shadow_md()
            .p(px(12.))
            .child(header)
            .child(self.render_source(&source, None, cx));

        let (input, label) = match target {
            Target::Initial => (self.chat.initial.clone(), "Ask question"),
            Target::Reply(index) => {
                self.ensure_reply_inputs(index, window, cx);
                let Some(inputs) = self.chat.replies.get(&index) else {
                    return div().into_any_element();
                };
                if let Some(thread) = self.review.as_ref().and_then(|r| r.conversation(index)) {
                    card = card.child(render_messages(&thread.messages, self.demo, false, p));
                }
                (inputs.inline.clone(), "Reply")
            }
        };
        let mut actions = div().flex().items_center().justify_between().gap(px(8.));
        if let Target::Reply(index) = target {
            actions = actions.child(
                Button::new("chat-open-panel")
                    .outline()
                    .label("Open in panel")
                    .child(MaterialIcon::NorthEast.render(px(14.), p.ink))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_conversation_panel(index, window, cx);
                    })),
            );
        } else {
            actions = actions.child(div());
        }
        let mut right = div().flex().items_center().gap(px(8.));
        if target == Target::Initial && !self.chat.is_sending(target) {
            right = right.child(
                Button::new("chat-cancel-initial")
                    .outline()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.change_inline(InlineAction::Close, window, cx);
                    })),
            );
        }
        if self.chat.is_sending(target) {
            right = right.child(self.render_stop(target, "chat-stop-inline", cx));
        }
        card = card
            .child(composer(
                &input,
                target == Target::Initial,
                false,
                window,
                cx,
            ))
            .children(self.render_chat_error(target, cx))
            .child(actions.child(right.child(self.render_send(
                "chat-send-inline",
                label,
                target,
                true,
                cx,
            ))));
        if self.demo {
            card = card.child(demo_note(false, p));
        }
        div()
            .id("chat-inline")
            .w_full()
            .py(px(12.))
            .flex()
            .items_start()
            .bg(p.paper)
            .text_color(p.ink)
            .text_size(px(12.))
            .child(card)
            .into_any_element()
    }

    pub(crate) fn render_chat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::current(cx);
        let count = self.review.as_ref().map_or(0, |r| r.conversations().len());
        let panel = div()
            .id("chat-panel")
            .w(px(self.chat.width(self.feature)))
            .h_full()
            .min_h_0()
            .flex_none()
            .flex()
            .flex_col()
            .bg(p.canvas)
            .text_color(p.ink)
            .text_size(px(12.))
            .border_l_1()
            .border_color(p.border);
        let toggle_label = if self.chat.collapsed {
            "Expand Conversations"
        } else {
            "Collapse Conversations"
        };
        let toggle = Button::new("chat-panel-toggle")
            .ghost()
            .small()
            .track_focus(&self.chat.toggle_focus)
            .tooltip(toggle_label)
            .accessibility_label(toggle_label)
            .aria_expanded(!self.chat.collapsed)
            .child(
                MaterialIcon::KeyboardArrowDown
                    .render(px(16.), p.muted)
                    .with_transformation(Transformation::rotate(radians(if self.chat.collapsed {
                        std::f32::consts::FRAC_PI_2
                    } else {
                        -std::f32::consts::FRAC_PI_2
                    }))),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_conversation_panel(window, cx);
            }));
        if self.chat.collapsed {
            return panel
                .items_center()
                .pt(px(12.))
                .gap(px(16.))
                .child(toggle)
                .child(MaterialIcon::Forum.render(px(15.), p.ink))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(p.muted)
                        .child(count.to_string()),
                )
                .into_any_element();
        }

        let mut header = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(9.))
            .p(px(12.))
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Conversations"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.muted)
                                    .child(count.to_string()),
                            ),
                    )
                    .child(toggle),
            );
        if count > 0 {
            header = header.child(
                Select::new(&self.chat.history)
                    .w_full()
                    .accessibility_label("Conversation history"),
            );
        }
        if let Some(draft) = self.review.as_ref().and_then(ReviewState::initial_draft)
            && !draft.text.is_empty()
        {
            let source = draft.source.clone();
            header = header.child(
                Button::new("chat-resume-draft")
                    .ghost()
                    .small()
                    .label("Show question draft")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.jump(source.snapshot.clone(), source.anchor, cx);
                        this.ask_range(source.snapshot.clone(), source.anchor, window, cx);
                    })),
            );
        }
        let panel = panel.child(header);
        let Some(index) = self.chat.selected else {
            return panel
                .child(
                    div()
                        .p(px(16.))
                        .text_color(p.muted)
                        .child("Select lines in the diff to start a conversation."),
                )
                .into_any_element();
        };
        self.ensure_reply_inputs(index, window, cx);
        let (Some(thread), Some(inputs)) = (
            self.review.as_ref().and_then(|r| r.conversation(index)),
            self.chat.replies.get(&index),
        ) else {
            return panel.into_any_element();
        };
        let target = Target::Reply(index);
        let input = inputs.panel.clone();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let messages = div()
            .id(("chat-panel-messages", index))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&inputs.scroll)
            .p(px(16.))
            .child(self.render_source(&thread.source, Some(index), cx))
            .child(render_messages(&thread.messages, self.demo, true, p));
        let mut controls = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .text_color(p.muted)
                    .text_size(px(10.))
                    .child(if self.demo {
                        "Local harness · Demo"
                    } else {
                        "Local harness"
                    }),
            );
        if self.chat.is_sending(target) {
            controls = controls.child(self.render_stop(target, "chat-stop-panel", cx));
        }
        let footer = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_t_1()
            .border_color(p.border)
            .p(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if focused { p.accent } else { p.border_strong })
                    .bg(p.paper)
                    .when(focused, |el| el.shadow(focus_ring(p)))
                    .child(composer(&input, false, true, window, cx))
                    .child(controls.p(px(10.)).child(self.render_send(
                        "chat-send-panel",
                        "Send",
                        target,
                        false,
                        cx,
                    ))),
            )
            .children(self.render_chat_error(target, cx))
            .when(self.demo, |el| el.child(demo_note(true, p)));
        panel.child(messages).child(footer).into_any_element()
    }

    fn render_source(
        &self,
        source: &PinnedAnchor,
        panel: Option<ConversationId>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = Palette::current(cx);
        let (label, full) = source_labels(source);
        let outdated = self
            .review
            .as_ref()
            .is_some_and(|r| source.is_outdated(r.snapshot()));
        let mut row = div().flex().items_center().flex_wrap().gap(px(6.));
        if let Some(index) = panel {
            let source = source.clone();
            row = row
                .child(
                    Button::new("chat-source-link")
                        .ghost()
                        .small()
                        .compact()
                        .max_w_full()
                        .bg(p.accent_soft)
                        .tooltip(full)
                        .accessibility_label(label.clone())
                        .child(MaterialIcon::NorthEast.render(px(13.), p.accent))
                        .child(anchor_text(label, p))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.inline_anchor().is_some_and(|(snapshot, anchor)| {
                                anchor != source.anchor || !snapshot.same_revision(&source.snapshot)
                            }) {
                                // Keep the draft in history, but don't let an unrelated
                                // inline selection override the explicit source highlight.
                                this.chat.inline = None;
                                this.chat.return_focus = None;
                            }
                            this.jump(source.snapshot.clone(), source.anchor, cx);
                        })),
                )
                .child(
                    Button::new("chat-show-inline")
                        .ghost()
                        .small()
                        .compact()
                        .label("Show inline")
                        .text_color(p.accent)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change_inline(
                                InlineAction::Show { index, jump: true },
                                window,
                                cx,
                            );
                        })),
                );
        } else {
            row = row.child(
                div()
                    .id("chat-source-anchor")
                    .max_w_full()
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .bg(p.accent_soft)
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .child(anchor_text(label, p)),
            );
        }
        row.when(outdated, |row| {
            row.child(
                div()
                    .text_color(p.warning)
                    .text_size(px(10.))
                    .child("Earlier revision"),
            )
        })
    }

    fn render_stop(&self, target: Target, id: &'static str, cx: &mut Context<Self>) -> Button {
        let stopping = self
            .chat
            .pending_for(target)
            .is_some_and(|job| job.cancelled.load(Ordering::Acquire));
        Button::new(id)
            .outline()
            .label("Stop")
            .disabled(stopping)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(job) = this.chat.pending_for(target) {
                    job.cancel();
                    cx.notify();
                }
            }))
    }

    fn render_send(
        &self,
        id: &'static str,
        label: &'static str,
        target: Target,
        inline: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let p = Palette::current(cx);
        let job = self.chat.pending_for(target);
        Button::new(id)
            .primary()
            .label(match job {
                Some(job) if job.cancelled.load(Ordering::Acquire) => "Stopping…",
                Some(_) => "Sending…",
                None => label,
            })
            .disabled(self.chat.pending.is_some())
            .when(inline, |button| {
                button.track_focus(&self.chat.inline_send_focus)
            })
            .when(job.is_none(), |button| {
                button.child(MaterialIcon::ArrowUpward.render(px(14.), p.on_accent))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.send(target, window, cx)))
    }

    fn render_chat_error(&self, target: Target, cx: &Context<Self>) -> Option<Div> {
        Some(
            div()
                .text_size(px(11.))
                .text_color(Palette::current(cx).error)
                .child(self.chat.errors.get(&target)?.clone()),
        )
    }
}

fn same_source(a: &PinnedAnchor, b: &PinnedAnchor) -> bool {
    a.anchor == b.anchor && a.snapshot.same_revision(&b.snapshot)
}

fn focus_input(input: &Entity<TextareaState>, window: &mut Window, cx: &mut Context<Workspace>) {
    input.update(cx, |input, cx| input.focus(window, cx));
}

fn sync_input(
    input: &Entity<TextareaState>,
    text: &str,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    input.update(cx, |input, cx| {
        let old = input.value();
        if old.as_ref() == text {
            return;
        }
        let (before, after) = changed_span(&old, text);
        let selections = input
            .selections()
            .into_iter()
            .map(|(selection, reversed)| {
                (
                    map_offset(selection.start, &before, &after)
                        ..map_offset(selection.end, &before, &after),
                    reversed,
                )
            })
            .collect();
        input.set_value(text, window, cx);
        input.set_selections(selections, cx);
    });
}

/// Replacement bounds in each string, respecting UTF-8 character boundaries.
fn changed_span(before: &str, after: &str) -> (Range<usize>, Range<usize>) {
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix: usize = before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    (prefix..before.len() - suffix, prefix..after.len() - suffix)
}

fn map_offset(offset: usize, before: &Range<usize>, after: &Range<usize>) -> usize {
    if offset <= before.start {
        offset
    } else if offset >= before.end {
        after.end + (offset - before.end)
    } else {
        after.end
    }
}

fn focus_ring(p: &Palette) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow::new(px(0.), px(0.), p.focus_ring).spread_radius(px(2.))]
}

fn composer(
    input: &Entity<TextareaState>,
    initial: bool,
    panel: bool,
    window: &Window,
    cx: &Context<Workspace>,
) -> Div {
    let p = Palette::current(cx);
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    div()
        .w_full()
        .rounded(px(5.))
        .bg(p.paper)
        .when(!panel, |el| {
            el.border_1()
                .border_color(if focused { p.accent } else { p.border_strong })
                .when(focused, |el| el.shadow(focus_ring(p)))
        })
        .child(
            Textarea::new(input)
                .w_full()
                .h(px(66.))
                .text_size(px(12.))
                .bordered(false)
                .appearance(false)
                .readonly(!input.read(cx).is_editable())
                .aria_label(match (initial, panel) {
                    (true, _) => "Question about the selected lines",
                    (false, true) => "Follow-up question in Conversations panel",
                    (false, false) => "Inline follow-up question",
                }),
        )
}

fn demo_note(panel: bool, p: &Palette) -> Div {
    div()
        .text_center()
        .text_size(px(9.))
        .text_color(p.muted)
        .child(if panel {
            "Simulated replies · No harness connected"
        } else {
            "Simulated reply · No harness connected"
        })
}

fn anchor_text(text: String, p: &Palette) -> Div {
    div()
        .min_w_0()
        .text_size(px(10.))
        .text_color(p.accent)
        .font_family(MONO_FONT)
        .truncate()
        .child(text)
}

fn source_labels(source: &PinnedAnchor) -> (String, String) {
    let file = &source.snapshot.files[source.anchor.file];
    let lines = source.lines().unwrap_or_default();
    let old_only = lines.iter().all(|line| line.new.is_none());
    let has_deleted = lines.iter().any(|line| line.new.is_none());
    let location = |old| {
        let mut numbers = lines
            .iter()
            .filter_map(|line| if old { line.old } else { line.new });
        let first = numbers.next()?;
        Some(match numbers.next_back() {
            Some(last) if first != last => format!("L{first}–{last}"),
            _ => format!("L{first}"),
        })
    };
    let location = match (has_deleted, location(true), location(false)) {
        (true, Some(old), Some(new)) => format!("old {old} / {new}"),
        (true, Some(old), None) => format!("old {old}"),
        (_, _, Some(new)) => new,
        _ => "Selected lines".into(),
    };
    let path = if old_only {
        file.old_path.as_deref().unwrap_or(&file.path)
    } else {
        &file.path
    };
    let name = path.rsplit('/').next().unwrap_or(path);
    (
        format!("{name} · {location}"),
        format!("{path} · {location}"),
    )
}

fn render_messages(messages: &[Message], demo: bool, panel: bool, p: &Palette) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(if panel { px(0.) } else { px(16.) })
        .when(!panel, |el| el.pt(px(4.)))
        .children(messages.iter().map(|message| {
            let (name, icon) = if message.user {
                ("You", MaterialIcon::Person)
            } else {
                ("Shelldon", MaterialIcon::SmartToy)
            };
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(9.))
                .when(panel, |el| {
                    el.py(px(18.)).border_b_1().border_color(p.border)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(23.))
                                .rounded_full()
                                .bg(p.surface)
                                .child(icon.render(px(14.), p.accent)),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(11.))
                                .child(name),
                        )
                        .when(demo && !message.user, |row| {
                            row.child(
                                div()
                                    .rounded(px(5.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .bg(p.surface)
                                    .text_size(px(11.))
                                    .text_color(p.muted)
                                    .child("Demo reply"),
                            )
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .line_height(px(22.))
                        .overflow_hidden()
                        .child(message.text.clone()),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{EntityInputHandler, TestAppContext, VisualTestContext, size};
    use gpui_component::Root;

    fn demo_248() -> (Pr, Arc<Snapshot>) {
        let pr = demo::library().remove(0);
        let snapshot = Arc::new(demo::source(&pr, false));
        (pr, snapshot)
    }

    fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, VisualTestContext, Arc<Snapshot>) {
        cx.update(gpui_component::init);
        let (pr, snapshot) = demo_248();
        let mut workspace = None;
        let window = cx.open_window(size(px(1440.), px(960.)), |window, cx| {
            let view = cx.new(|cx| {
                let mut view = Workspace::new(pr, true, window, cx);
                view.feature = Feature::Files;
                view.review = Some(ReviewState::new(snapshot.clone()));
                view
            });
            workspace = Some(view.clone());
            Root::new(view, window, cx)
        });
        (
            workspace.unwrap(),
            VisualTestContext::from_window(*window, cx),
            snapshot,
        )
    }

    fn compose(input: &Entity<TextareaState>, window: &mut Window, cx: &mut Context<Workspace>) {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
        });
    }

    #[gpui::test]
    fn a_long_answer_keeps_the_focused_inline_editor_in_view(cx: &mut TestAppContext) {
        let (workspace, mut cx, snapshot) = workspace(cx);
        cx.simulate_resize(size(px(1120.), px(720.)));
        let range = snapshot.hunk_anchor(0, 0).unwrap();
        let anchor = Anchor {
            start: range.end,
            ..range
        };
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| view.ask_range(snapshot, anchor, window, cx));
        });

        let assert_visible = |cx: &mut VisualTestContext, target| {
            for _ in 0..4 {
                cx.run_until_parked();
                cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            cx.update(|window, cx| {
                let view = workspace.read(cx);
                let input = view.chat.inputs(target).next().unwrap().read(cx);
                assert!(input.focus_handle(cx).is_focused(window));
                let bounds = input.input_bounds();
                let bottom = window.viewport_size().height;
                assert!(bounds.size.height > px(0.));
                assert!(
                    bounds.top() >= px(112.) && bounds.bottom() <= bottom - px(28.),
                    "the focused editor must fit inside the workspace: {bounds:?}"
                );
                assert!(
                    bottom - bounds.bottom() < px(160.),
                    "the editor should be near the bottom"
                );
            });
        };
        assert_visible(&mut cx, Target::Initial);
        let answer = "A long explanation of the selected source.\n".repeat(100);
        cx.simulate_input("Why?");
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                let draft = view
                    .review
                    .as_ref()
                    .unwrap()
                    .initial_draft()
                    .unwrap()
                    .clone();
                view.save_exchange(Outgoing::Question(draft), answer.clone(), window, cx)
                    .unwrap();
            });
        });
        assert_visible(&mut cx, Target::Reply(0));

        cx.simulate_input("What about retries?");
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                let thread = view.review.as_ref().unwrap().conversation(0).unwrap();
                view.save_exchange(
                    Outgoing::Reply {
                        index: 0,
                        source: thread.source.clone(),
                        text: thread.draft.clone(),
                    },
                    answer,
                    window,
                    cx,
                )
                .unwrap();
            });
        });
        assert_visible(&mut cx, Target::Reply(0));
    }

    #[gpui::test]
    fn demo_exchange_reuses_draft_and_transcript_across_composers(cx: &mut TestAppContext) {
        let (workspace, mut cx, snapshot) = workspace(cx);
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                view.ask_range(snapshot, Anchor::default(), window, cx);
                assert_eq!(view.inline_thread(), None);
                view.send(Target::Initial, window, cx);
                assert!(view.chat.errors.contains_key(&Target::Initial));
                assert!(view.chat.pending.is_none());
                view.chat.initial.update(cx, |input, cx| {
                    input.replace_all("  Why does this change?  ", window, cx);
                });
            });
        });
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                view.send(Target::Initial, window, cx);
                let input = &view.chat.initial;
                assert!(!input.read(cx).is_editable());
                compose(input, window, cx);
                assert!(!input.read(cx).is_composing());
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                assert!(view.chat.collapsed);
                assert_eq!(view.inline_thread(), Some(0));
                let review = view.review.as_ref().unwrap();
                assert_eq!(
                    review.conversation(0).unwrap().messages[0].text,
                    "Why does this change?"
                );
                assert!(review.initial_draft().is_none());
                view.open_conversation_panel(0, window, cx);
                let inputs = &view.chat.replies[&0];
                inputs
                    .panel
                    .update(cx, |input, cx| input.replace_all("Follow-up", window, cx));
            });
        });
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                assert!(!view.chat.collapsed);
                assert_eq!(
                    view.chat.replies[&0].inline.read(cx).value().as_ref(),
                    "Follow-up"
                );
                view.send(Target::Reply(0), window, cx);
                assert!(view.chat.initial.read(cx).is_editable());
                let inputs = &view.chat.replies[&0];
                for input in [&inputs.inline, &inputs.panel] {
                    assert!(!input.read(cx).is_editable());
                    compose(input, window, cx);
                    assert!(!input.read(cx).is_composing());
                    assert_eq!(input.read(cx).value().as_ref(), "Follow-up");
                }
            });
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = workspace.read(cx);
            let review = view.review.as_ref().unwrap();
            assert_eq!(review.conversations().len(), 1);
            let thread = review.conversation(0).unwrap();
            assert_eq!(thread.messages.len(), 4);
            assert_eq!(thread.messages[2].text, "Follow-up");
            assert!(thread.draft.is_empty());
            let inputs = &view.chat.replies[&0];
            for input in [&inputs.inline, &inputs.panel] {
                assert!(input.read(cx).is_editable());
                assert!(input.read(cx).value().is_empty());
            }
        });
    }

    #[gpui::test]
    fn submission_does_not_erase_uncommitted_preedit(cx: &mut TestAppContext) {
        let (workspace, mut cx, snapshot) = workspace(cx);
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                view.ask_range(snapshot, Anchor::default(), window, cx);
                let input = view.chat.initial.clone();
                compose(&input, window, cx);
                view.send(Target::Initial, window, cx);
                assert!(view.chat.pending.is_none());
                assert!(input.read(cx).is_composing());
                assert_eq!(input.read(cx).value().as_ref(), "ni");
                assert!(
                    view.review
                        .as_ref()
                        .unwrap()
                        .initial_draft()
                        .unwrap()
                        .text
                        .is_empty()
                );
                input.update(cx, |input, cx| {
                    input.replace_text_in_range(None, "你", window, cx)
                });
            });
        });
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| view.send(Target::Initial, window, cx));
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                assert_eq!(
                    view.review
                        .as_ref()
                        .unwrap()
                        .conversation(0)
                        .unwrap()
                        .messages[0]
                        .text,
                    "你"
                );
                view.open_conversation_panel(0, window, cx);
                let input = view.chat.replies[&0].panel.clone();
                compose(&input, window, cx);
                view.send(Target::Reply(0), window, cx);
                assert!(view.chat.pending.is_none());
                assert!(input.read(cx).is_composing());
                assert_eq!(input.read(cx).value().as_ref(), "ni");
                assert!(view.chat.replies[&0].inline.read(cx).value().is_empty());
                input.update(cx, |input, cx| {
                    input.replace_text_in_range(None, "你", window, cx)
                });
            });
        });
        cx.read(|cx| {
            let view = workspace.read(cx);
            assert_eq!(view.chat.replies[&0].inline.read(cx).value().as_ref(), "你");
        });
    }

    #[gpui::test]
    fn discard_is_guarded_and_a_cancelled_send_cannot_save(cx: &mut TestAppContext) {
        let (workspace, mut window_cx, snapshot) = workspace(cx);
        window_cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                view.ask_range(snapshot, Anchor::default(), window, cx);
                view.chat.initial.update(cx, |input, cx| {
                    input.replace_all("Keep this question?", window, cx);
                });
            });
        });
        let close = |window_cx: &mut VisualTestContext| {
            window_cx.update(|window, cx| {
                workspace.update(cx, |view, cx| {
                    view.change_inline(InlineAction::Close, window, cx)
                });
            });
        };
        close(&mut window_cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Keep editing");
        window_cx.run_until_parked();
        window_cx.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                assert_eq!(view.chat.inline, Some(Target::Initial));
                view.send(Target::Initial, window, cx);
                view.chat.pending_for(Target::Initial).unwrap().cancel();
            });
        });
        window_cx.run_until_parked();
        window_cx.read(|cx| {
            let view = workspace.read(cx);
            let review = view.review.as_ref().unwrap();
            assert!(view.chat.pending.is_none());
            assert!(view.chat.initial.read(cx).is_editable());
            assert!(review.conversations().is_empty());
            assert_eq!(review.initial_draft().unwrap().text, "Keep this question?");
        });
        close(&mut window_cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Discard");
        window_cx.run_until_parked();
        window_cx.read(|cx| {
            let view = workspace.read(cx);
            assert!(view.chat.inline.is_none());
            assert_eq!(view.inline_thread(), None);
            assert!(view.review.as_ref().unwrap().initial_draft().is_none());
        });
    }

    #[gpui::test]
    fn stale_revisions_are_read_only_and_loading_blocks_only_marks(cx: &mut TestAppContext) {
        let (workspace, mut cx, older) = workspace(cx);
        let current = Arc::new(demo::source(&older.pr, true));
        let anchor = Anchor::default();
        cx.update(|_, cx| {
            workspace.update(cx, |view, _| {
                view.review
                    .as_mut()
                    .unwrap()
                    .refresh(current.clone())
                    .unwrap();
                assert!(view.editable_review(&older, true).is_none());
                assert!(view.editable_review(&older, false).is_none());

                view.editable_review(&current, true)
                    .unwrap()
                    .toggle_understood(anchor)
                    .unwrap();
                view.loading = true;
                assert!(view.editable_review(&current, true).is_none());
                let review = view.editable_review(&current, false).unwrap();
                review.set_revealed(anchor, true).unwrap();
                assert_eq!(
                    review.row_state(anchor.file, anchor.hunk, anchor.start),
                    Some(RowState::Revealed)
                );
                review.set_revealed(anchor, false).unwrap();
                assert_eq!(
                    review.row_state(anchor.file, anchor.hunk, anchor.start),
                    Some(RowState::Folded)
                );
                assert_eq!(review.progress().marked, 1);
                view.loading = false;

                view.historical = Some(older.clone());
                assert!(view.editable_review(&older, true).is_none());
                assert!(view.editable_review(&older, false).is_none());
                assert!(view.editable_review(&current, true).is_none());
                assert!(view.editable_review(&current, false).is_none());

                view.feature = Feature::Semantic;
                let review = view.review.as_mut().unwrap();
                review
                    .set_groups(current.clone(), demo::semantic(&current))
                    .unwrap();
                assert!(view.editable_review(&current, true).is_some());
                assert!(view.editable_review(&current, false).is_some());
                view.review
                    .as_mut()
                    .unwrap()
                    .set_groups(older.clone(), demo::semantic(&older))
                    .unwrap();
                assert!(view.editable_review(&older, true).is_none());
                assert!(view.editable_review(&older, false).is_none());
                assert!(view.editable_review(&current, true).is_none());
                assert!(view.editable_review(&current, false).is_none());
            });
        });
    }

    #[test]
    fn labels_removed_lines_with_old_path_and_numbers() {
        let snapshot = Arc::new(Snapshot {
            files: vec![DiffFile {
                path: "new/moved.rs".into(),
                old_path: Some("old/source.rs".into()),
                hunks: vec![Hunk {
                    lines: vec![
                        Line {
                            old: Some(17),
                            ..Line::default()
                        },
                        Line {
                            old: Some(18),
                            ..Line::default()
                        },
                        Line {
                            new: Some(17),
                            ..Line::default()
                        },
                    ],
                    ..Hunk::default()
                }],
                ..DiffFile::default()
            }],
            ..Snapshot::default()
        });
        let source = PinnedAnchor::new(
            snapshot.clone(),
            Anchor {
                end: 1,
                ..Anchor::default()
            },
        )
        .unwrap();
        assert_eq!(
            source_labels(&source),
            (
                "source.rs · old L17–18".into(),
                "old/source.rs · old L17–18".into()
            )
        );
        let mixed = PinnedAnchor::new(
            snapshot,
            Anchor {
                end: 2,
                ..Anchor::default()
            },
        )
        .unwrap();
        assert_eq!(source_labels(&mixed).0, "moved.rs · old L17–18 / L17");
    }

    #[test]
    fn mirrored_draft_edits_keep_peer_caret_and_utf8_boundaries() {
        let (before, after) = changed_span("éa😊z", "é日本😊z");
        assert_eq!(before, 2..3);
        assert_eq!(after, 2..8);
        assert_eq!(map_offset(0, &before, &after), 0);
        assert_eq!(map_offset(2, &before, &after), 2);
        assert_eq!(map_offset(7, &before, &after), 12);
        let (before, after) = changed_span("abc", "");
        assert_eq!(map_offset(2, &before, &after), 0);
    }

    #[test]
    fn dropping_a_pending_send_cancels_only_its_operation() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let other = Arc::new(AtomicBool::new(false));
        let pending = Pending {
            target: Target::Initial,
            cancelled: cancelled.clone(),
        };
        assert!(!cancelled.load(Ordering::Relaxed));
        drop(pending);
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(!other.load(Ordering::Relaxed));
    }
}
