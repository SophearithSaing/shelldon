pub(crate) mod code;
mod rows;
#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::HashSet, rc::Rc, sync::Arc};

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Div, ElementId, FocusHandle, Global,
    KeyBinding, ListAlignment, ListOffset, ListState, MouseButton, Pixels, Point, Role,
    ScrollEvent, ScrollHandle, SharedString, Size, Stateful, Window, actions, canvas, div, list,
    point, prelude::*, px, size,
};
use gpui_component::{
    scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode},
    tooltip::Tooltip,
};
use shelldon::model::{Anchor, Group, Progress, ReviewState, RowState, Snapshot};

use crate::{
    theme::{MONO_FONT, MaterialIcon as Icon, Palette, SANS_FONT},
    workspace::{Feature, Workspace},
};

use rows::{Entry, Folder, InlinePlacement, Row, Source, between, contains, point_at};

const HEADER: Pixels = px(32.);
const LINE: Pixels = px(27.);
const NUMBER: Pixels = px(37.);
const SIGN: Pixels = px(22.);
const GUTTER: Pixels = px(96.);
const INSET: Pixels = px(8.);
const SCROLLBAR: Pixels = px(14.);

actions!(
    diff_source,
    [
        PreviousLine,
        NextLine,
        ExtendPrevious,
        ExtendNext,
        AskLine,
        ExtendAsk,
        PageUp,
        PageDown
    ]
);

struct DiffBindings;
impl Global for DiffBindings {}

fn bind_keys(cx: &mut App) {
    if !cx.has_global::<DiffBindings>() {
        cx.set_global(DiffBindings);
        let scope = Some("ShelldonDiff");
        cx.bind_keys([
            KeyBinding::new("up", PreviousLine, scope),
            KeyBinding::new("down", NextLine, scope),
            KeyBinding::new("shift-up", ExtendPrevious, scope),
            KeyBinding::new("shift-down", ExtendNext, scope),
            KeyBinding::new("enter", AskLine, scope),
            KeyBinding::new("space", AskLine, scope),
            KeyBinding::new("shift-enter", ExtendAsk, scope),
            KeyBinding::new("shift-space", ExtendAsk, scope),
            KeyBinding::new("pageup", PageUp, scope),
            KeyBinding::new("pagedown", PageDown, scope),
        ]);
    }
}

/// A horizontal offset shared by all source rows; gutters and headers do not
/// move. Width is precomputed once for a source, not inferred from visible rows.
#[derive(Clone)]
struct Horizontal {
    list: ListState,
    x: Rc<Cell<Pixels>>,
    width: Pixels,
}

impl Horizontal {
    fn max(&self) -> Pixels {
        (self.width - self.list.viewport_bounds().size.width).max(px(0.))
    }

    fn x(&self) -> Pixels {
        self.x.get().clamp(-self.max(), px(0.))
    }
}

impl ScrollbarHandle for Horizontal {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.list.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        point(self.x(), px(0.))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.x.set(offset.x.clamp(-self.max(), px(0.)));
    }

    fn content_size(&self) -> Size<Pixels> {
        size(self.width, self.viewport_bounds().size.height)
    }
}

#[derive(Default)]
struct Pane {
    source: Option<Rc<Source>>,
    cache: Option<RowCache>,
    tree_scroll: ScrollHandle,
    list: Option<ListState>,
    x: Rc<Cell<Pixels>>,
    width: Pixels,
    cursor: Option<Position>,
    jump: Option<Jump>,
    align_last_file: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Files,
    Historical,
    Semantic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Position {
    line: Anchor,
    excerpt: usize,
}

#[derive(Clone, Copy)]
enum Jump {
    File(usize),
    Range(Anchor),
}

enum BlockAction {
    ToggleUnderstood,
    SetRevealed(bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ComposerReveal {
    Pending,
    AwaitingMeasurement,
    Complete,
}

#[derive(Clone, Copy)]
struct Gesture {
    start: Position,
    end: Position,
}

impl Gesture {
    fn range(self) -> Anchor {
        between(self.start.line, self.end.line).unwrap_or(self.start.line)
    }

    fn can_extend(self, to: Position) -> bool {
        self.start.excerpt == to.excerpt && between(self.start.line, to.line).is_some()
    }
}

struct RowCache {
    rows: Rc<Vec<Row>>,
    headers: Rc<Vec<usize>>,
    key: RowKey,
}

#[derive(PartialEq, Eq)]
struct RowKey {
    epoch: u64,
    conversations: usize,
    inline: Option<InlinePlacement>,
    group: Option<usize>,
    excerpts: Vec<Anchor>,
    editable: bool,
}

#[derive(Default)]
pub(crate) struct DiffUi {
    pub(crate) group: usize,
    files: Pane,
    older: Pane,
    semantic: Pane,
    collapsed: bool,
    closed: HashSet<String>,
    epoch: u64,
    progress: Option<(u64, Arc<Snapshot>, Progress, Vec<bool>)>,
    focus_code: Option<FocusHandle>,
    focus_toggle: Option<FocusHandle>,
    pointer: Option<(View, Gesture)>,
    keyboard: Option<(View, Gesture)>,
    extend_from: Option<(View, Position)>,
    inline_excerpt: Option<(Arc<Snapshot>, Anchor, usize)>,
    reveal_composer: Option<(View, Rc<Cell<ComposerReveal>>)>,
    highlight: Option<(Arc<Snapshot>, Anchor)>,
}

impl DiffUi {
    /// Call after changing fold/mark state outside this view (e.g. inline Mark).
    pub(crate) fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn pane(&self, view: View) -> &Pane {
        match view {
            View::Files => &self.files,
            View::Historical => &self.older,
            View::Semantic => &self.semantic,
        }
    }

    fn pane_mut(&mut self, view: View) -> &mut Pane {
        match view {
            View::Files => &mut self.files,
            View::Historical => &mut self.older,
            View::Semantic => &mut self.semantic,
        }
    }

    fn sync_progress(&mut self, review: &ReviewState) -> (Progress, &[bool]) {
        if self.progress.as_ref().is_none_or(|(epoch, source, ..)| {
            *epoch != self.epoch || !Arc::ptr_eq(source, review.snapshot())
        }) {
            let files: Vec<_> = (0..review.snapshot().files.len())
                .map(|file| review.file_progress(file).unwrap_or_default())
                .collect();
            let progress = Progress {
                marked: files.iter().map(|file| file.marked).sum(),
                total: files.iter().map(|file| file.total).sum(),
            };
            self.progress = Some((
                self.epoch,
                review.snapshot().clone(),
                progress,
                files.into_iter().map(Progress::is_complete).collect(),
            ));
        }
        let (_, _, progress, complete) = self.progress.as_ref().unwrap();
        (*progress, complete)
    }
}

impl Pane {
    fn sync(
        &mut self,
        snapshot: &Arc<Snapshot>,
        key: RowKey,
        review: &ReviewState,
        window: &mut Window,
        p: &Palette,
    ) {
        let changed = self
            .source
            .as_ref()
            .is_none_or(|source| !Arc::ptr_eq(&source.snapshot, snapshot));
        if !changed && self.cache.as_ref().is_some_and(|cache| cache.key == key) {
            self.apply_jump();
            return;
        }

        let previous = if changed {
            self.cursor = None;
            self.align_last_file = false;
            let source = Rc::new(Source::new(snapshot.clone()));
            self.width = source
                .widest
                .iter()
                .filter_map(|&anchor| snapshot.resolve(anchor))
                .map(|lines| {
                    let text = code::expand_tabs(&lines[0].text);
                    let run = code::plain_run(text.len(), p);
                    window
                        .text_system()
                        .shape_line(text, px(code::SIZE), &[run], None)
                        .width
                })
                .fold(px(0.), Pixels::max)
                + GUTTER
                + INSET * 2.;
            self.source.replace(source)
        } else {
            None
        };

        let threads: Vec<_> = review
            .conversations()
            .iter()
            .enumerate()
            .filter(|(_, thread)| thread.source.snapshot.same_revision(snapshot))
            .map(|(index, thread)| (index, thread.source.anchor))
            .collect();
        let rows = rows::flatten(
            snapshot,
            key.group.map(|_| key.excerpts.as_slice()),
            key.inline,
            &threads,
            |a| {
                if key.editable {
                    review
                        .row_state(a.file, a.hunk, a.start)
                        .unwrap_or(RowState::Unmarked)
                } else {
                    RowState::Unmarked
                }
            },
        );
        let state = self
            .list
            .get_or_insert_with(|| ListState::new(0, ListAlignment::Top, px(720.)));
        if let Some(old) = &self.cache {
            let top = state.logical_scroll_top();
            let before = old.rows.get(top.item_ix).copied();
            if old.key.group != key.group {
                state.reset_with_uniform_height(rows.len(), LINE);
                self.x.set(px(0.));
                self.cursor = None;
            } else if old.rows.as_slice() != rows.as_slice() || changed {
                if changed {
                    state.reset_with_uniform_height(rows.len(), LINE);
                } else {
                    let prefix = old
                        .rows
                        .iter()
                        .zip(&rows)
                        .take_while(|(a, b)| a == b)
                        .count();
                    let suffix = old.rows[prefix..]
                        .iter()
                        .rev()
                        .zip(rows[prefix..].iter().rev())
                        .take_while(|(a, b)| a == b)
                        .count();
                    state.splice(
                        prefix..old.rows.len() - suffix,
                        rows.len() - prefix - suffix,
                    );
                }
                let target = before.and_then(|row| {
                    if changed {
                        let (file, point) =
                            rows::relocate(&previous.as_ref()?.snapshot, snapshot, row)?;
                        point
                            .and_then(|a| rows.iter().position(|item| item.contains_line(a)))
                            .or_else(|| rows.iter().position(|item| item.file() == file))
                    } else {
                        rows.iter()
                            .position(|&item| item == row)
                            .or_else(|| {
                                let a = row.source()?;
                                rows.iter().position(|item| {
                                    item.excerpt() == row.excerpt()
                                        && item.contains_line(point_at(a, a.start))
                                })
                            })
                            .or_else(|| {
                                rows.iter().position(|item| {
                                    item.file() == row.file() && item.excerpt() == row.excerpt()
                                })
                            })
                    }
                });
                if let Some(ix) = target {
                    state.scroll_to(ListOffset {
                        item_ix: ix,
                        offset_in_item: top.offset_in_item,
                    });
                }
            }
        } else {
            state.reset_with_uniform_height(rows.len(), LINE);
        }
        let headers = rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| matches!(row, Row::File { .. }).then_some(ix))
            .collect();
        self.cache = Some(RowCache {
            rows: Rc::new(rows),
            headers: Rc::new(headers),
            key,
        });
        self.apply_jump();
    }

    fn apply_jump(&mut self) {
        let (Some(jump), Some(cache), Some(state)) = (self.jump.take(), &self.cache, &self.list)
        else {
            return;
        };
        let (ix, offset) = match jump {
            Jump::File(file) => {
                let Some(ix) = cache
                    .headers
                    .iter()
                    .copied()
                    .find(|&ix| cache.rows[ix].file() == file)
                else {
                    return;
                };
                self.cursor = None;
                // Let a short final file reach the top when explicitly
                // selected, without adding a blank tail to ordinary scrolling.
                let height = state.viewport_bounds().size.height;
                self.align_last_file =
                    height == px(0.) || LINE * (cache.rows.len() - ix) as f32 <= height;
                (ix, 0)
            }
            Jump::Range(anchor) => {
                let Some(ix) = cache
                    .rows
                    .iter()
                    .position(|row| row.contains_line(point_at(anchor, anchor.start)))
                else {
                    return;
                };
                self.cursor = Some(Position {
                    line: point_at(anchor, anchor.start),
                    excerpt: cache.rows[ix].excerpt(),
                });
                (ix, 2)
            }
        };
        state.scroll_to(ListOffset {
            item_ix: ix.saturating_sub(offset),
            offset_in_item: px(0.),
        });
    }
}

impl Workspace {
    fn diff_view(&self) -> View {
        if matches!(self.feature, Feature::Semantic) {
            View::Semantic
        } else if self.historical.is_some() {
            View::Historical
        } else {
            View::Files
        }
    }

    pub(crate) fn source_loaded(&mut self, pending_path: Option<String>, cx: &mut Context<Self>) {
        self.diff.invalidate();
        self.diff.pointer = None;
        self.diff.keyboard = None;
        self.diff.extend_from = None;
        if let Some((path, review)) = pending_path.as_deref().zip(self.review.as_ref())
            && let Some(file) = review
                .snapshot()
                .files
                .iter()
                .position(|file| file.path == path || file.old_path.as_deref() == Some(path))
        {
            self.historical = None;
            self.diff.files.jump = Some(Jump::File(file));
            self.diff.highlight = None;
            self.diff.open_parents(&review.snapshot().files[file].path);
        }
        cx.notify();
    }

    pub(crate) fn reveal(&mut self, anchor: Anchor, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_ref() else {
            return;
        };
        let view = if self.historical.is_some() {
            View::Historical
        } else {
            View::Files
        };
        let snapshot = self
            .historical
            .as_ref()
            .unwrap_or(review.snapshot())
            .clone();
        if snapshot.resolve(anchor).is_none() {
            return;
        }
        if view == View::Files {
            self.apply_diff_block_action(&snapshot, anchor, BlockAction::SetRevealed(true));
        }
        self.diff.open_parents(&snapshot.files[anchor.file].path);
        self.diff.highlight = Some((snapshot, anchor));
        self.diff.pointer = None;
        self.diff.keyboard = None;
        self.diff.extend_from = None;
        self.diff.pane_mut(view).jump = Some(Jump::Range(anchor));
        cx.notify();
    }

    /// Chat calls this after replacing the inline target or jumping to its
    /// source. The row's real height is only available after list layout.
    pub(crate) fn reveal_inline(&mut self, cx: &mut Context<Self>) {
        self.diff.reveal_composer = Some((
            self.diff_view(),
            Rc::new(Cell::new(ComposerReveal::Pending)),
        ));
        cx.notify();
    }

    fn apply_diff_block_action(
        &mut self,
        snapshot: &Snapshot,
        range: Anchor,
        action: BlockAction,
    ) -> bool {
        let Some(review) =
            self.editable_review(snapshot, matches!(action, BlockAction::ToggleUnderstood))
        else {
            return false;
        };
        let applied = match action {
            BlockAction::ToggleUnderstood => review.toggle_understood(range).is_ok(),
            BlockAction::SetRevealed(revealed) => review.set_revealed(range, revealed).is_ok(),
        };
        if applied {
            self.diff.invalidate();
        }
        applied
    }

    pub(crate) fn render_diff(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        bind_keys(cx);
        let p = Palette::current(cx);
        let view = self.diff_view();
        let Some(review) = self.review.as_ref() else {
            return div().into_any_element();
        };
        let semantic = (view == View::Semantic)
            .then(|| review.semantic())
            .flatten();
        let groups = semantic.map_or(&[][..], |result| result.groups());
        if view == View::Semantic {
            self.diff.group = self.diff.group.min(groups.len().saturating_sub(1));
        }
        let group = groups.get(self.diff.group);
        let snapshot = match view {
            View::Files => review.snapshot(),
            View::Historical => self.historical.as_ref().unwrap_or(review.snapshot()),
            View::Semantic => semantic.map_or(review.snapshot(), |result| result.snapshot()),
        }
        .clone();
        let current = snapshot.same_revision(review.snapshot());
        let writable = current && !self.loading && view != View::Historical;
        let excerpts = group.map_or(&[][..], |group| group.ranges.as_slice());
        let thread = self.inline_thread();
        let inline = self
            .inline_anchor()
            .filter(|(source, _)| source.same_revision(&snapshot))
            .and_then(|(_, anchor)| {
                if view != View::Semantic {
                    return Some(InlinePlacement {
                        range: anchor,
                        excerpt: 0,
                        thread,
                    });
                }
                // If two excerpts overlap, keep the composer at the copy the
                // user selected. A transcript is never rendered twice.
                let preferred = self
                    .diff
                    .inline_excerpt
                    .as_ref()
                    .filter(|(source, a, _)| *a == anchor && source.same_revision(&snapshot))
                    .map(|(_, _, excerpt)| *excerpt);
                preferred
                    .filter(|&ix| {
                        ix > 0 && excerpts.get(ix - 1).is_some_and(|&a| contains(a, anchor))
                    })
                    .or_else(|| {
                        excerpts
                            .iter()
                            .position(|&a| contains(a, anchor))
                            .map(|ix| ix + 1)
                    })
                    .map(|excerpt| InlinePlacement {
                        range: anchor,
                        excerpt,
                        thread,
                    })
            });
        let key = RowKey {
            epoch: self.diff.epoch,
            conversations: review.conversations().len(),
            inline,
            group: (view == View::Semantic).then_some(self.diff.group),
            excerpts: excerpts.to_vec(),
            editable: current && view != View::Historical,
        };
        self.diff
            .pane_mut(view)
            .sync(&snapshot, key, review, window, p);
        let (progress, complete) = self.diff.sync_progress(review);
        let complete = if view == View::Files {
            complete.to_vec()
        } else {
            Vec::new()
        };
        let pane = self.diff.pane(view);
        let source = pane.source.as_ref().unwrap().clone();
        let rows = pane.cache.as_ref().unwrap().rows.clone();
        let headers = pane.cache.as_ref().unwrap().headers.clone();
        let state = pane.list.as_ref().unwrap().clone();
        let reveal_composer = self.diff.reveal_composer.as_ref().and_then(|(owner, reveal)| {
            let inline = inline?;
            if *owner != view || reveal.get() == ComposerReveal::Complete {
                return None;
            }
            let index = rows.iter().position(|row| {
                matches!(*row, Row::Inline { range, excerpt } if range == inline.range && excerpt == inline.excerpt)
            })?;
            Some((index, reveal.clone()))
        });
        let scroll = state.logical_scroll_top();
        let top = scroll.item_ix;
        let align_last_file = pane.align_last_file;
        let active = rows
            .get(top.min(rows.len().saturating_sub(1)))
            .map(|row| row.file());
        let horizontal = Horizontal {
            list: state.clone(),
            x: pane.x.clone(),
            width: pane.width,
        };
        let selection = self
            .diff
            .pointer
            .or(self.diff.keyboard)
            .filter(|(mode, _)| *mode == view)
            .map(|(_, range)| (range.range(), Some(range.start.excerpt)))
            .or_else(|| inline.map(|inline| (inline.range, Some(inline.excerpt))))
            .or_else(|| {
                self.diff
                    .highlight
                    .as_ref()
                    .filter(|(source, _)| source.same_revision(&snapshot))
                    .map(|(_, a)| (*a, None))
            });
        let tree_scroll = pane.tree_scroll.clone();
        let focus = self
            .diff
            .focus_code
            .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
            .clone();
        self.diff
            .focus_toggle
            .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true));
        let focused = focus.is_focused(window);
        let cursor = self
            .diff
            .pane(view)
            .cursor
            .or_else(|| first_line(&rows, top));
        let sidebar = self.diff_sidebar(
            Navigation {
                view,
                source: &source,
                active,
                groups,
                progress,
                complete: &complete,
                tree_scroll,
            },
            cx,
            p,
        );

        let list_rows = rows.clone();
        let access_source = source.clone();
        let entity = cx.entity();
        // ListState holds its geometry borrowed while it lays out each row.
        let (x, width) = (horizontal.x(), horizontal.width);
        let items = list(state.clone(), move |ix, window, cx| {
            let row = list_rows[ix];
            let source = &access_source;
            let element = entity.update(cx, |this, cx| {
                this.diff_row(
                    row,
                    source,
                    view,
                    writable,
                    selection,
                    focused.then_some(cursor).flatten(),
                    x,
                    width,
                    window,
                    cx,
                    p,
                )
            });
            div()
                .id(row_key(row, ix))
                .w_full()
                .child(element)
                .when(matches!(row, Row::Inline { .. }), |row| {
                    // Reveal the whole editor/action area below, rather than
                    // retrying list prepaint for the input's caret-only hint.
                    row.child(
                        canvas(
                            |_, window, _| {
                                window.take_autoscroll();
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size(px(0.)),
                    )
                })
                .into_any_element()
        })
        .size_full()
        .when(align_last_file, |list| {
            let mut height = state.viewport_bounds().size.height;
            if height == px(0.) {
                height = window.viewport_size().height - px(155.);
            }
            list.pb((height - HEADER).max(px(0.)))
        });
        let at_header =
            matches!(rows.get(top), Some(Row::File { .. })) && scroll.offset_in_item == px(0.);
        let sticky = (!at_header)
            .then(|| {
                active.map(|file| {
                    let next = headers
                        .get(headers.partition_point(|&ix| ix <= top))
                        .copied();
                    let remaining =
                        next.and_then(|ix| state.bounds_for_item(ix))
                            .map_or(HEADER, |bounds| {
                                (bounds.top() - state.viewport_bounds().top()).clamp(px(0.), HEADER)
                            });
                    let excerpt = rows.get(top).map_or(0, |row| row.excerpt());
                    div()
                        .absolute()
                        .top(remaining - HEADER)
                        .left_0()
                        .right_0()
                        .block_mouse_except_scroll()
                        .child(self.diff_file_header(&source, file, excerpt, cx, p))
                })
            })
            .flatten();

        let gesture_wheel = horizontal.clone();
        let layout_state = state.clone();
        let old_width = state.viewport_bounds().size.width;
        let old_height = state.viewport_bounds().size.height;
        let listener = cx.weak_entity();
        let scroll_listener = listener.clone();
        let observe_layout = canvas(
            move |_, window, _| {
                let resized = layout_state.viewport_bounds().size.width != old_width;
                let moved = layout_state.logical_scroll_top().item_ix != top;
                let padding_changed =
                    align_last_file && layout_state.viewport_bounds().size.height != old_height;
                let revealed = reveal_composer.is_some_and(|(index, reveal)| {
                    reveal_composer_after_layout(&layout_state, index, &reveal)
                });
                if resized || moved || padding_changed || revealed {
                    // GPUI clears estimates when width changes. Restore cheap
                    // row-height hints after layout for accurate long jumps.
                    if resized {
                        layout_state.with_uniform_item_height(LINE);
                    }
                    window.on_next_frame(move |_, cx| {
                        let _ = listener.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            move |bounds, (), window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || !bounds.contains(&event.position) {
                        return;
                    }
                    let delta = event.delta.pixel_delta(LINE);
                    let dx = if event.modifiers.shift && delta.x == px(0.) {
                        delta.y
                    } else {
                        delta.x
                    };
                    if dx != px(0.) && (event.modifiers.shift || dx.abs() >= delta.y.abs()) {
                        gesture_wheel.set_offset(point(gesture_wheel.x() + dx, px(0.)));
                        let _ = scroll_listener.update(cx, |_, cx| cx.notify());
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        // Scope line keys to a sibling of the list so they never shadow
        // Enter/Space in the inline editor or the virtualized row buttons.
        let keys = div().id("diff-code-focus").absolute().inset_0()
            .track_focus(&focus).key_context("ShelldonDiff")
            .aria_label("Changed source. Use Up and Down to move between lines and Enter or Space to ask about the selected line.")
            .on_action(cx.listener(|this, _: &PreviousLine, window, cx| this.diff_move(-1, false, window, cx)))
            .on_action(cx.listener(|this, _: &NextLine, window, cx| this.diff_move(1, false, window, cx)))
            .on_action(cx.listener(|this, _: &ExtendPrevious, window, cx| this.diff_move(-1, true, window, cx)))
            .on_action(cx.listener(|this, _: &ExtendNext, window, cx| this.diff_move(1, true, window, cx)))
            .on_action(cx.listener(|this, _: &AskLine, window, cx| this.diff_ask(false, window, cx)))
            .on_action(cx.listener(|this, _: &ExtendAsk, window, cx| this.diff_ask(true, window, cx)))
            .on_action(cx.listener(|this, _: &PageUp, window, cx| this.diff_page(-1., window, cx)))
            .on_action(cx.listener(|this, _: &PageDown, window, cx| this.diff_page(1., window, cx)));
        let center = div()
            .id("diff-code-viewport")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_diff_drag(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_diff_drag(window, cx)),
            )
            .child(keys)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .right(SCROLLBAR)
                    .bottom(SCROLLBAR)
                    .overflow_hidden()
                    .child(items)
                    .children(sticky)
                    .child(observe_layout),
            )
            .child(
                div().absolute().inset_0().bottom(SCROLLBAR).child(
                    Scrollbar::vertical(&state)
                        .viewport_from_layout()
                        .mode(ScrollbarMode::Always)
                        .styles(|style| {
                            style.thumb(|thumb| thumb.bg(p.border_strong).width(px(8.)))
                        }),
                ),
            )
            .child(
                div().absolute().inset_0().right(SCROLLBAR).child(
                    Scrollbar::horizontal(&horizontal)
                        .viewport_from_layout()
                        .mode(ScrollbarMode::Always)
                        .styles(|style| {
                            style.thumb(|thumb| thumb.bg(p.border_strong).width(px(8.)))
                        }),
                ),
            )
            .when(rows.is_empty(), |d| {
                d.child(div().m_6().text_color(p.muted).child("No changed files."))
            });

        div()
            .flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .font_family(SANS_FONT)
            .text_color(p.ink)
            .bg(p.paper)
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .min_w_0()
                    .when_some(group, |d, group| {
                        d.child(group_heading(self.diff.group, group, !current, p))
                    })
                    .child(center),
            )
            .child(self.render_chat(window, cx))
            .into_any_element()
    }
}

impl DiffUi {
    fn open_parents(&mut self, path: &str) {
        for (ix, _) in path.match_indices('/') {
            self.closed.remove(&path[..ix]);
        }
    }
}

fn first_line(rows: &[Row], start: usize) -> Option<Position> {
    rows.iter()
        .skip(start)
        .chain(rows[..start.min(rows.len())].iter().rev())
        .find_map(|row| {
            if let Row::Code { line, excerpt } = *row {
                Some(Position { line, excerpt })
            } else {
                None
            }
        })
}

/// Run after the virtual list measured this frame. A nearby composer only
/// scrolls by the clipped amount. For a distant one, first anchor near its row
/// to materialize it, then use its real bounds (including any transcript).
fn reveal_composer_after_layout(
    list: &ListState,
    index: usize,
    reveal: &Cell<ComposerReveal>,
) -> bool {
    let viewport = list.viewport_bounds();
    if viewport.size.height <= HEADER {
        return false;
    }
    let Some(bounds) = list.bounds_for_item(index) else {
        if reveal.replace(ComposerReveal::AwaitingMeasurement) == ComposerReveal::Pending {
            list.scroll_to(ListOffset {
                item_ix: index.saturating_sub(1),
                offset_in_item: px(0.),
            });
            return true;
        }
        reveal.set(ComposerReveal::Complete);
        return false;
    };
    let top = viewport.top() + HEADER;
    let delta = if bounds.bottom() > viewport.bottom() {
        // For conversations taller than the viewport, the editor and send
        // row are at the bottom; showing the beginning would hide both.
        bounds.bottom() - viewport.bottom()
    } else if bounds.top() < top && bounds.size.height <= viewport.bottom() - top {
        bounds.top() - top
    } else {
        px(0.)
    };
    reveal.set(ComposerReveal::Complete);
    if delta != px(0.) {
        list.scroll_by(delta);
        return true;
    }
    false
}

fn row_key(row: Row, index: usize) -> ElementId {
    let (kind, point, extra) = match row {
        Row::File { .. } => ("file", None, 0),
        Row::Block { range, .. } => ("block", Some(range), 0),
        Row::Code { line, .. } => ("code", Some(line), 0),
        Row::Fold { range, .. } => ("fold", Some(range), 0),
        Row::Thread { range, index, .. } => ("thread", Some(range), index),
        Row::Inline { range, .. } => ("inline", Some(range), 0),
        Row::Space { .. } => ("space", None, index),
    };
    let a = point.unwrap_or_default();
    format!(
        "diff-{kind}-{}-{}-{}-{}-{extra}",
        row.file(),
        row.excerpt(),
        a.hunk,
        a.start
    )
    .into()
}

fn control(id: impl Into<ElementId>, label: SharedString, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .rounded(px(4.))
        .border_1()
        .border_color(gpui::transparent_black())
        .hover(move |style| style.bg(p.navigation))
        .focus_visible(move |style| style.border_color(p.accent))
}

fn tip(label: SharedString) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    move |window, cx| Tooltip::new(label.clone()).build(window, cx)
}

fn chevron(degrees: f32, size: Pixels, p: &Palette) -> gpui::Svg {
    Icon::KeyboardArrowDown
        .render(size, p.muted)
        .with_transformation(gpui::Transformation::rotate(gpui::Radians(
            degrees.to_radians(),
        )))
}

fn file_header(source: &Source, index: usize, stats: bool, p: &Palette) -> Stateful<Div> {
    let file = &source.snapshot.files[index];
    let path: SharedString = file.path.clone().into();
    let label = file
        .old_path
        .as_ref()
        .filter(|old| *old != &file.path)
        .map_or_else(|| path.clone(), |old| format!("{old} → {path}").into());
    let details: Option<SharedString> =
        (!file.details.is_empty()).then(|| file.details.join(" · ").into());
    let tooltip = if details.is_some() {
        format!("{label}\n{}", file.details.join("\n")).into()
    } else {
        label
    };
    let (added, removed) = source.counts[index];
    let header = div()
        .id("file-path")
        .w_full()
        .min_w_0()
        .h(HEADER)
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(p.surface)
        .border_b_1()
        .border_color(p.border)
        .font_family(MONO_FONT)
        .text_size(px(11.))
        .tooltip(move |window, cx| {
            let tooltip = tooltip.clone();
            Tooltip::element(move |_, _| {
                div()
                    .id("file-header-tooltip-text")
                    .role(Role::Label)
                    .aria_label(tooltip.clone())
                    .max_w(px(440.))
                    .child(tooltip.clone())
            })
            .build(window, cx)
        })
        .child(Icon::Code.render(px(15.), p.ink).flex_none())
        .child(div().flex_1().min_w_0().truncate().child(path))
        .when_some(details, |d, details| {
            d.child(
                div()
                    .id("file-details")
                    .role(Role::Label)
                    .aria_label(details.clone())
                    .min_w_0()
                    .max_w(gpui::relative(0.45))
                    .truncate()
                    .font_family(SANS_FONT)
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .child(details),
            )
        });
    header.when(stats, |d| {
        d.child(
            div()
                .flex_none()
                .text_size(px(10.))
                .text_color(p.success)
                .child(format!("+{added}")),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(10.))
                .text_color(p.error)
                .child(format!("-{removed}")),
        )
    })
}

fn group_heading(index: usize, group: &Group, outdated: bool, p: &Palette) -> Div {
    div()
        .flex_none()
        .bg(p.surface)
        .border_b_1()
        .border_color(p.border_strong)
        .px(px(20.))
        .py(px(20.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .text_size(px(10.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(format!("G R O U P  {:02}", index + 1)),
        )
        .child(
            div()
                .text_size(px(18.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(group.title.clone()),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(p.muted)
                .mt(px(4.))
                .child(group.rationale.clone()),
        )
        .when(outdated, |d| {
            d.child(
                div()
                    .mt(px(4.))
                    .text_size(px(11.))
                    .text_color(p.warning)
                    .child("Earlier revision · Understanding is read-only."),
            )
        })
}

struct Navigation<'a> {
    view: View,
    source: &'a Source,
    active: Option<usize>,
    groups: &'a [Group],
    progress: Progress,
    complete: &'a [bool],
    tree_scroll: ScrollHandle,
}

impl Workspace {
    fn diff_sidebar(&self, nav: Navigation<'_>, cx: &mut Context<Self>, p: &Palette) -> AnyElement {
        let Navigation {
            view,
            source,
            groups,
            progress,
            ref tree_scroll,
            ..
        } = nav;
        let semantic = view == View::Semantic;
        let collapsed = self.diff.collapsed;
        let name = if semantic {
            "Review by intent"
        } else {
            "Files changed"
        };
        let label: SharedString =
            format!("{} {name}", if collapsed { "Expand" } else { "Collapse" }).into();
        let toggle_focus = self.diff.focus_toggle.as_ref().unwrap();
        let toggle = control("diff-nav-toggle", label.clone(), p)
            .track_focus(toggle_focus)
            .aria_expanded(!collapsed)
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .tooltip(tip(label))
            .child(chevron(if collapsed { -90. } else { 90. }, px(16.), p))
            .on_click(cx.listener(|this, _, _, cx| {
                this.diff.collapsed = !this.diff.collapsed;
                cx.notify();
            }));
        let width = if collapsed {
            40.
        } else if semantic {
            235.
        } else {
            190.
        };
        let panel = div()
            .id("diff-navigation")
            .w(px(width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(p.canvas)
            .border_r_1()
            .border_color(p.border);
        let percent = progress.percent();
        if collapsed {
            return panel
                .items_center()
                .pt(px(12.))
                .gap(px(10.))
                .child(toggle)
                .child(
                    if semantic {
                        Icon::AccountTree
                    } else {
                        Icon::Folder
                    }
                    .render(px(16.), p.ink),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(p.muted)
                        .child(format!("{percent}%")),
                )
                .into_any_element();
        }
        let count = if semantic {
            groups.len()
        } else {
            source.snapshot.files.len()
        };
        let title = div()
            .h(px(40.))
            .px(px(14.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(count.to_string()),
            )
            .child(div().flex_1())
            .child(toggle);
        let earlier = !source
            .snapshot
            .same_revision(&self.diff.progress.as_ref().unwrap().1);
        let progress_control = div()
            .id("diff-progress")
            .role(Role::ProgressIndicator)
            .aria_label("Understanding")
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value(percent as f64)
            .mx(px(8.))
            .px(px(6.))
            .pt(px(7.))
            .pb(px(14.))
            .flex_none()
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .child(div().text_color(p.muted).child("Understanding"))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(format!("{percent}%")),
                    ),
            )
            .child(
                div()
                    .h(px(3.))
                    .w_full()
                    .mt(px(8.))
                    .bg(p.border_strong)
                    .child(
                        div()
                            .h_full()
                            .bg(p.accent)
                            .w(gpui::relative(percent as f32 / 100.)),
                    ),
            )
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .child(if earlier {
                        format!(
                            "Current revision · {} of {} understood",
                            progress.marked, progress.total
                        )
                    } else {
                        format!("{} of {} lines understood", progress.marked, progress.total)
                    }),
            );
        let contents = if semantic {
            let entries = groups.iter().enumerate().map(|(index, group)| {
                let selected = self.diff.group == index;
                let unique = group
                    .ranges
                    .iter()
                    .map(|range| range.file)
                    .collect::<HashSet<_>>()
                    .len();
                let label: SharedString = group.title.clone().into();
                control(("intent", index), label.clone(), p)
                    .aria_selected(selected)
                    .tooltip(tip(label.clone()))
                    .relative()
                    .overflow_hidden()
                    .w_full()
                    .min_w_0()
                    .px(px(8.))
                    .py(px(9.))
                    .flex()
                    .items_start()
                    .gap(px(11.))
                    .when(selected, |d| {
                        d.bg(p.paper).border_color(p.border).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.))
                                .bg(p.accent),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.muted)
                            .child(format!("{:02}", index + 1)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(7.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(label),
                            )
                            .child(div().text_size(px(10.)).text_color(p.muted).child(format!(
                                "{unique} {}",
                                if unique == 1 { "file" } else { "files" }
                            ))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.diff.group = index;
                        this.diff.pointer = None;
                        this.diff.keyboard = None;
                        this.diff.extend_from = None;
                        cx.notify();
                    }))
            });
            div().p(px(8.)).flex().flex_col().gap(px(4.))
                .child(div().text_size(px(11.)).text_color(p.muted).child("Related changes, together."))
                .children(entries)
                .child(div().mt(px(18.)).px(px(8.)).pt(px(16.)).border_t_1().border_color(p.border)
                    .text_size(px(10.)).text_color(p.muted).line_height(px(18.)).child(format!(
                        "{} · {} related excerpts\nGroups may share a hunk. This is a reading order, not a safety score.",
                        if self.demo { "Demo grouping" } else { "Grouping" },
                        groups.iter().map(|g| g.ranges.len()).sum::<usize>()
                    )))
        } else {
            div()
                .p(px(8.))
                .flex()
                .flex_col()
                .children(self.diff_tree(&nav, &source.tree, cx, p))
        };
        panel
            .child(title)
            .child(progress_control)
            .child(
                div()
                    .id("diff-tree-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(tree_scroll)
                    .child(contents),
            )
            .into_any_element()
    }

    fn diff_tree(
        &self,
        nav: &Navigation<'_>,
        folder: &Folder,
        cx: &Context<Self>,
        p: &Palette,
    ) -> Vec<AnyElement> {
        let Navigation {
            view,
            source,
            active,
            complete,
            ..
        } = *nav;
        folder
            .entries
            .iter()
            .map(|((name, _), entry)| match entry {
                Entry::Directory { path, folder } => {
                    let expanded = !self.diff.closed.contains(path);
                    let click_path = path.clone();
                    let label: SharedString = name.clone().into();
                    let row = control(
                        SharedString::from(format!("diff-folder:{path}")),
                        label.clone(),
                        p,
                    )
                    .aria_expanded(expanded)
                    .tooltip(tip(path.clone().into()))
                    .w_full()
                    .h(px(27.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .child(chevron(if expanded { 0. } else { -90. }, px(12.), p).flex_none())
                    .child(
                        if expanded {
                            Icon::FolderOpen
                        } else {
                            Icon::Folder
                        }
                        .render(px(14.), p.muted)
                        .flex_none(),
                    )
                    .child(div().min_w_0().truncate().child(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.diff.closed.remove(&click_path) {
                            this.diff.closed.insert(click_path.clone());
                        }
                        cx.notify();
                    }));
                    div()
                        .child(row)
                        .when(expanded, |d| {
                            d.child(
                                div()
                                    .ml(px(10.))
                                    .pl(px(5.))
                                    .border_l_1()
                                    .border_color(p.border)
                                    .children(self.diff_tree(nav, folder, cx, p)),
                            )
                        })
                        .into_any_element()
                }
                Entry::File(file) => {
                    let file = *file;
                    let data = &source.snapshot.files[file];
                    let selected = active == Some(file);
                    let label: SharedString = name.clone().into();
                    let status = match data.status.as_str() {
                        "added" => "A",
                        "removed" | "deleted" => "D",
                        "renamed" => "R",
                        "copied" => "C",
                        "modified" | "" => "M",
                        other => other,
                    };
                    let tint = if selected { p.accent } else { p.ink };
                    control(("tree-file", file), data.path.clone().into(), p)
                        .aria_selected(selected)
                        .tooltip(tip(data.path.clone().into()))
                        .w_full()
                        .h(px(27.))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .font_family(MONO_FONT)
                        .text_size(px(10.))
                        .text_color(tint)
                        .when(selected, |d| d.bg(p.navigation))
                        .child(Icon::Description.render(px(14.), tint).flex_none())
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .child(if complete.get(file).copied().unwrap_or(false) {
                            Icon::Check.render(px(15.), p.accent).into_any_element()
                        } else {
                            div()
                                .text_color(if status == "D" { p.error } else { p.success })
                                .child(status.to_owned())
                                .into_any_element()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.diff.pane_mut(view).jump = Some(Jump::File(file));
                            this.diff.highlight = None;
                            this.diff.keyboard = None;
                            this.diff.extend_from = None;
                            cx.notify();
                        }))
                        .into_any_element()
                }
            })
            .collect()
    }

    fn diff_file_header(
        &self,
        source: &Source,
        file: usize,
        excerpt: usize,
        cx: &Context<Self>,
        p: &Palette,
    ) -> Stateful<Div> {
        let target = excerpt.checked_sub(1).and_then(|excerpt| {
            self.review
                .as_ref()
                .and_then(ReviewState::semantic)
                .and_then(|semantic| semantic.source(self.diff.group, excerpt))
        });
        file_header(source, file, excerpt == 0, p).children(target.map(|target| {
            control("full-file", "Full file".into(), p)
                .h(px(26.))
                .px(px(4.))
                .flex()
                .items_center()
                .gap(px(3.))
                .font_family(SANS_FONT)
                .text_size(px(10.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.accent)
                .child("Full file")
                .child(Icon::NorthEast.render(px(12.), p.accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.jump(target.snapshot.clone(), target.anchor, cx)
                }))
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn diff_row(
        &mut self,
        row: Row,
        source: &Source,
        view: View,
        writable: bool,
        selection: Option<(Anchor, Option<usize>)>,
        cursor: Option<Position>,
        x: Pixels,
        code_width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
        p: &Palette,
    ) -> AnyElement {
        let snapshot = &source.snapshot;
        match row {
            Row::File { file, excerpt } => self
                .diff_file_header(source, file, excerpt, cx, p)
                .into_any_element(),
            Row::Block { range, excerpt } => {
                let text = if excerpt == 0 {
                    snapshot.files[range.file].hunks[range.hunk].header.clone()
                } else {
                    excerpt_caption(snapshot, range)
                };
                let marked = self.review.as_ref().is_some_and(|review| {
                    view != View::Historical
                        && snapshot.same_revision(review.snapshot())
                        && review.is_understood(range)
                });
                let label = if marked {
                    "Block understood"
                } else {
                    "Mark block understood"
                };
                let block = div()
                    .h(px(34.))
                    .w_full()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .bg(p.canvas)
                    .border_b_1()
                    .border_color(p.border)
                    .text_size(px(10.))
                    .font_family(MONO_FONT)
                    .text_color(p.muted)
                    .child(div().min_w_0().truncate().child(text));
                block
                    .when(writable, |d| {
                        let snapshot = snapshot.clone();
                        d.child(
                            control("mark-block", label.into(), p)
                                .aria_toggled(if marked {
                                    gpui::Toggled::True
                                } else {
                                    gpui::Toggled::False
                                })
                                .h(px(25.))
                                .px(px(7.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(px(11.))
                                .when(marked, |d| d.bg(p.accent_soft).text_color(p.accent))
                                .child(
                                    if marked {
                                        Icon::CheckCircle
                                    } else {
                                        Icon::Circle
                                    }
                                    .render(px(12.), if marked { p.accent } else { p.muted }),
                                )
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.apply_diff_block_action(
                                        &snapshot,
                                        range,
                                        BlockAction::ToggleUnderstood,
                                    ) {
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .into_any_element()
            }
            Row::Fold { range, open, .. } => {
                let count = range.end - range.start + 1;
                let summary = format!(
                    "{count} {} understood",
                    if count == 1 { "line" } else { "lines" }
                );
                let label = if open { "Hide lines" } else { "Show lines" };
                let snapshot = snapshot.clone();
                div()
                    .px(px(12.))
                    .py(px(4.))
                    .bg(p.canvas)
                    .child(
                        control("fold", format!("{label}: {summary}").into(), p)
                            .aria_expanded(open)
                            .w_full()
                            .h(px(29.))
                            .px(px(10.))
                            .border_color(p.border)
                            .bg(p.surface)
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .child(chevron(if open { 0. } else { -90. }, px(13.), p))
                            .child(div().flex_1().child(summary))
                            .child(div().text_color(p.accent).child(label))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.apply_diff_block_action(
                                    &snapshot,
                                    range,
                                    BlockAction::SetRevealed(!open),
                                ) {
                                    if let Some(focus) = &this.diff.focus_code {
                                        focus.focus(window, cx);
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .into_any_element()
            }
            Row::Thread {
                index,
                range,
                excerpt,
            } => {
                let count = self
                    .review
                    .as_ref()
                    .and_then(|r| r.conversation(index))
                    .map_or(0, |thread| thread.messages.len());
                let snapshot = snapshot.clone();
                div()
                    .w_full()
                    .bg(p.canvas)
                    .border_y_1()
                    .border_color(p.border)
                    .pl(GUTTER + INSET)
                    .py(px(3.))
                    .child(
                        control(
                            ("diff-thread", index),
                            format!("Show conversation, {count} messages").into(),
                            p,
                        )
                        .px(px(4.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(12.))
                        .text_color(p.accent)
                        .child(chevron(0., px(11.), p))
                        .child("Conversation")
                        .child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(11.))
                                .child(format!("{count} messages")),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.diff.inline_excerpt = Some((snapshot.clone(), range, excerpt));
                                this.show_thread(index, window, cx);
                            },
                        )),
                    )
                    .into_any_element()
            }
            Row::Inline { .. } => self.render_inline(window, cx),
            Row::Space { .. } => div()
                .h(px(12.))
                .w_full()
                .bg(p.paper)
                .border_b_1()
                .border_color(p.border)
                .into_any_element(),
            Row::Code { line, excerpt } => {
                let selected = selection.is_some_and(|(a, slot)| {
                    slot.is_none_or(|slot| slot == excerpt) && contains(a, line)
                });
                let position = Position { line, excerpt };
                let focused = cursor == Some(position);
                let file = &snapshot.files[line.file];
                let line_data = &file.hunks[line.hunk].lines[line.start];
                let (background, gutter, sign, number_color) = match (line_data.old, line_data.new)
                {
                    (None, Some(_)) => (p.diff_add, p.diff_add_gutter, "+", p.success),
                    (Some(_), None) => (p.diff_del, p.diff_del_gutter, "−", p.error),
                    _ => (p.paper, p.paper, "", p.muted),
                };
                let number = |n: Option<u32>| {
                    div()
                        .w(NUMBER)
                        .pr(px(9.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(n.map(|n| n.to_string()).unwrap_or_default())
                };
                let numbers = div()
                    .w(GUTTER)
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .relative()
                    .text_size(px(10.5))
                    .text_color(number_color)
                    .bg(if selected { p.selected } else { gutter })
                    .when(focused, |d| d.border_1().border_color(p.accent))
                    .child(number(line_data.old))
                    .child(number(line_data.new))
                    .child(
                        div()
                            .w(SIGN)
                            .flex_none()
                            .flex()
                            .justify_center()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(sign),
                    );
                let label = format!(
                    "{}{}{}",
                    line_data
                        .old
                        .map(|n| format!("Old line {n}. "))
                        .unwrap_or_default(),
                    line_data
                        .new
                        .map(|n| format!("New line {n}. "))
                        .unwrap_or_default(),
                    line_data.text
                );
                div()
                    .id(("source-line", line.start))
                    .role(Role::Row)
                    .aria_label(label)
                    .aria_selected(selected)
                    .w_full()
                    .h(LINE)
                    .relative()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .cursor_pointer()
                    .font_family(MONO_FONT)
                    .text_size(px(code::SIZE))
                    .bg(if selected { p.selected } else { background })
                    .hover(move |d| {
                        d.bg(if selected {
                            p.selected
                        } else {
                            background.blend(p.navigation.opacity(0.3))
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            this.start_diff_drag(view, position, event.modifiers.shift, window, cx);
                        }),
                    )
                    .on_mouse_move(
                        cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                            if !event.dragging() {
                                return;
                            }
                            if let Some((mode, drag)) = &mut this.diff.pointer
                                && *mode == view
                                && drag.can_extend(position)
                                && drag.end != position
                            {
                                drag.end = position;
                                this.diff.pane_mut(view).cursor = Some(position);
                                cx.notify();
                            }
                        }),
                    )
                    .child(numbers)
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .relative()
                            .overflow_hidden()
                            .child(
                                div()
                                    .absolute()
                                    .left(x + INSET)
                                    .top_0()
                                    .h_full()
                                    .w((code_width - GUTTER).max(INSET))
                                    .flex()
                                    .items_center()
                                    .whitespace_nowrap()
                                    .child(code::styled(&line_data.text, &file.path, p)),
                            ),
                    )
                    .when(selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.))
                                .bg(p.accent),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}

fn excerpt_caption(snapshot: &Snapshot, range: Anchor) -> String {
    let Some(lines) = snapshot.resolve(range) else {
        return "Source".into();
    };
    let new: Vec<_> = lines.iter().filter_map(|line| line.new).collect();
    let numbers = if new.is_empty() {
        lines.iter().filter_map(|line| line.old).collect()
    } else {
        new
    };
    let side = if lines.iter().any(|line| line.new.is_some()) {
        "Head"
    } else {
        "Base"
    };
    match (numbers.first(), numbers.last()) {
        (Some(first), Some(last)) if first != last => format!("{side} · L{first}–{last}"),
        (Some(first), _) => format!("{side} · L{first}"),
        _ => side.into(),
    }
}

impl Workspace {
    fn start_diff_drag(
        &mut self,
        view: View,
        point: Position,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(focus) = &self.diff.focus_code {
            focus.focus(window, cx);
        }
        let start = self.diff_gesture_start(view, point, shift);
        self.diff.highlight = None;
        self.diff.keyboard = None;
        self.diff.pane_mut(view).cursor = Some(point);
        self.diff.pointer = Some((view, Gesture { start, end: point }));
        cx.notify();
    }

    fn diff_gesture_start(&self, view: View, point: Position, extend: bool) -> Position {
        if extend {
            self.diff
                .extend_from
                .filter(|(mode, origin)| {
                    *mode == view
                        && origin.excerpt == point.excerpt
                        && between(origin.line, point.line).is_some()
                })
                .map(|(_, origin)| origin)
                .unwrap_or(point)
        } else {
            point
        }
    }

    fn finish_diff_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((view, drag)) = self.diff.pointer.take() {
            self.submit_diff_selection(view, drag, window, cx);
        }
    }

    fn submit_diff_selection(
        &mut self,
        view: View,
        gesture: Gesture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.diff_view() != view {
            return;
        }
        let pane = self.diff.pane(view);
        let Some(source) = pane.source.as_ref().map(|source| source.snapshot.clone()) else {
            return;
        };
        let anchor = gesture.range();
        self.diff.extend_from = Some((view, gesture.start));
        self.diff.inline_excerpt = Some((source.clone(), anchor, gesture.start.excerpt));
        self.ask_range(source, anchor, window, cx);
        cx.notify();
    }

    fn diff_is_keyboard_focused(&self, window: &Window) -> bool {
        self.diff
            .focus_code
            .as_ref()
            .is_some_and(|focus| focus.is_focused(window))
    }

    fn diff_move(
        &mut self,
        direction: isize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.diff_is_keyboard_focused(window) {
            return;
        }
        cx.stop_propagation();
        let view = self.diff_view();
        let pane = self.diff.pane(view);
        let (Some(cache), Some(state)) = (&pane.cache, &pane.list) else {
            return;
        };
        let state = state.clone();
        let rows = &cache.rows;
        let Some(from) = pane
            .cursor
            .or_else(|| first_line(rows, state.logical_scroll_top().item_ix))
        else {
            return;
        };
        let Some(index) = rows
            .iter()
            .position(|row| row.excerpt() == from.excerpt && row.contains_line(from.line))
        else {
            return;
        };
        let find = |row: &Row| match *row {
            Row::Code { line, excerpt } => Some(Position { line, excerpt }),
            _ => None,
        };
        let next = if direction < 0 {
            rows[..index]
                .iter()
                .enumerate()
                .rev()
                .find_map(|(ix, row)| find(row).map(|point| (ix, point)))
        } else {
            rows.iter()
                .enumerate()
                .skip(index + 1)
                .find_map(|(ix, row)| find(row).map(|point| (ix, point)))
        };
        let Some((ix, point)) = next else { return };
        let start = self
            .diff
            .keyboard
            .filter(|(mode, _)| *mode == view)
            .map(|(_, gesture)| gesture.start)
            .unwrap_or_else(|| self.diff_gesture_start(view, from, extend));
        if extend && (start.excerpt != point.excerpt || between(start.line, point.line).is_none()) {
            return;
        }
        self.diff.pane_mut(view).cursor = Some(point);
        self.diff.keyboard = extend.then_some((view, Gesture { start, end: point }));
        self.diff.highlight = None;
        if view != View::Semantic && ix <= state.logical_scroll_top().item_ix + 1 {
            state.scroll_to(ListOffset {
                item_ix: ix.saturating_sub(2),
                offset_in_item: px(0.),
            });
        } else {
            state.scroll_to_reveal_item(ix);
        }
        cx.notify();
    }

    fn diff_ask(&mut self, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.diff_is_keyboard_focused(window) {
            return;
        }
        cx.stop_propagation();
        let view = self.diff_view();
        let pane = self.diff.pane(view);
        let (Some(cache), Some(state)) = (&pane.cache, &pane.list) else {
            return;
        };
        let Some(point) = pane
            .cursor
            .or_else(|| first_line(&cache.rows, state.logical_scroll_top().item_ix))
        else {
            return;
        };
        let gesture = self
            .diff
            .keyboard
            .take()
            .filter(|(mode, _)| *mode == view)
            .map(|(_, range)| range)
            .unwrap_or_else(|| Gesture {
                start: self.diff_gesture_start(view, point, extend),
                end: point,
            });
        self.submit_diff_selection(view, gesture, window, cx);
    }

    fn diff_page(&mut self, direction: f32, window: &Window, cx: &mut Context<Self>) {
        if !self.diff_is_keyboard_focused(window) {
            return;
        }
        cx.stop_propagation();
        let view = self.diff_view();
        let pane = self.diff.pane_mut(view);
        if let Some(state) = &pane.list {
            state.scroll_by((state.viewport_bounds().size.height - HEADER) * direction);
            pane.cursor = None;
            self.diff.keyboard = None;
            cx.notify();
        }
    }
}
