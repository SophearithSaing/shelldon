//! Headless tests of the native demo views. The GPUI test scheduler runs demo
//! jobs on a virtual clock, and the accessibility tree gives us rendered state
//! without depending on pixels or installing a display server.

use std::time::Duration;

use gpui::{
    AppContext, Context, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Pixels, PlatformInput,
    Render, Size, TestAppContext, VisualTestContext, Window, px, size,
};
use gpui_component::Root;
use serde_json::Value;
use shelldon::{demo, model::Anchor};

use crate::{
    library::Library,
    workspace::{Feature, Workspace},
};

pub(crate) fn open_view<V: Render + 'static>(
    cx: &mut TestAppContext,
    viewport: Size<Pixels>,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
) -> (Entity<V>, VisualTestContext) {
    // Initialize components without loading or saving the user's appearance.
    cx.update(gpui_component::init);
    let mut view = None;
    let window = cx.open_window(viewport, |window, cx| {
        let child = cx.new(|cx| build(window, cx));
        view = Some(child.clone());
        Root::new(child, window, cx)
    });
    let mut cx = VisualTestContext::from_window(*window, cx);
    cx.simulate_accessibility_activation();
    (view.unwrap(), cx)
}

fn draw(cx: &mut VisualTestContext) -> Value {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let tree = window
            .debug_a11y_tree_json()
            .expect("the headless window should produce an accessibility tree");
        serde_json::from_str(&tree).expect("valid GPUI accessibility tree")
    })
}

fn named<'a>(tree: &'a Value, label: &str) -> Option<&'a Value> {
    tree["nodes"]
        .as_object()?
        .values()
        .map(|node| &node["aria"])
        .find(|aria| aria["label"].as_str() == Some(label))
}

fn required<'a>(tree: &'a Value, label: &str) -> &'a Value {
    named(tree, label).unwrap_or_else(|| panic!("missing accessible control {label:?}"))
}

fn focus_named(cx: &mut VisualTestContext, label: &str) {
    let mut tree = draw(cx);
    required(&tree, label);
    let stops = tree["frame"]["tab_stop_count"].as_u64().unwrap();
    for _ in 0..=stops {
        if let Some(focus) = tree["gpui_focus"].as_str()
            && tree["nodes"][focus]["aria"]["label"].as_str() == Some(label)
        {
            return;
        }
        cx.update(|window, cx| window.focus_next(cx));
        tree = draw(cx);
    }
    panic!("{label:?} is not reachable by keyboard");
}

pub(crate) fn activate(cx: &mut VisualTestContext, label: &str, key: &str) {
    focus_named(cx, label);
    press(cx, key);
}

fn press(cx: &mut VisualTestContext, key: &str) {
    cx.update(|window, cx| {
        let key = Keystroke::parse_with_os(key, cx.platform_info().os).unwrap();
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: key.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
    });
    cx.run_until_parked();
}

pub(crate) fn elapse_demo_job(cx: &mut VisualTestContext) {
    cx.run_until_parked(); // Let the job register its timer first.
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
}

fn demo_pr(number: u64) -> shelldon::model::Pr {
    demo::library()
        .into_iter()
        .find(|pr| pr.key.number == number)
        .expect("demo PR")
}

#[gpui::test]
fn library_renders_demo_preview_at_design_and_minimum_width(cx: &mut TestAppContext) {
    let design = size(px(1440.), px(960.));
    let (_, mut cx) = open_view(cx, design, |window, cx| Library::new(true, window, cx));

    for viewport in [design, size(px(1120.), px(720.))] {
        cx.simulate_resize(viewport);
        let tree = draw(&mut cx);
        assert_eq!(cx.update(|window, _| window.viewport_size()), viewport);
        required(&tree, "Continue review");
    }
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn library_toolbar_uses_window_controls_only_for_linux_client_decorations(cx: &mut TestAppContext) {
    use gpui::{Decorations, Modifiers, MouseButton, Tiling, point};
    use gpui_component::{TITLE_BAR_HEIGHT, window_paddings};

    let minimum = size(px(1120.), px(720.));
    let (_, mut cx) = open_view(cx, minimum, |window, cx| Library::new(true, window, cx));
    let window = cx.update(|window, _| window.window_handle());
    let client = Decorations::Client {
        tiling: Tiling::default(),
    };
    let check_controls = |tree: &Value, client: bool| {
        // GPUI's test window reports itself unmaximized; its native
        // minimize/zoom methods are stubs. Check their accessibility actions.
        for label in ["Minimize", "Maximize", "Restore", "Close"] {
            let mut controls = tree["nodes"]
                .as_object()
                .unwrap()
                .values()
                .map(|node| &node["aria"])
                .filter(|aria| aria["label"] == label);
            let control = controls.next();
            assert_eq!(control.is_some(), client && label != "Restore", "{label}");
            assert!(controls.next().is_none(), "duplicate {label} control");
            if let Some(control) = control {
                assert_eq!(control["role"], "Button", "{label}");
                assert!(
                    control["on_action"]
                        .as_array()
                        .is_some_and(|actions| actions.iter().any(|action| action == "Click")),
                    "{label} should support activation"
                );
            }
        }
    };

    cx.simulate_window_decorations_change(window, Decorations::Server);
    check_controls(&draw(&mut cx), false);
    cx.simulate_window_decorations_change(window, client);
    check_controls(&draw(&mut cx), true);

    let (workspace_tab, close) = cx.update(|window, _| {
        assert_eq!(window.viewport_size(), minimum);
        let padding = window_paddings(window);
        let half_button = TITLE_BAR_HEIGHT / 2.;
        let y = padding.top + half_button;
        (
            // The first workspace is after the wordmark and Pull requests tab.
            point(padding.left + px(400.), y),
            // Close is the rightmost button in the fallback titlebar layout.
            point(
                window.viewport_size().width - padding.right - half_button,
                y,
            ),
        )
    });
    // A small pointer drift must stay a tab click, not start a window drag.
    let drift = workspace_tab + point(px(1.), px(0.));
    cx.simulate_mouse_down(workspace_tab, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(drift, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(drift, MouseButton::Left, Modifiers::none());

    let pr = demo_pr(248);
    let tab = format!("{} #{}: {}", pr.key.repo, pr.key.number, pr.title);
    let workspace = draw(&mut cx);
    assert_eq!(required(&workspace, &tab)["selected"], true);
    required(&workspace, "Overview");
    cx.simulate_click(close, Modifiers::none());
    assert!(
        !cx.windows().contains(&window),
        "Close should close the window"
    );
}

#[gpui::test]
fn demo_workspace_loads_files_and_shares_inline_conversation(cx: &mut TestAppContext) {
    let pr = demo_pr(248);
    let (workspace, mut cx) = open_view(cx, size(px(1440.), px(960.)), |window, cx| {
        Workspace::new(pr, true, window, cx)
    });

    let overview = draw(&mut cx);
    assert_eq!(required(&overview, "Overview")["selected"], true);
    assert_eq!(required(&overview, "Files changed")["selected"], false);
    required(&overview, "Read the changes");

    activate(&mut cx, "Read the changes", "enter");
    let loading = draw(&mut cx);
    assert_eq!(required(&loading, "Files changed")["selected"], true);
    cx.read(|cx| {
        let view = workspace.read(cx);
        assert!(view.loading && view.review.is_none());
    });

    elapse_demo_job(&mut cx);
    draw(&mut cx);
    let snapshot = cx.read(|cx| {
        let view = workspace.read(cx);
        assert!(!view.loading);
        let review = view.review.as_ref().expect("demo source loaded");
        assert_eq!(review.progress().total, 52);
        assert_eq!(review.snapshot().files.len(), 3);
        review.snapshot().clone()
    });

    let (file, diff) = snapshot
        .files
        .iter()
        .enumerate()
        .find(|(_, file)| file.path == "src/auth/refresh.ts")
        .expect("refresh diff");
    let start = diff.hunks[0]
        .lines
        .iter()
        .position(|row| row.old == Some(17) && row.new.is_none())
        .expect("old line 17");
    let anchor = Anchor {
        file,
        hunk: 0,
        start,
        end: start + 2,
    };
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            view.jump(snapshot.clone(), anchor, cx);
            view.ask_range(snapshot, anchor, window, cx);
        })
    });
    draw(&mut cx);
    cx.simulate_input("Why?");
    cx.read(|cx| {
        let review = workspace.read(cx).review.as_ref().unwrap();
        let draft = review.initial_draft().expect("inline question draft");
        assert_eq!(draft.source.anchor, anchor);
        assert_eq!(draft.text, "Why?");
        assert!(review.conversations().is_empty(), "typing isn't submission");
    });

    activate(&mut cx, "Ask question", "space");
    let reply = draw(&mut cx);
    cx.read(|cx| {
        let review = workspace.read(cx).review.as_ref().unwrap();
        let [thread] = review.conversations() else {
            panic!("expected one canonical conversation");
        };
        assert_eq!(thread.source.anchor, anchor);
        assert_eq!(thread.messages.len(), 2);
        assert_eq!(thread.messages[0].text, "Why?");
        assert!(thread.messages[1].text.starts_with("Demo explanation:"));
    });
    assert_eq!(required(&reply, "Expand Conversations")["expanded"], false);

    const INLINE: &str = "Inline follow-up question";
    const PANEL: &str = "Follow-up question in Conversations panel";
    focus_named(&mut cx, INLINE);
    cx.simulate_input("Retry");
    activate(&mut cx, "Open in panel", "space");
    let panel = draw(&mut cx);
    assert_eq!(required(&panel, "Collapse Conversations")["expanded"], true);
    assert_eq!(required(&panel, PANEL)["value"], "Retry");

    focus_named(&mut cx, PANEL);
    cx.simulate_keystrokes("end");
    cx.simulate_input(" when");
    let shared = draw(&mut cx);
    assert_eq!(required(&shared, INLINE)["value"], "Retry when");
    cx.read(|cx| {
        let review = workspace.read(cx).review.as_ref().unwrap();
        assert_eq!(review.conversations().len(), 1);
        assert_eq!(review.conversations()[0].draft, "Retry when");
        assert_eq!(review.conversations()[0].messages.len(), 2);
    });
}

#[gpui::test]
fn demo_study_is_manual_and_can_cancel_retry_and_switch_features(cx: &mut TestAppContext) {
    let (workspace, mut cx) = open_view(cx, size(px(1440.), px(960.)), |window, cx| {
        Workspace::new(demo_pr(248), true, window, cx)
    });

    activate(&mut cx, "Quiz", "enter");
    required(&draw(&mut cx), "Generate quiz");
    cx.read(|cx| assert!(workspace.read(cx).review.is_none()));

    activate(&mut cx, "Generate quiz", "enter");
    elapse_demo_job(&mut cx); // Finish loading source, but not the quiz pass.
    activate(&mut cx, "Cancel", "enter");
    elapse_demo_job(&mut cx);
    required(&draw(&mut cx), "Generate quiz");
    cx.read(|cx| assert!(workspace.read(cx).review.as_ref().unwrap().quiz().is_none()));

    activate(&mut cx, "Generate quiz", "enter");
    elapse_demo_job(&mut cx);
    let first = cx.read(|cx| {
        let review = workspace.read(cx).review.as_ref().unwrap();
        let quiz = review.quiz().expect("explicit generation finished");
        assert_eq!(quiz.questions().len(), 5);
        quiz.questions()[0].clone()
    });
    // Radio groups expose one tab stop and use arrows for the other choices.
    focus_named(&mut cx, &first.choices[0]);
    if first.correct == 0 {
        press(&mut cx, "space");
    } else {
        for _ in 0..first.correct {
            press(&mut cx, "down");
        }
    }
    assert_eq!(
        required(&draw(&mut cx), &first.choices[first.correct])["selected"],
        true
    );
    activate(&mut cx, "Check answer", "enter");
    let citation = "View source · refresh.ts:18";
    required(&draw(&mut cx), citation);
    activate(&mut cx, citation, "enter");
    assert_eq!(required(&draw(&mut cx), "Files changed")["selected"], true);

    activate(&mut cx, "Semantic review", "enter");
    required(&draw(&mut cx), "Generate semantic review");
    activate(&mut cx, "Generate semantic review", "enter");
    elapse_demo_job(&mut cx);
    let group = "Recover after a failed refresh";
    activate(&mut cx, group, "enter");
    let semantic = draw(&mut cx);
    assert_eq!(required(&semantic, group)["selected"], true);
    required(&semantic, "Full file");

    activate(&mut cx, "Quiz", "enter");
    required(&draw(&mut cx), citation);
    cx.read(|cx| {
        let review = workspace.read(cx).review.as_ref().unwrap();
        assert_eq!(review.semantic().unwrap().groups().len(), 3);
        assert_eq!(review.quiz().unwrap().score().correct, 1);
        assert_eq!(review.progress().marked, 0, "study doesn't mark code read");
    });
}

#[gpui::test]
fn overview_only_demo_pr_does_not_offer_or_load_review_features(cx: &mut TestAppContext) {
    let pr = demo_pr(247);
    let (workspace, mut cx) = open_view(cx, size(px(1120.), px(720.)), |window, cx| {
        Workspace::new(pr, true, window, cx)
    });

    let tree = draw(&mut cx);
    assert_eq!(required(&tree, "Overview")["selected"], true);
    for unavailable in [
        "Files changed",
        "Quiz",
        "Semantic review",
        "Read the changes",
    ] {
        assert!(
            named(&tree, unavailable).is_none(),
            "unexpected {unavailable:?}"
        );
    }

    cx.update(|_, cx| workspace.update(cx, |view, cx| view.open_files(None, cx)));
    draw(&mut cx);
    cx.read(|cx| {
        let view = workspace.read(cx);
        assert_eq!(view.feature, Feature::Overview);
        assert!(!view.loading && view.review.is_none());
    });
}
