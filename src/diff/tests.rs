use gpui::{
    AppContext, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, size,
};
use gpui_component::Root;
use shelldon::{demo, model::ReviewState};

use super::*;

fn review() -> ReviewState {
    let pr = demo::library()
        .into_iter()
        .find(|pr| pr.key.number == 248)
        .unwrap();
    ReviewState::new(demo::source(&pr, false))
}

fn view(cx: &mut TestAppContext) -> (Entity<Workspace>, VisualTestContext) {
    cx.update(gpui_component::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(720.)), |window, cx| {
        let review = review();
        let child = cx.new(|cx| {
            let mut view = Workspace::new(review.snapshot().pr.clone(), true, window, cx);
            view.review = Some(review);
            view.feature = Feature::Files;
            view
        });
        view = Some(child.clone());
        Root::new(child, window, cx)
    });
    let mut cx = VisualTestContext::from_window(*window, cx);
    cx.simulate_accessibility_activation();
    draw(&mut cx);
    (view.unwrap(), cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn line_point(
    cx: &VisualTestContext,
    view: &Entity<Workspace>,
    line: usize,
) -> gpui::Point<Pixels> {
    cx.read(|cx| {
        let diff = &view.read(cx).diff.files;
        let ix = diff
            .cache
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| {
                row.contains_line(Anchor {
                    file: 0,
                    hunk: 0,
                    start: line,
                    end: line,
                })
            })
            .unwrap();
        let bounds = diff.list.as_ref().unwrap().bounds_for_item(ix).unwrap();
        point(bounds.left() + px(16.), bounds.top() + px(10.))
    })
}

#[gpui::test]
fn file_headers_show_mode_and_eof_details_without_adding_progress_rows(cx: &mut TestAppContext) {
    let (view, mut cx) = view(cx);
    let mode = "File mode 100644 -> 100755";
    let old_eof = "No newline at end of old file (line 18)";
    let new_eof = "No newline at end of new file (line 29)";
    let (total, eof_path) = cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let mut snapshot = (**view.review.as_ref().unwrap().snapshot()).clone();
            snapshot.files[0].hunks.clear();
            snapshot.files[0].details = vec![mode.into()];
            snapshot.files[1].details = vec![old_eof.into(), new_eof.into()];
            let total = snapshot
                .files
                .iter()
                .flat_map(|file| &file.hunks)
                .map(|hunk| hunk.lines.len())
                .sum::<usize>();
            let eof_path = snapshot.files[1].path.clone();
            view.review = Some(ReviewState::new(snapshot));
            view.source_loaded(None, cx);
            (total, eof_path)
        })
    });
    draw(&mut cx);
    cx.update(|window, _| {
        let tree: serde_json::Value =
            serde_json::from_str(&window.debug_a11y_tree_json().unwrap()).unwrap();
        let nodes = tree["nodes"].as_object().unwrap();
        let has_detail = |text: &str| nodes.values().any(|node| node["aria"]["label"] == text);
        assert!(
            has_detail(mode),
            "a mode-only file must show its mode change"
        );
        assert!(
            has_detail(&format!("{old_eof} · {new_eof}")),
            "all EOF details must be exposed"
        );
    });
    let hover = cx.read(|cx| {
        let workspace = view.read(cx);
        assert_eq!(workspace.review.as_ref().unwrap().progress().total, total);
        let pane = &workspace.diff.files;
        let rows = &pane.cache.as_ref().unwrap().rows;
        assert!(matches!(rows[0], Row::File { file: 0, .. }));
        assert!(
            matches!(rows[1], Row::File { file: 1, .. }),
            "mode-only files need no synthetic code or progress rows"
        );
        assert_eq!(pane.source.as_ref().unwrap().counts[0], (0, 0));
        let bounds = pane.list.as_ref().unwrap().bounds_for_item(1).unwrap();
        assert_eq!(bounds.size.height, HEADER);
        point(bounds.left() + px(25.), bounds.top() + px(10.))
    });
    cx.simulate_mouse_move(hover, None, Modifiers::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    draw(&mut cx);
    cx.update(|window, _| {
        let tree: serde_json::Value =
            serde_json::from_str(&window.debug_a11y_tree_json().unwrap()).unwrap();
        let expected = format!("{eof_path}\n{old_eof}\n{new_eof}");
        assert!(
            tree["nodes"]
                .as_object()
                .unwrap()
                .values()
                .any(|node| node["aria"]["label"] == expected),
            "the tooltip must include all of the untruncated detail text"
        );
    });
}

#[gpui::test]
fn drag_selects_a_single_hunk_range_and_inserts_one_inline_item(cx: &mut TestAppContext) {
    let (view, mut cx) = view(cx);
    let start = line_point(&cx, &view, 4);
    let end = line_point(&cx, &view, 7);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw(&mut cx);
    let expected = Anchor {
        file: 0,
        hunk: 0,
        start: 4,
        end: 7,
    };
    cx.read(|cx| {
        let view = view.read(cx);
        let review = view.review.as_ref().unwrap();
        assert_eq!(review.initial_draft().unwrap().source.anchor, expected);
        let cache = view.diff.files.cache.as_ref().unwrap();
        let ix = cache
            .rows
            .iter()
            .position(|row| matches!(row, Row::Inline { range, .. } if *range == expected))
            .unwrap();
        assert!(cache.rows[ix - 1].contains_line(point_at(expected, expected.end)));
    });
}

#[gpui::test]
fn keyboard_range_selection_uses_the_same_anchor_as_pointer_selection(cx: &mut TestAppContext) {
    let (view, mut cx) = view(cx);
    cx.update(|window, cx| {
        view.read(cx)
            .diff
            .focus_code
            .as_ref()
            .unwrap()
            .clone()
            .focus(window, cx);
    });
    draw(&mut cx);
    cx.simulate_keystrokes("down shift-down shift-down");
    draw(&mut cx);
    let before = cx.read(|cx| {
        view.read(cx)
            .diff
            .files
            .list
            .as_ref()
            .unwrap()
            .logical_scroll_top()
    });
    cx.simulate_keystrokes("enter");
    assert_visible_composer(
        &mut cx,
        &view,
        "Question about the selected lines",
        "Ask question",
    );
    cx.read(|cx| {
        assert_eq!(
            view.read(cx)
                .diff
                .files
                .list
                .as_ref()
                .unwrap()
                .logical_scroll_top(),
            before,
            "opening a composer that fits must not move the reading position",
        );
        assert_eq!(
            view.read(cx)
                .review
                .as_ref()
                .unwrap()
                .initial_draft()
                .unwrap()
                .source
                .anchor,
            Anchor {
                file: 0,
                hunk: 0,
                start: 1,
                end: 3
            },
        );
    });
}

fn assert_visible_composer(
    cx: &mut VisualTestContext,
    view: &Entity<Workspace>,
    editor: &str,
    action: &str,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    // The reveal can take an extra frame to materialize a distant virtual row.
    for _ in 0..4 {
        draw(cx);
    }
    cx.update(|window, _| {
        let tree: serde_json::Value =
            serde_json::from_str(&window.debug_a11y_tree_json().unwrap()).unwrap();
        let focused = tree["gpui_focus"]
            .as_str()
            .expect("materialized inline focus");
        assert_eq!(tree["nodes"][focused]["aria"]["label"], editor);
        assert!(
            tree["nodes"]
                .as_object()
                .unwrap()
                .values()
                .any(|node| node["aria"]["label"] == action)
        );
    });
    cx.read(|cx| {
        let pane = &view.read(cx).diff.files;
        let index = pane
            .cache
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|row| matches!(row, Row::Inline { .. }))
            .unwrap();
        let state = pane.list.as_ref().unwrap();
        let viewport = state.viewport_bounds();
        let bounds = state
            .bounds_for_item(index)
            .expect("inline row should be laid out");
        assert!(
            bounds.bottom() <= viewport.bottom() + px(1.),
            "the inline editor and actions must not be clipped at the bottom"
        );
        assert!(
            bounds.bottom() > viewport.top() + HEADER,
            "the bottom of the composer must be inside the viewport"
        );
        (bounds, viewport)
    })
}

#[gpui::test]
fn asking_with_enter_on_the_last_visible_line_reveals_the_editor(cx: &mut TestAppContext) {
    let (view, mut cx) = view(cx);
    let anchor = cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let pane = &mut view.diff.files;
            let state = pane.list.as_ref().unwrap();
            let bottom = state.viewport_bounds().bottom();
            let (line, excerpt, bounds) = pane
                .cache
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .enumerate()
                .filter_map(|(ix, row)| {
                    let Row::Code { line, excerpt } = *row else {
                        return None;
                    };
                    let bounds = state.bounds_for_item(ix)?;
                    (bounds.bottom() <= bottom).then_some((line, excerpt, bounds))
                })
                .next_back()
                .unwrap();
            assert!(
                bottom - bounds.bottom() <= LINE,
                "the selected row must be at the viewport edge"
            );
            pane.cursor = Some(Position { line, excerpt });
            view.diff.focus_code.as_ref().unwrap().focus(window, cx);
            cx.notify();
            line
        })
    });
    draw(&mut cx);
    cx.simulate_keystrokes("enter");
    assert_visible_composer(
        &mut cx,
        &view,
        "Question about the selected lines",
        "Ask question",
    );
    cx.simulate_input("Why was this changed?");
    cx.read(|cx| {
        let draft = view
            .read(cx)
            .review
            .as_ref()
            .unwrap()
            .initial_draft()
            .unwrap();
        assert_eq!(draft.source.anchor, anchor);
        assert_eq!(draft.text, "Why was this changed?");
    });
}

#[gpui::test]
fn showing_inline_after_a_long_range_reveals_the_follow_up_below_a_tall_transcript(
    cx: &mut TestAppContext,
) {
    let (view, mut cx) = view(cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let mut snapshot = (**view.review.as_ref().unwrap().snapshot()).clone();
            snapshot.files[0].hunks[0]
                .lines
                .extend((100..220).map(|number| shelldon::model::Line {
                    old: Some(number),
                    new: Some(number),
                    text: format!("const example_{number} = true;"),
                }));
            let anchor = snapshot.hunk_anchor(0, 0).unwrap();
            let mut review = ReviewState::new(snapshot);
            review.begin_draft(review.pin(anchor).unwrap()).unwrap();
            review
                .set_initial_draft("Why does this change span the whole file?")
                .unwrap();
            let draft = review.initial_draft().unwrap().clone();
            let index = review
                .submit_question(
                    &draft,
                    "An explanation for the changed source.\n".repeat(80),
                )
                .unwrap();
            view.review = Some(review);
            view.source_loaded(None, cx);
            view.show_thread(index, window, cx);
        });
    });
    let (bounds, viewport) =
        assert_visible_composer(&mut cx, &view, "Inline follow-up question", "Reply");
    assert!(
        bounds.size.height > viewport.size.height,
        "the transcript must exceed the viewport"
    );
    cx.simulate_input("Thanks for explaining");
    cx.read(|cx| {
        assert_eq!(
            view.read(cx)
                .review
                .as_ref()
                .unwrap()
                .conversation(0)
                .unwrap()
                .draft,
            "Thanks for explaining"
        )
    });
}

#[gpui::test]
fn overlapping_semantic_excerpts_share_marks_and_file_jumps_reveal_them(cx: &mut TestAppContext) {
    let (view, mut cx) = view(cx);
    let anchor = cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let review = view.review.as_mut().unwrap();
            let snapshot = review.snapshot().clone();
            let groups = demo::semantic(&snapshot);
            let anchor = groups[0].ranges[0];
            review.set_groups(snapshot, groups).unwrap();
            review.set_understood(anchor, true).unwrap();
            view.feature = Feature::Semantic;
            view.diff.invalidate();
            cx.notify();
            anchor
        })
    });
    draw(&mut cx);
    cx.read(|cx| {
        let view = view.read(cx);
        let rows = &view.diff.semantic.cache.as_ref().unwrap().rows;
        assert!(
            rows.iter()
                .any(|row| matches!(row, Row::Fold { range, open: false, .. } if *range == anchor))
        );
    });
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let snapshot = view.review.as_ref().unwrap().snapshot().clone();
            view.jump(snapshot, anchor, cx);
        })
    });
    draw(&mut cx);
    cx.read(|cx| {
        let view = view.read(cx);
        let review = view.review.as_ref().unwrap();
        assert_eq!(view.feature, Feature::Files);
        assert_eq!(review.progress().marked, anchor.end - anchor.start + 1);
        assert_eq!(
            review.row_state(anchor.file, anchor.hunk, anchor.start),
            Some(RowState::Revealed)
        );
        let rows = &view.diff.files.cache.as_ref().unwrap().rows;
        assert!(
            rows.iter()
                .any(|row| matches!(row, Row::Fold { range, open: true, .. } if *range == anchor))
        );
    });
}

#[test]
fn notes_follow_folds_and_inline_is_only_in_one_overlapping_excerpt() {
    let review = review();
    let anchor = Anchor {
        file: 0,
        hunk: 0,
        start: 3,
        end: 8,
    };
    let thread = Anchor {
        start: 5,
        end: 6,
        ..anchor
    };
    let slots = [anchor, anchor];
    let rows = rows::flatten(
        review.snapshot(),
        Some(&slots),
        Some(InlinePlacement {
            range: thread,
            excerpt: 2,
            thread: Some(1),
        }),
        &[(1, thread)],
        |_| RowState::Folded,
    );
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(row, Row::Inline { range, excerpt: 2 } if *range == thread))
            .count(),
        1,
    );
    assert!(rows.windows(2).any(|pair| matches!(pair, [
        Row::Fold { range, excerpt: 1, open: false },
        Row::Thread { range: note, excerpt: 1, .. },
    ] if *range == anchor && *note == thread)));
}

#[gpui::test]
fn same_range_draft_keeps_saved_markers_and_each_thread_hides_only_its_own(
    cx: &mut TestAppContext,
) {
    let (view, mut cx) = view(cx);
    let anchor = Anchor {
        file: 0,
        hunk: 0,
        start: 3,
        end: 5,
    };
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let review = view.review.as_mut().unwrap();
            let snapshot = review.snapshot().clone();
            for (id, question) in ["First question", "Second question"]
                .into_iter()
                .enumerate()
            {
                review.begin_draft(review.pin(anchor).unwrap()).unwrap();
                review.set_initial_draft(question).unwrap();
                let submitted = review.initial_draft().unwrap().clone();
                assert_eq!(
                    review.submit_question(&submitted, "Demo answer").unwrap(),
                    id
                );
            }
            view.ask_range(snapshot, anchor, window, cx);
        });
    });

    for (inline, expected) in [(None, vec![0, 1]), (Some(0), vec![1]), (Some(1), vec![0])] {
        if let Some(index) = inline {
            cx.update(|window, cx| view.update(cx, |view, cx| view.show_thread(index, window, cx)));
        }
        draw(&mut cx);
        cx.read(|cx| {
            let view = view.read(cx);
            let cache = view.diff.files.cache.as_ref().unwrap();
            assert_eq!(cache.key.inline.unwrap().thread, inline);
            let markers = cache
                .rows
                .iter()
                .filter_map(|row| match *row {
                    Row::Thread { range, index, .. } if range == anchor => Some(index),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(markers, expected);
        });
    }
}

#[gpui::test]
fn block_actions_recheck_the_rendered_revision_and_refuse_historical_edits(
    cx: &mut TestAppContext,
) {
    let (view, mut cx) = view(cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let review = view.review.as_mut().unwrap();
            let earlier = review.snapshot().clone();
            let latest = Arc::new(demo::source(&earlier.pr, true));
            let anchor = Anchor::default();
            assert!(!earlier.same_revision(&latest));
            assert!(earlier.resolve(anchor).is_some() && latest.resolve(anchor).is_some());
            review.refresh(latest.clone()).unwrap();
            review.set_understood(anchor, true).unwrap();

            assert!(!view.apply_diff_block_action(&earlier, anchor, BlockAction::ToggleUnderstood));
            assert!(!view.apply_diff_block_action(
                &earlier,
                anchor,
                BlockAction::SetRevealed(true)
            ));
            assert_eq!(
                view.review.as_ref().unwrap().row_state(0, 0, 0),
                Some(RowState::Folded)
            );

            view.jump(earlier, anchor, cx);
            assert!(view.historical.is_some());
            assert!(!view.apply_diff_block_action(&latest, anchor, BlockAction::ToggleUnderstood));
            assert!(!view.apply_diff_block_action(&latest, anchor, BlockAction::SetRevealed(true)));

            view.historical = None;
            assert!(view.apply_diff_block_action(&latest, anchor, BlockAction::SetRevealed(true)));
            assert_eq!(
                view.review.as_ref().unwrap().row_state(0, 0, 0),
                Some(RowState::Revealed)
            );
            assert!(view.apply_diff_block_action(&latest, anchor, BlockAction::ToggleUnderstood));
            assert_eq!(
                view.review.as_ref().unwrap().row_state(0, 0, 0),
                Some(RowState::Unmarked)
            );
        });
    });
}
