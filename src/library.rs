use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

use gpui::{
    AnyElement, Context, Decorations, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    KeyBinding, MouseButton, Role, ScrollHandle, ScrollStrategy, SharedString, Stateful,
    Subscription, UniformListScrollHandle, Window, actions, div, point, prelude::*, px, relative,
    transparent_black, uniform_list,
};
use gpui_component::{
    ActiveTheme, TitleBar,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement,
    tooltip::Tooltip,
};
use shelldon::{agent, demo, model::*, repository};

use crate::{
    diff::code,
    theme::{
        self, MONO_FONT, MaterialIcon as Icon, Palette, STATUS_BAR_HEIGHT, WORKSPACE_BAR_HEIGHT,
    },
    workspace::{MetadataObservations, Workspace},
};

actions!(
    pr_library,
    [FocusSearch, PreviousPr, NextPr, OpenPr, DismissImport]
);

const NAV_WIDTH: f32 = 200.;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Scope {
    #[default]
    All,
    Open,
    Merged,
    Closed,
}

impl Scope {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Open => "Open",
            Self::Merged => "Merged",
            Self::Closed => "Closed",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::All => Icon::Inbox,
            Self::Open => Icon::Merge,
            Self::Merged => Icon::CheckCircle,
            Self::Closed => Icon::Close,
        }
    }

    fn matches(self, pr: &Pr) -> bool {
        self == Self::All || pr.state.eq_ignore_ascii_case(self.label())
    }
}

fn matches_query(pr: &Pr, repo: Option<&str>, scope: Scope, query: &str) -> bool {
    if !scope.matches(pr) || !repo.is_none_or(|repo| pr.key.repo == repo) {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    let fields = format!(
        "{} {} #{} {}",
        pr.title.to_lowercase(),
        pr.key.repo.to_lowercase(),
        pr.key.number,
        pr.author.to_lowercase(),
    );
    query.split_whitespace().all(|word| fields.contains(word))
}

fn keep_selection(previous: Option<&PrKey>, results: &[usize], prs: &[Pr]) -> Option<PrKey> {
    previous
        .filter(|key| results.iter().any(|&index| &prs[index].key == *key))
        .cloned()
        .or_else(|| results.first().map(|&index| prs[index].key.clone()))
}

struct Tab {
    key: PrKey,
    view: Entity<Workspace>,
    focus: FocusHandle,
    _metadata: Subscription,
}

struct Excerpt {
    head: String,
    path: String,
    lines: Vec<Line>,
}

impl Excerpt {
    fn from_snapshot(snapshot: &Snapshot) -> Option<Self> {
        let demo = is_walkthrough(&snapshot.pr);
        let (file, hunk) = snapshot.files.iter().find_map(|file| {
            file.hunks
                .iter()
                .find(|hunk| !hunk.lines.is_empty())
                .map(|hunk| (file, hunk))
        })?;
        let first_change = hunk
            .lines
            .iter()
            .position(|line| line.old.is_none() || line.new.is_none())
            .unwrap_or_default();
        // The demo screenshot centers the excerpt on refreshSession, rather than
        // the earlier module-scope declaration in the same hunk.
        let start = if demo {
            hunk.lines
                .iter()
                .position(|line| line.text.contains("function refreshSession("))
                .unwrap_or(first_change.saturating_sub(1))
        } else {
            first_change.saturating_sub(1)
        };
        Some(Self {
            head: snapshot.pr.head.clone(),
            path: file.path.clone(),
            lines: hunk.lines.iter().skip(start).take(10).cloned().collect(),
        })
    }
}

fn is_walkthrough(pr: &Pr) -> bool {
    pr.key.repo == "acme/platform" && pr.key.number == 248
}

pub struct Library {
    demo: bool,
    harness: String,
    prs: Vec<Pr>,
    results: Vec<usize>,
    selected: Option<PrKey>,
    scope: Scope,
    repo: Option<String>,
    query: String,
    search: Entity<InputState>,
    import_input: Entity<InputState>,
    list_focus: FocusHandle,
    result_scroll: UniformListScrollHandle,
    preview_scroll: ScrollHandle,
    tab_scroll: ScrollHandle,
    excerpts: HashMap<PrKey, Excerpt>,
    metadata: HashMap<PrKey, Rc<MetadataObservations>>,
    tabs: Vec<Tab>,
    active: Option<PrKey>,
    loading: bool,
    load_error: Option<String>,
    importing: bool,
    import_open: bool,
    import_error: Option<String>,
    saving: bool,
    save_pending: bool,
    save_error: Option<String>,
    _inputs: [Subscription; 2],
}

impl Library {
    pub fn new(demo_mode: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.bind_keys([
            KeyBinding::new("/", FocusSearch, Some("ShelldonLibrary && !Input")),
            KeyBinding::new("up", PreviousPr, Some("ShelldonLibrary && !Input")),
            KeyBinding::new("down", NextPr, Some("ShelldonLibrary && !Input")),
            KeyBinding::new("up", PreviousPr, Some("ShelldonSearch > Input")),
            KeyBinding::new("down", NextPr, Some("ShelldonSearch > Input")),
            KeyBinding::new("enter", OpenPr, Some("ShelldonResults")),
            KeyBinding::new("escape", DismissImport, Some("ShelldonImport")),
            KeyBinding::new("escape", DismissImport, Some("ShelldonImport > Input")),
        ]);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search pull requests…"));
        let import_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://github.com/owner/repo/pull/123")
        });
        let inputs = [
            cx.subscribe_in(
                &search,
                window,
                |this, input, event, window, cx| match event {
                    InputEvent::Change => {
                        let query = input.read(cx).value().trim().to_lowercase();
                        if this.query != query {
                            this.query = query;
                            this.update_results(false, true);
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => this.open_selected(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &import_input,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::Change => {
                        if this.import_error.take().is_some() {
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => this.start_import(window, cx),
                    _ => {}
                },
            ),
        ];
        let list_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        window.focus(&list_focus, cx);
        let mut library = Self {
            demo: demo_mode,
            harness: if demo_mode {
                "Local harness".into()
            } else {
                agent::name()
            },
            prs: if demo_mode {
                demo::library()
            } else {
                Vec::new()
            },
            results: Vec::new(),
            selected: None,
            scope: Scope::All,
            repo: None,
            query: String::new(),
            search,
            import_input,
            list_focus,
            result_scroll: UniformListScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            tab_scroll: ScrollHandle::new(),
            excerpts: HashMap::new(),
            metadata: HashMap::new(),
            tabs: Vec::new(),
            active: None,
            loading: false,
            load_error: None,
            importing: false,
            import_open: false,
            import_error: None,
            saving: false,
            save_pending: false,
            save_error: None,
            _inputs: inputs,
        };
        if demo_mode {
            library.update_results(false, false);
            // The library reference starts with two existing workspace tabs.
            for pr in library.prs.iter().take(2).cloned().collect::<Vec<_>>() {
                if is_walkthrough(&pr) {
                    library.remember_excerpt(&demo::source(&pr, false));
                }
                let tab = library.create_tab(pr, window, cx);
                library.tabs.push(tab);
            }
        } else {
            library.load_index(window, cx);
        }
        library
    }

    fn load_index(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.load_error = None;
        let task = cx.background_spawn(async { repository::load_index() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.loading = false;
                match result {
                    Ok(mut prs) => {
                        prs.sort_by(|left, right| right.updated.cmp(&left.updated));
                        this.prs = prs;
                        this.update_results(false, false);
                    }
                    Err(error) => this.load_error = Some(error_detail(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn update_results(&mut self, keep: bool, restart: bool) {
        self.results = self
            .prs
            .iter()
            .enumerate()
            .filter(|(_, pr)| matches_query(pr, self.repo.as_deref(), self.scope, &self.query))
            .map(|(index, _)| index)
            .collect();
        let next = keep_selection(
            self.selected.as_ref().filter(|_| keep),
            &self.results,
            &self.prs,
        );
        if next != self.selected {
            self.preview_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.selected = next;
        if restart && !self.results.is_empty() {
            self.result_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn select(&mut self, index: usize) {
        let Some(&pr_index) = self.results.get(index) else {
            return;
        };
        let key = &self.prs[pr_index].key;
        if self.selected.as_ref() != Some(key) {
            self.selected = Some(key.clone());
            self.preview_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.result_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
    }

    fn move_selection(&mut self, direction: isize, cx: &mut Context<Self>) {
        let current = self
            .results
            .iter()
            .position(|&index| Some(&self.prs[index].key) == self.selected.as_ref())
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(direction)
            .min(self.results.len().saturating_sub(1));
        self.select(next);
        cx.notify();
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.selected.clone() {
            self.open_workspace(key, false, None, window, cx);
        }
    }

    fn observations(&mut self, key: &PrKey) -> &Rc<MetadataObservations> {
        self.metadata.entry(key.clone()).or_default()
    }

    fn create_tab(&mut self, pr: Pr, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let key = pr.key.clone();
        let metadata = Rc::clone(self.observations(&key));
        let view = cx.new(|cx| {
            Workspace::new(pr, self.demo, window, cx).with_metadata_observations(metadata)
        });
        let metadata = cx.subscribe_in(&view, window, |this, view, pr: &Pr, window, cx| {
            if this.upsert(pr.clone(), view.read(cx).snapshot()) && !this.demo {
                this.save_index(window, cx);
            }
            cx.notify();
        });
        Tab {
            key,
            view,
            focus: cx.focus_handle().tab_index(0).tab_stop(false),
            _metadata: metadata,
        }
    }

    fn remember_excerpt(&mut self, snapshot: &Snapshot) {
        if let Some(excerpt) = Excerpt::from_snapshot(snapshot) {
            self.excerpts.insert(snapshot.pr.key.clone(), excerpt);
        } else {
            self.excerpts.remove(&snapshot.pr.key);
        }
    }

    fn open_workspace(
        &mut self,
        key: PrKey,
        files: bool,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pr) = self.prs.iter().find(|pr| pr.key == key).cloned() else {
            return;
        };
        let index = if let Some(index) = self.tabs.iter().position(|tab| tab.key == key) {
            index
        } else {
            let tab = self.create_tab(pr.clone(), window, cx);
            self.tabs.push(tab);
            self.tabs.len() - 1
        };
        let tab = &self.tabs[index];
        match path {
            Some(path) => tab
                .view
                .update(cx, |workspace, cx| workspace.open_preview(&pr, path, cx)),
            None if files => tab
                .view
                .update(cx, |workspace, cx| workspace.open_files(None, cx)),
            None => {}
        }
        self.tab_scroll.scroll_to_item(index + 1);
        window.focus(&tab.focus, cx);
        self.active = Some(key);
        cx.notify();
    }

    fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = None;
        self.tab_scroll.scroll_to_item(0);
        window.focus(&self.list_focus, cx);
        cx.notify();
    }

    fn close_tab(&mut self, key: &PrKey, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.retain(|tab| &tab.key != key);
        if self.active.as_ref() == Some(key) {
            self.go_home(window, cx);
        }
        cx.notify();
    }

    fn upsert(&mut self, pr: Pr, source: Option<&Snapshot>) -> bool {
        if let Some(source) = source.filter(|source| source.pr == pr) {
            self.remember_excerpt(source);
        } else {
            // Metadata-only imports cannot confirm the diff's base revision,
            // even if the head is unchanged. Leave the open workspace pinned
            // and wait for a matching source load before showing an excerpt.
            self.excerpts.remove(&pr.key);
        }
        if let Some(previous) = self.prs.iter_mut().find(|item| item.key == pr.key) {
            if *previous == pr {
                return false;
            }
            *previous = pr;
        } else {
            self.prs.push(pr);
        }
        if !self.demo {
            self.prs
                .sort_by(|left, right| right.updated.cmp(&left.updated));
        }
        self.update_results(true, false);
        true
    }

    fn apply_import(&mut self, pr: Pr, observation: u64) -> bool {
        if !self.observations(&pr.key).publish(observation) {
            return false;
        }
        self.upsert(pr, None);
        true
    }

    fn can_import(&self) -> bool {
        !self.demo && !self.loading && self.load_error.is_none()
    }

    fn show_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_import() {
            self.import_open = true;
            self.preview_scroll.set_offset(point(px(0.), px(0.)));
            window.focus(&self.import_input.focus_handle(cx), cx);
            cx.notify();
        }
    }

    fn dismiss_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.importing && self.import_open {
            self.import_open = false;
            self.import_error = None;
            window.focus(&self.list_focus, cx);
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    fn start_import(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.can_import() || !self.import_open || self.importing {
            return;
        }
        let input = self.import_input.read(cx).value().trim().to_owned();
        if input.is_empty() {
            self.import_error = Some("Enter a pull request URL or owner/repo#number.".into());
            cx.notify();
            return;
        }
        let key = match repository::parse_pr(&input) {
            Ok(key) => key,
            Err(error) => {
                self.import_error = Some(error_detail(&error));
                cx.notify();
                return;
            }
        };
        let observation = self.observations(&key).start();
        self.importing = true;
        self.import_error = None;
        let task = cx.background_spawn(async move { repository::metadata(&key) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.importing = false;
                match result {
                    Ok(pr) => {
                        let key = pr.key.clone();
                        let applied = this.apply_import(pr, observation);
                        this.scope = Scope::All;
                        this.repo = None;
                        this.query.clear();
                        this.search
                            .update(cx, |input, cx| input.replace_all("", window, cx));
                        this.import_input
                            .update(cx, |input, cx| input.replace_all("", window, cx));
                        this.update_results(false, false);
                        if let Some(index) = this
                            .results
                            .iter()
                            .position(|&index| this.prs[index].key == key)
                        {
                            this.select(index);
                        }
                        this.import_open = false;
                        if this.active.is_none() {
                            window.focus(&this.list_focus, cx);
                        }
                        if applied {
                            this.save_index(window, cx);
                        }
                    }
                    Err(error) => this.import_error = Some(error_detail(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn paste_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.import_input
                .update(cx, |input, cx| input.replace_all(text.trim(), window, cx));
            window.focus(&self.import_input.focus_handle(cx), cx);
        } else {
            self.import_error = Some("The clipboard does not contain text.".into());
            cx.notify();
        }
    }

    fn save_index(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        if self.saving {
            self.save_pending = true;
            return;
        }
        self.saving = true;
        self.save_error = None;
        let prs = self.prs.clone();
        let task = cx.background_spawn(async move { repository::save_index(&prs) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                this.save_error = result.err().as_ref().map(error_detail);
                if std::mem::take(&mut this.save_pending) {
                    this.save_index(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn error_detail(error: &anyhow::Error) -> String {
    // Display bounded, plain text rather than letting a process diagnostic
    // overwhelm the inspector or render terminal control characters.
    format!("{error:#}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|character| !character.is_control())
        .take(500)
        .collect()
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let workspace = self
            .active
            .as_ref()
            .and_then(|key| self.tabs.iter().find(|tab| &tab.key == key));
        div()
            .id("shelldon-app")
            .tab_group()
            .when(workspace.is_none(), |view| {
                view.key_context("ShelldonLibrary")
                    .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                        window.focus(&this.search.focus_handle(cx), cx);
                    }))
                    .on_action(cx.listener(|this, _: &PreviousPr, window, cx| {
                        if this.import_open && this.import_input.focus_handle(cx).is_focused(window)
                        {
                            cx.propagate();
                        } else {
                            this.move_selection(-1, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &NextPr, window, cx| {
                        if this.import_open && this.import_input.focus_handle(cx).is_focused(window)
                        {
                            cx.propagate();
                        } else {
                            this.move_selection(1, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &DismissImport, window, cx| {
                        this.dismiss_import(window, cx);
                    }))
            })
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family(theme::SANS_FONT)
            .text_size(px(13.))
            .text_color(p.ink)
            .bg(p.paper)
            .child(self.toolbar(window, p, cx))
            .map(|shell| match workspace {
                Some(tab) => shell.child(
                    div()
                        .id("workspace-content")
                        .track_focus(&tab.focus)
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .child(tab.view.clone()),
                ),
                None => shell
                    .child(self.library_body(window, p, cx))
                    .child(self.status(p, cx)),
            })
    }
}

impl Library {
    fn toolbar(&self, window: &Window, p: &'static Palette, cx: &mut Context<Self>) -> AnyElement {
        let client_decorated = cfg!(target_os = "linux")
            && matches!(window.window_decorations(), Decorations::Client { .. });
        let mode = cx.theme().mode;
        let home = self.active.is_none();
        let mut tabs = div()
            .id("workspace-tabs")
            .role(Role::TabList)
            .aria_label("Workspaces")
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .items_stretch()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        tabs = tabs.child(
            tab_surface(home, p)
                .when(client_decorated, toolbar_controls)
                .child(
                    control("library-tab", "Pull requests", p)
                        .role(Role::Tab)
                        .aria_selected(home)
                        .h_full()
                        .px(px(14.))
                        .gap(px(8.))
                        .rounded(px(0.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(home, |tab| tab.text_color(p.accent))
                        .child(Icon::ListAlt.render(px(15.), if home { p.accent } else { p.muted }))
                        .child("Pull requests")
                        .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx))),
                ),
        );
        for tab in &self.tabs {
            let Some(pr) = self.prs.iter().find(|pr| pr.key == tab.key) else {
                continue;
            };
            let active = self.active.as_ref() == Some(&tab.key);
            let title = if self.demo && is_walkthrough(pr) {
                "Session refresh".to_owned()
            } else if self.demo {
                pr.title
                    .split_whitespace()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                pr.title.clone()
            };
            let tooltip: SharedString =
                format!("{} #{}: {}", tab.key.repo, tab.key.number, pr.title).into();
            let label = tooltip.clone();
            let open_key = tab.key.clone();
            let close_key = tab.key.clone();
            tabs = tabs.child(
                tab_surface(active, p)
                    .when(client_decorated, toolbar_controls)
                    .w(px(203.))
                    .child(
                        control(pr_id("tab", &tab.key), label, p)
                            .role(Role::Tab)
                            .aria_selected(active)
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pl(px(12.))
                            .gap(px(8.))
                            .rounded(px(0.))
                            .text_color(if active { p.accent } else { p.muted })
                            .child(
                                Icon::Merge
                                    .render(px(14.), if active { p.accent } else { p.muted }),
                            )
                            .child(mono(format!("#{}", tab.key.number)).flex_none())
                            .child(div().min_w_0().truncate().child(title))
                            .tooltip(move |window, cx| {
                                Tooltip::new(tooltip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_workspace(open_key.clone(), false, None, window, cx)
                            })),
                    )
                    .child(
                        div().flex_none().pr(px(8.)).child(
                            theme::icon_button(
                                pr_id("close-tab", &tab.key),
                                Icon::Close,
                                format!("Close {} #{} workspace", tab.key.repo, tab.key.number),
                                p,
                            )
                            .size(px(24.))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.close_tab(&close_key, window, cx);
                                },
                            )),
                        ),
                    ),
            );
        }
        let (theme_icon, theme_label) = if mode.is_dark() {
            (Icon::LightMode, "Switch to light appearance")
        } else {
            (Icon::DarkMode, "Switch to dark appearance")
        };
        let toolbar = div()
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(NAV_WIDTH))
                    .flex_none()
                    .h_full()
                    .when(client_decorated, toolbar_controls)
                    .child(
                        control("library-home", "Shelldon home", p)
                            .size_full()
                            .rounded(px(0.))
                            .pl(px(16.))
                            .border_r_1()
                            .border_color(p.border)
                            .child(theme::wordmark(mode))
                            .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx))),
                    ),
            )
            .child(tabs.horizontal_scrollbar(&self.tab_scroll))
            // Keep a drag target even when open tabs fill the scroll area.
            .when(client_decorated, |row| {
                row.child(div().w(WORKSPACE_BAR_HEIGHT).flex_none())
            })
            .child(
                hrow(12.)
                    .flex_none()
                    .when(client_decorated, |row| toolbar_controls(row.h_full()))
                    .px(px(16.))
                    .child(
                        hrow(7.)
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .child(Icon::Circle.render(px(8.), p.accent))
                            .child(div().max_w(px(130.)).truncate().child(self.harness.clone())),
                    )
                    .when(self.demo, |row| {
                        row.child(
                            div()
                                .px(px(4.))
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.muted)
                                .child("Demo"),
                        )
                    })
                    .when(home && self.can_import(), |row| {
                        row.child(theme::button("import-toolbar", "Import PR", p).on_click(
                            cx.listener(|this, _, window, cx| this.show_import(window, cx)),
                        ))
                    })
                    .child(
                        theme::icon_button("appearance", theme_icon, theme_label, p)
                            .on_click(|_, _, cx| theme::toggle(cx)),
                    )
                    .child(Icon::Person.render(px(15.), p.accent)),
            );
        if client_decorated {
            // TitleBar's middle flex item has an automatic minimum width.
            // Don't let the toolbar's intrinsic width push out its controls.
            let toolbar = toolbar.h_full().flex_1().min_w_0().w_0();
            TitleBar::new()
                .h(WORKSPACE_BAR_HEIGHT)
                .pl(px(0.))
                .bg(p.surface)
                .border_color(p.border)
                .text_color(p.ink)
                .child(toolbar)
                .into_any_element()
        } else {
            toolbar
                .h(WORKSPACE_BAR_HEIGHT)
                .flex_none()
                .bg(p.surface)
                .border_b_1()
                .border_color(p.border)
                .into_any_element()
        }
    }

    fn library_body(&self, window: &Window, p: &'static Palette, cx: &mut Context<Self>) -> Div {
        let results_width = (f32::from(window.viewport_size().width) * 0.33).clamp(366., 510.);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(self.navigation(p, cx))
            .child(self.results_pane(results_width, p, cx))
            .child(self.preview(p, cx))
    }

    fn navigation(&self, p: &'static Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let repos = self
            .prs
            .iter()
            .map(|pr| &pr.key.repo)
            .collect::<BTreeSet<_>>();
        let scopes = [Scope::All, Scope::Open, Scope::Merged, Scope::Closed];
        let mut navigation = div()
            .id("library-navigation")
            .role(Role::Navigation)
            .aria_label("Filter pull requests")
            .w(px(NAV_WIDTH))
            .flex_none()
            .min_h_0()
            .px(px(10.))
            .pt(px(18.))
            .pb(px(12.))
            .bg(p.canvas)
            .border_r_1()
            .border_color(p.border)
            .child(
                div()
                    .id("library-navigation-title")
                    .role(Role::Heading)
                    .px(px(10.))
                    .pb(px(17.))
                    .text_size(px(17.))
                    .font_weight(FontWeight::BOLD)
                    .child("Pull requests"),
            );
        for scope in scopes {
            if scope == Scope::Closed
                && self.scope != Scope::Closed
                && (self.demo || !self.prs.iter().any(|pr| scope.matches(pr)))
            {
                continue;
            }
            let count = self
                .prs
                .iter()
                .filter(|pr| {
                    scope.matches(pr) && self.repo.as_ref().is_none_or(|repo| repo == &pr.key.repo)
                })
                .count();
            navigation = navigation.child(
                nav_item(
                    (ElementId::from("scope"), scope.label()),
                    scope.label(),
                    scope.icon(),
                    self.scope == scope,
                    Some(count),
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.scope = scope;
                    this.update_results(false, true);
                    cx.notify();
                })),
            );
        }
        navigation
            .child(
                div()
                    .pt(px(25.))
                    .pb(px(6.))
                    .px(px(10.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child("Repositories"),
            )
            .child(
                nav_item(
                    "all-repositories",
                    "All repositories",
                    Icon::ViewList,
                    self.repo.is_none(),
                    None,
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.repo = None;
                    this.update_results(false, true);
                    cx.notify();
                })),
            )
            .children(repos.into_iter().map(|repo| {
                let repo = repo.clone();
                nav_item(
                    (
                        ElementId::from("repository"),
                        SharedString::from(repo.clone()),
                    ),
                    repo_name(&repo),
                    Icon::FolderCode,
                    self.repo.as_ref() == Some(&repo),
                    None,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.repo = Some(repo.clone());
                    this.update_results(false, true);
                    cx.notify();
                }))
            }))
            .overflow_y_scrollbar()
    }

    fn results_pane(&self, width: f32, p: &'static Palette, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .border_r_1()
            .border_color(p.border)
            .child(
                hrow(0.)
                    .id("library-search")
                    .key_context("ShelldonSearch")
                    .h(px(58.))
                    .flex_none()
                    .px(px(16.))
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        Input::new(&self.search)
                            .aria_label("Search pull requests")
                            .prefix(Icon::Search.render(px(15.), p.muted))
                            .suffix(keycap("/", p))
                            .bg(p.canvas)
                            .border_color(p.border)
                            .text_size(px(12.)),
                    ),
            )
            .child(
                hrow(0.)
                    .h(px(30.))
                    .flex_none()
                    .justify_between()
                    .px(px(18.))
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .bg(p.canvas)
                    .border_b_1()
                    .border_color(p.border)
                    .child(format!(
                        "{} {}",
                        self.results.len(),
                        if self.results.len() == 1 {
                            "result"
                        } else {
                            "results"
                        }
                    ))
                    .child("Newest first"),
            )
            .child(
                div()
                    .id("library-results")
                    .key_context("ShelldonResults")
                    .role(Role::List)
                    .aria_label("Pull request results")
                    .track_focus(&self.list_focus)
                    .on_action(cx.listener(|this, _: &OpenPr, window, cx| {
                        this.open_selected(window, cx);
                    }))
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(self.results.is_empty(), |list| {
                        list.child(empty_message(
                            if self.loading {
                                "Loading pull requests…"
                            } else if self.load_error.is_some() {
                                "Library unavailable"
                            } else if self.prs.is_empty() {
                                "No pull requests yet"
                            } else {
                                "No pull requests match"
                            },
                            p,
                        ))
                    })
                    .when(!self.results.is_empty(), |list| {
                        list.child(
                            uniform_list(
                                "pr-rows",
                                self.results.len(),
                                cx.processor(
                                    move |this, range: std::ops::Range<usize>, window, cx| {
                                        range
                                            .map(|index| this.pr_row(index, window, p, cx))
                                            .collect()
                                    },
                                ),
                            )
                            .size_full()
                            .track_scroll(&self.result_scroll),
                        )
                    }),
            )
    }

    fn pr_row(
        &self,
        index: usize,
        window: &Window,
        p: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pr = &self.prs[self.results[index]];
        let key = pr.key.clone();
        let selected = self.selected.as_ref() == Some(&key);
        let focus =
            selected && self.list_focus.is_focused(window) && window.last_input_was_keyboard();
        let title: SharedString = pr.title.clone().into();
        div()
            .id(pr_id("result", &key))
            .role(Role::ListItem)
            .aria_label(format!("{} #{}: {}", key.repo, key.number, pr.title))
            .aria_selected(selected)
            .relative()
            .h(px(96.))
            .w_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.))
            .border_b_1()
            .border_color(p.border)
            .px(px(17.))
            .cursor_pointer()
            .bg(if selected { p.navigation } else { p.paper })
            .when(!selected, |row| row.hover(|style| style.bg(p.canvas)))
            .when(selected, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(2.))
                        .bg(p.accent),
                )
            })
            .when(focus, |row| {
                row.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .bottom(px(2.))
                        .left(px(4.))
                        .right(px(2.))
                        .border_1()
                        .border_color(p.accent)
                        .rounded(px(3.)),
                )
            })
            .child(
                hrow(7.)
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .child(state_icon(pr).render(px(14.), state_color(pr, p)))
                    .child(div().min_w_0().truncate().child(repo_name(&pr.key.repo)))
                    .child(mono(format!("#{}", key.number)).flex_none())
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .child(display_updated(&pr.updated)),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(title.clone()),
            )
            .child(
                hrow(8.)
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .child(div().min_w_0().truncate().child(pr.author.clone()))
                    .child("·")
                    .child(pr.state.clone())
                    .child(div().ml_auto().flex_none().child(changes(
                        pr.additions,
                        pr.deletions,
                        p,
                    ))),
            )
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    // Rows are virtualized; the key detects changes to the visible
                    // list before a pending pointer event is delivered.
                    if this.results.get(index).map(|&i| &this.prs[i].key) != Some(&key) {
                        return;
                    }
                    this.select(index);
                    window.focus(&this.list_focus, cx);
                    if event.click_count() > 1 {
                        this.open_selected(window, cx);
                    }
                    cx.notify();
                }),
            )
    }
}

fn hrow(gap: f32) -> Div {
    div().flex().items_center().gap(px(gap))
}

fn mono(text: impl Into<SharedString>) -> Div {
    div().font_family(MONO_FONT).child(text.into())
}

fn repo_name(repo: &str) -> String {
    repo.replace('/', " / ")
}

fn display_updated(updated: &str) -> String {
    if updated.is_empty() {
        return "—".into();
    }
    updated
        .split_once('T')
        .filter(|(date, time)| date.len() == 10 && time.ends_with('Z'))
        .map_or(updated, |(date, _)| date)
        .to_owned()
}

fn state_icon(pr: &Pr) -> Icon {
    if Scope::Open.matches(pr) {
        Icon::Merge
    } else if Scope::Merged.matches(pr) {
        Icon::CheckCircle
    } else {
        Icon::Close
    }
}

fn state_color(pr: &Pr, p: &Palette) -> gpui::Hsla {
    if Scope::Closed.matches(pr) {
        p.muted
    } else {
        p.accent
    }
}

fn pr_id(part: &'static str, key: &PrKey) -> ElementId {
    (
        ElementId::from(part),
        SharedString::from(format!("{}#{}", key.repo, key.number)),
    )
        .into()
}

fn changes(additions: usize, deletions: usize, p: &Palette) -> Div {
    hrow(8.)
        .text_size(px(11.))
        .font_family(MONO_FONT)
        .child(div().text_color(p.success).child(format!("+{additions}")))
        .child(div().text_color(p.error).child(format!("−{deletions}")))
}

fn control(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: &'static Palette,
) -> Stateful<Div> {
    control_base(id, label)
        .hover(|style| style.bg(p.canvas))
        .focus_visible(|style| style.border_color(p.accent))
}

fn control_base(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    hrow(0.)
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .cursor_pointer()
        .rounded(px(4.))
        .border_1()
        .border_color(transparent_black())
}

fn toolbar_controls(area: Div) -> Div {
    // Let child controls take focus and record the press, but don't let the
    // title bar see it as the start of a drag or double-click.
    area.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
}

fn primary(id: &'static str, label: &'static str, p: &'static Palette) -> Stateful<Div> {
    control_base(id, label)
        .h(px(32.))
        .flex_none()
        .px(px(12.))
        .gap(px(8.))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(p.accent)
        .text_color(p.on_accent)
        .hover(|style| style.bg(p.accent_hover))
        .active(|style| style.bg(p.accent_pressed))
        .focus_visible(|style| style.border_color(p.ink))
}

fn tab_surface(active: bool, p: &Palette) -> Div {
    hrow(0.)
        .flex_none()
        .h_full()
        .border_t_1()
        .border_r_1()
        .border_color(if active { p.accent } else { p.border })
        .bg(if active { p.paper } else { p.surface })
}

fn nav_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Icon,
    selected: bool,
    count: Option<usize>,
    p: &'static Palette,
) -> Stateful<Div> {
    let label = label.into();
    let tint = if selected { p.accent } else { p.ink };
    control_base(id, label.clone())
        .aria_selected(selected)
        .h(px(35.))
        .w_full()
        .px(px(10.))
        .gap(px(9.))
        .text_color(tint)
        .focus_visible(|style| style.border_color(p.accent))
        .when(selected, |item| {
            item.bg(p.navigation)
                .hover(|style| style.bg(p.navigation))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!selected, |item| item.hover(|style| style.bg(p.surface)))
        .child(icon.render(px(15.), tint))
        .child(div().min_w_0().flex_1().truncate().child(label.clone()))
        .when_some(count, |item, count| {
            item.child(
                div()
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .child(count.to_string()),
            )
        })
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

fn keycap(label: &'static str, p: &Palette) -> Div {
    hrow(0.)
        .justify_center()
        .flex_none()
        .min_w(px(16.))
        .h(px(16.))
        .rounded(px(3.))
        .border_1()
        .border_color(p.border)
        .bg(p.paper)
        .text_color(p.muted)
        .text_size(px(10.))
        .font_family(MONO_FONT)
        .child(label)
}

fn empty_message(label: &'static str, p: &Palette) -> Div {
    div()
        .px(px(18.))
        .py(px(24.))
        .text_color(p.muted)
        .child(label)
}

impl Library {
    fn preview(&self, p: &'static Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let pr = self
            .selected
            .as_ref()
            .and_then(|key| self.prs.iter().find(|pr| &pr.key == key));
        let mut pane = div()
            .id("library-preview")
            .role(Role::Region)
            .aria_label("Pull request preview")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(p.paper);
        if self.import_open {
            return pane.child(self.import_form(p, cx));
        }
        let Some(pr) = pr else {
            let (icon, title, detail) = if self.loading {
                (
                    Icon::Refresh,
                    "Loading your library",
                    "Reading your locally cached pull requests.",
                )
            } else if self.load_error.is_some() {
                (
                    Icon::Inbox,
                    "Couldn't read your library",
                    "Your index hasn't been changed. Fix the issue and retry.",
                )
            } else if self.prs.is_empty() {
                (
                    Icon::Inbox,
                    "Your review desk is empty",
                    "Import a GitHub pull request to preview it here and start a review.",
                )
            } else {
                (
                    Icon::Search,
                    "No pull request selected",
                    "Change your search or filters to find a pull request.",
                )
            };
            return pane.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .px(px(24.))
                    .text_center()
                    .child(
                        hrow(0.)
                            .justify_center()
                            .size(px(48.))
                            .rounded(px(8.))
                            .bg(p.canvas)
                            .child(icon.render(px(23.), p.accent)),
                    )
                    .child(
                        div()
                            .id("empty-preview-title")
                            .role(Role::Heading)
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(18.))
                            .child(title),
                    )
                    .child(div().max_w(px(350.)).text_color(p.muted).child(detail))
                    .when_some(self.load_error.clone(), |empty, error| {
                        empty
                            .child(
                                div()
                                    .max_w(px(440.))
                                    .text_size(px(12.))
                                    .text_color(p.error)
                                    .child(error),
                            )
                            .child(theme::button("retry-load", "Retry", p).on_click(
                                cx.listener(|this, _, window, cx| this.load_index(window, cx)),
                            ))
                    })
                    .when(self.prs.is_empty() && self.can_import(), |empty| {
                        empty.child(
                            primary("import-first-pr", "Import pull request", p)
                                .mt(px(4.))
                                .child("Import pull request")
                                .child(Icon::ArrowForward.render(px(15.), p.on_accent))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.show_import(window, cx)),
                                ),
                        )
                    }),
            );
        };
        let full_review = !self.demo || is_walkthrough(pr);
        let open_key = pr.key.clone();
        let action = if full_review {
            "Continue review"
        } else {
            "Open overview"
        };
        pane = pane.child(
            hrow(9.)
                .h(px(58.))
                .flex_none()
                .px(px(24.))
                .border_b_1()
                .border_color(p.border)
                .text_color(p.muted)
                .child(Icon::FolderCode.render(px(16.), p.muted))
                .child(div().min_w_0().truncate().child(repo_name(&pr.key.repo)))
                .child(
                    mono(format!("#{}", pr.key.number))
                        .flex_none()
                        .text_size(px(11.)),
                )
                .child(
                    primary("continue-review", action, p)
                        .ml_auto()
                        .child(action)
                        .child(Icon::ArrowForward.render(px(15.), p.on_accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_workspace(open_key.clone(), full_review, None, window, cx)
                        })),
                ),
        );
        let mut content = div()
            .id("preview-scroll")
            .track_scroll(&self.preview_scroll)
            .overflow_y_scroll()
            .vertical_scrollbar(&self.preview_scroll)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .px(px(24.))
            .pt(px(25.))
            .pb(px(32.))
            .child(
                div()
                    .id("preview-title")
                    .role(Role::Heading)
                    .text_size(px(21.))
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(28.))
                    .child(pr.title.clone()),
            )
            .child(
                hrow(8.)
                    .mt(px(14.))
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(
                        hrow(5.)
                            .px(px(8.))
                            .h(px(22.))
                            .rounded(px(4.))
                            .bg(p.accent_soft)
                            .text_color(state_color(pr, p))
                            .font_weight(FontWeight::MEDIUM)
                            .child(state_icon(pr).render(px(13.), state_color(pr, p)))
                            .child(pr.state.clone()),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(pr.author.clone()),
                    )
                    .when(!pr.updated.is_empty(), |row| {
                        let verb = if self.demo && Scope::Open.matches(pr) {
                            "opened"
                        } else {
                            "updated"
                        };
                        row.child(if self.demo {
                            format!("{verb} {}", pr.updated.to_lowercase())
                        } else {
                            format!("{verb} {}", display_updated(&pr.updated))
                        })
                    }),
            )
            .when(!pr.branch.is_empty() || !pr.base.is_empty(), |content| {
                content.child(
                    hrow(8.)
                        .mt(px(12.))
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child(Icon::AccountTree.render(px(15.), p.muted))
                        .child(branch(&pr.branch, p))
                        .child(Icon::ArrowForward.render(px(14.), p.muted))
                        .child(branch(&pr.base, p)),
                )
            })
            .child(
                div()
                    .mt(px(16.))
                    .line_height(px(22.))
                    .when(pr.body.trim().is_empty(), |body| body.text_color(p.muted))
                    .child(if pr.body.trim().is_empty() {
                        "No description provided.".to_owned()
                    } else {
                        pr.body.clone()
                    }),
            );
        if full_review {
            let (check_icon, check_color) = if pr.checks == "All checks passed" {
                (Icon::CheckCircle, p.accent)
            } else if pr.checks == "Checks failed" {
                (Icon::Close, p.error)
            } else if pr.checks == "Checks pending" {
                (Icon::Circle, p.warning)
            } else {
                (Icon::Circle, p.muted)
            };
            if !pr.checks.is_empty() {
                content = content.child(
                    hrow(8.)
                        .mt(px(18.))
                        .text_color(check_color)
                        .child(check_icon.render(px(15.), check_color))
                        .child(pr.checks.clone())
                        .when(self.demo && is_walkthrough(pr), |row| {
                            row.child(div().text_color(p.muted).child("24 tests"))
                        }),
                );
            }
            let mut files = div().mt(px(20.)).child(section_heading(
                "Files changed",
                Some(pr.files.len()),
                changes(pr.additions, pr.deletions, p),
                p,
            ));
            if pr.files.is_empty() {
                files = files.child(
                    div()
                        .py(px(12.))
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child("No changed files reported."),
                );
            }
            files = files.children(pr.files.iter().enumerate().map(|(index, file)| {
                let key = pr.key.clone();
                let path = file.path.clone();
                let tooltip: SharedString = path.clone().into();
                control(("preview-file", index), format!("Open {}", file.path), p)
                    .h(px(36.))
                    .w_full()
                    .gap(px(9.))
                    .px(px(6.))
                    .rounded(px(0.))
                    .border_b_1()
                    .border_color(p.border)
                    .text_size(px(11.))
                    .child(Icon::Description.render(px(15.), p.ink))
                    .child(mono(file.path.clone()).min_w_0().flex_1().truncate())
                    .child(changes(file.additions, file.deletions, p).flex_none())
                    .child(Icon::NorthEast.render(px(14.), p.muted))
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_workspace(key.clone(), true, Some(path.clone()), window, cx)
                    }))
            }));
            content = content.child(files);
            if let Some(excerpt) = self
                .excerpts
                .get(&pr.key)
                .filter(|excerpt| excerpt.head == pr.head)
            {
                content = content.child(diff_excerpt(excerpt, p));
            }
        } else {
            content = content.child(
                div()
                    .mt(px(20.))
                    .child(section_heading(
                        "Changes",
                        None,
                        changes(pr.additions, pr.deletions, p),
                        p,
                    ))
                    .child(div().pt(px(12.)).text_color(p.muted).child(
                        "This sample includes the overview only. Open #248 to explore code review.",
                    ))
                    .when_some(
                        self.prs.iter().find(|pr| is_walkthrough(pr)),
                        |content, walk| {
                            let key = walk.key.clone();
                            content.child(
                                theme::button("review-demo-248", "Review #248", p)
                                    .mt(px(8.))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_workspace(key.clone(), true, None, window, cx)
                                    })),
                            )
                        },
                    ),
            );
        }
        pane.child(content)
    }

    fn import_form(&self, p: &'static Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.importing;
        div()
            .id("import-form")
            .key_context("ShelldonImport")
            .role(Role::Region)
            .aria_label("Import pull request")
            .overflow_y_scrollbar()
            .size_full()
            .px(px(24.))
            .py(px(22.))
            .child(
                hrow(8.)
                    .child(Icon::FolderCode.render(px(19.), p.accent))
                    .child(
                        div()
                            .id("import-title")
                            .role(Role::Heading)
                            .flex_1()
                            .text_size(px(19.))
                            .font_weight(FontWeight::BOLD)
                            .child("Import pull request"),
                    )
                    .when(!busy, |header| {
                        header.child(
                            theme::icon_button("dismiss-import", Icon::Close, "Dismiss import", p)
                                .on_click(cx.listener(|this, _, window, cx| this.dismiss_import(window, cx))),
                        )
                    }),
            )
            .child(
                div().mt(px(8.)).text_color(p.muted).child(
                    "Paste a GitHub pull request URL or enter owner/repo#number. Shelldon uses your local GitHub CLI session.",
                ),
            )
            .child(
                hrow(8.)
                    .mt(px(16.))
                    .child(
                        div().min_w_0().flex_1().child(
                            Input::new(&self.import_input)
                                .aria_label("GitHub pull request URL or owner/repo#number")
                                .disabled(busy),
                        ),
                    )
                    .when(!busy, |row| {
                        row.child(
                            theme::button("paste-pr", "Paste", p)
                                .on_click(cx.listener(|this, _, window, cx| this.paste_import(window, cx))),
                        )
                        .child(
                            primary("submit-import", "Import", p)
                                .child("Import")
                                .on_click(cx.listener(|this, _, window, cx| this.start_import(window, cx))),
                        )
                    }),
            )
            .when(busy, |form| {
                form.child(div().mt(px(12.)).text_color(p.muted).child("Fetching pull request from GitHub…"))
            })
            .when_some(self.import_error.clone(), |form, error| {
                form.child(
                    div()
                        .mt(px(12.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(4.))
                        .bg(p.error_soft)
                        .text_color(p.error)
                        .child(error),
                )
            })
    }

    fn status(&self, p: &'static Palette, cx: &mut Context<Self>) -> Div {
        hrow(18.)
            .h(STATUS_BAR_HEIGHT)
            .flex_none()
            .px(px(14.))
            .border_t_1()
            .border_color(p.border)
            .bg(p.surface)
            .text_size(px(11.))
            .text_color(p.muted)
            .child(
                hrow(5.)
                    .child(keycap("↑", p))
                    .child(keycap("↓", p))
                    .child("Select"),
            )
            .child(hrow(5.).child(keycap("↵", p)).child("Open"))
            .child(hrow(5.).child(keycap("/", p)).child("Search"))
            .child(div().flex_1())
            .when_some(self.save_error.clone(), |bar, error| {
                bar.child(
                    control("retry-save", "Cache not saved; retry", p)
                        .h(px(22.))
                        .px(px(6.))
                        .text_color(p.error)
                        .child("Cache not saved · Retry")
                        .tooltip(move |window, cx| Tooltip::new(error.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.save_index(window, cx))),
                )
            })
            .child(if self.demo {
                "Demo workspace · Sample data"
            } else if self.loading {
                "Reading local library…"
            } else if self.load_error.is_some() {
                "Local library unavailable"
            } else if self.saving {
                "Saving local library…"
            } else {
                "Local library · GitHub CLI"
            })
    }
}

fn branch(name: &str, p: &Palette) -> Div {
    mono(if name.is_empty() { "—" } else { name }.to_owned())
        .min_w_0()
        .max_w(relative(0.42))
        .truncate()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(4.))
        .bg(p.surface)
}

fn section_heading(
    label: &'static str,
    count: Option<usize>,
    aside: impl IntoElement,
    p: &Palette,
) -> Div {
    hrow(8.)
        .h(px(34.))
        .border_b_1()
        .border_color(p.border)
        .child(
            div()
                .id((ElementId::from("section-title"), label))
                .role(Role::Heading)
                .font_weight(FontWeight::BOLD)
                .child(label),
        )
        .when_some(count, |row, count| {
            row.child(
                div()
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(count.to_string()),
            )
        })
        .child(div().ml_auto().min_w_0().child(aside))
}

fn diff_excerpt(excerpt: &Excerpt, p: &'static Palette) -> Div {
    let basename = excerpt.path.rsplit('/').next().unwrap_or(&excerpt.path);
    div()
        .mt(px(19.))
        .child(section_heading(
            "Diff preview",
            None,
            mono(basename.to_owned())
                .truncate()
                .text_size(px(11.))
                .text_color(p.muted),
            p,
        ))
        .child(
            div()
                .id("readonly-diff-excerpt")
                .role(Role::Region)
                .aria_label(format!("Read-only diff excerpt for {}", excerpt.path))
                .w_full()
                .mt(px(7.))
                .font_family(MONO_FONT)
                .text_size(px(12.))
                .children(excerpt.lines.iter().map(|line| {
                    let (mark, fill, gutter, tone) = match (line.old, line.new) {
                        (None, Some(_)) => ("+", p.diff_add, p.diff_add_gutter, p.success),
                        (Some(_), None) => ("−", p.diff_del, p.diff_del_gutter, p.error),
                        _ => (" ", p.paper, p.paper, p.muted),
                    };
                    hrow(0.)
                        .h(px(27.))
                        .w_full()
                        .bg(fill)
                        .child(
                            hrow(0.)
                                .h_full()
                                .flex_none()
                                .bg(gutter)
                                .text_color(tone)
                                .child(
                                    div().w(px(37.)).pr(px(10.)).text_right().child(
                                        line.new
                                            .or(line.old)
                                            .map(|line| line.to_string())
                                            .unwrap_or_default(),
                                    ),
                                )
                                .child(
                                    div()
                                        .w(px(22.))
                                        .text_center()
                                        .font_weight(FontWeight::BOLD)
                                        .child(mark),
                                ),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .px(px(8.))
                                .child(code::styled(&line.text, &excerpt.path, p)),
                        )
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_tests::{activate, elapse_demo_job, open_view};

    #[gpui::test]
    fn library_keyboard_search_selects_and_reuses_workspaces(cx: &mut gpui::TestAppContext) {
        let (library, mut cx) = open_view(cx, gpui::size(px(1120.), px(720.)), |window, cx| {
            Library::new(true, window, cx)
        });
        let selected = |cx: &mut gpui::VisualTestContext| {
            cx.read(|cx| library.read(cx).selected.as_ref().map(|key| key.number))
        };
        assert_eq!(selected(&mut cx), Some(248));
        cx.simulate_keystrokes("down");
        assert_eq!(selected(&mut cx), Some(247));
        cx.simulate_keystrokes("/");
        cx.simulate_input("acme/web");
        assert_eq!(selected(&mut cx), Some(245));
        cx.simulate_keystrokes("down");
        assert_eq!(selected(&mut cx), Some(239));
        cx.simulate_keystrokes("enter");
        let workspace = cx.read(|cx| {
            let library = library.read(cx);
            assert_eq!(library.active.as_ref().map(|key| key.number), Some(239));
            let tab = library.tabs.last().unwrap();
            assert_eq!(&tab.key, library.active.as_ref().unwrap());
            tab.view.clone()
        });
        cx.update(|window, cx| library.update(cx, |view, cx| view.go_home(window, cx)));
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| {
            library.update(cx, |view, cx| {
                assert_eq!(view.tabs.len(), 3);
                assert_eq!(&view.tabs.last().unwrap().view, &workspace);
                let key = view.active.clone().unwrap();
                view.close_tab(&key, window, cx);
                assert!(view.active.is_none());
                assert!(view.prs.iter().any(|pr| pr.key == key));
            });
        });
    }

    #[gpui::test]
    fn reimport_clears_excerpt_without_changing_workspace_and_refresh_restores_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let (library, mut cx) = open_view(cx, gpui::size(px(1120.), px(720.)), |window, cx| {
            Library::new(true, window, cx)
        });
        activate(&mut cx, "Continue review", "enter");
        elapse_demo_job(&mut cx);
        let workspace = cx.read(|cx| library.read(cx).tabs[0].view.clone());
        let original = cx.read(|cx| workspace.read(cx).snapshot().unwrap().pr.clone());
        let refreshed = demo::source(&original, true);
        let key = &original.key;
        assert_ne!(original.head, refreshed.pr.head);
        activate(&mut cx, "Overview", "enter");
        activate(&mut cx, "Demo: add 2 commits", "enter");
        activate(&mut cx, "Pull requests", "enter");

        cx.update(|_, cx| {
            library.update(cx, |view, _| {
                assert_eq!(view.excerpts[key].head, original.head);
                let observation = view.observations(key).start();
                assert!(view.apply_import(refreshed.pr.clone(), observation));
                assert!(!view.excerpts.contains_key(key));
                assert_eq!(view.prs[view.results[0]], refreshed.pr);
                assert_eq!(view.tabs[0].view, workspace);
            });
            assert_eq!(workspace.read(cx).snapshot().unwrap().pr, original);
        });

        let path = "tests/auth/refresh.test.ts";
        let target_selected = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let tree = window.debug_a11y_tree_json().unwrap();
                let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
                tree["nodes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .map(|node| &node["aria"])
                    .find(|aria| aria["label"].as_str() == Some(path))
                    .expect("target file in diff tree")["selected"]
                    .as_bool()
                    .unwrap()
            })
        };
        activate(&mut cx, &format!("Open {path}"), "enter");
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.snapshot().unwrap().pr, original);
            assert!(
                !workspace.loading,
                "the file link waits for explicit refresh"
            );
        });
        assert!(!target_selected(&mut cx), "the file jump is still pending");

        // Refresh resolves the pending file jump and republishes the excerpt
        // even though the library has the matching metadata from import.
        activate(&mut cx, "Refresh source", "enter");
        elapse_demo_job(&mut cx);
        assert!(target_selected(&mut cx), "refresh opens the requested file");
        cx.update(|_, cx| {
            assert_eq!(workspace.read(cx).snapshot(), Some(&refreshed));
            library.update(cx, |view, _| {
                let excerpt = &view.excerpts[key];
                assert_eq!(excerpt.head, refreshed.pr.head);
                assert_eq!(
                    excerpt.lines,
                    Excerpt::from_snapshot(&refreshed).unwrap().lines
                );
                let observation = view.observations(key).start();
                assert!(view.apply_import(refreshed.pr.clone(), observation));
                assert!(
                    !view.excerpts.contains_key(key),
                    "same-head import cannot verify the base"
                );
            });
        });
    }

    #[gpui::test]
    fn import_and_source_refresh_cannot_publish_out_of_order(cx: &mut gpui::TestAppContext) {
        let (library, mut cx) = open_view(cx, gpui::size(px(1120.), px(720.)), |window, cx| {
            Library::new(true, window, cx)
        });
        activate(&mut cx, "Continue review", "enter");
        elapse_demo_job(&mut cx);
        let workspace = cx.read(|cx| library.read(cx).tabs[0].view.clone());
        let original = cx.read(|cx| workspace.read(cx).snapshot().unwrap().pr.clone());
        let refreshed = demo::source(&original, true);
        let mut latest = refreshed.pr.clone();
        latest.head = "f229354".into();
        latest.title = "Newer imported metadata".into();
        let key = &original.key;

        activate(&mut cx, "Overview", "enter");
        activate(&mut cx, "Demo: add 2 commits", "enter");
        activate(&mut cx, "2 new commits · Refresh", "enter");
        activate(&mut cx, "Pull requests", "enter");
        cx.update(|_, cx| {
            assert!(workspace.read(cx).loading);
            library.update(cx, |view, _| {
                let observation = view.observations(key).start();
                assert!(view.apply_import(latest.clone(), observation));
            });
        });
        elapse_demo_job(&mut cx);
        cx.read(|cx| {
            // The old load still updates its workspace, but Home and its
            // excerpt cache don't regress, even without clicking a preview.
            assert_eq!(workspace.read(cx).snapshot(), Some(&refreshed));
            let library = library.read(cx);
            assert_eq!(&library.prs[library.results[0]], &latest);
            assert!(!library.excerpts.contains_key(key));
        });

        let stale_import =
            cx.update(|_, cx| library.update(cx, |view, _| view.observations(key).start()));
        activate(&mut cx, "Continue review", "enter");
        activate(&mut cx, "Refresh", "enter");
        elapse_demo_job(&mut cx);
        cx.update(|_, cx| {
            library.update(cx, |view, _| {
                // Another explicit refresh can publish a rollback, and an
                // import that started before it can't erase that observation.
                assert_eq!(&view.prs[view.results[0]], &refreshed.pr);
                assert_eq!(view.excerpts[key].head, refreshed.pr.head);
                assert!(!view.apply_import(original.clone(), stale_import));
                assert_eq!(&view.prs[view.results[0]], &refreshed.pr);
                assert_eq!(view.excerpts[key].head, refreshed.pr.head);
            });
        });
    }

    #[test]
    fn search_intersects_repository_and_status_without_losing_fields() {
        let prs = demo::library();
        let query = |repo, scope, text: &str| {
            prs.iter()
                .filter(|pr| matches_query(pr, repo, scope, &text.trim().to_lowercase()))
                .map(|pr| pr.key.number)
                .collect::<Vec<_>>()
        };
        assert_eq!(query(None, Scope::All, " MAYA "), [248, 241]);
        assert_eq!(
            query(Some("acme/platform"), Scope::Open, "maya #248"),
            [248]
        );
        assert!(query(Some("acme/web"), Scope::Open, "maya").is_empty());
        assert_eq!(query(None, Scope::Merged, "acme/web configuration"), [239]);
        assert_eq!(query(None, Scope::All, "248"), [248]);
        assert_eq!(
            query(None, Scope::All, "  "),
            [248, 247, 245, 243, 241, 239]
        );
    }

    #[test]
    fn selection_uses_both_parts_of_the_pr_key_and_clears_on_no_results() {
        let prs = [
            Pr {
                key: PrKey {
                    repo: "org/one".into(),
                    number: 4,
                },
                ..Pr::default()
            },
            Pr {
                key: PrKey {
                    repo: "org/two".into(),
                    number: 4,
                },
                ..Pr::default()
            },
        ];
        assert_eq!(
            keep_selection(Some(&prs[1].key), &[0, 1], &prs),
            Some(prs[1].key.clone())
        );
        assert_eq!(
            keep_selection(Some(&prs[1].key), &[0], &prs),
            Some(prs[0].key.clone())
        );
        assert_eq!(keep_selection(Some(&prs[1].key), &[], &prs), None);
    }

    #[test]
    fn excerpt_is_bounded_restricted_to_one_hunk_and_skips_overview_fixtures() {
        let prs = demo::library();
        let excerpt = Excerpt::from_snapshot(&demo::source(&prs[0], false)).unwrap();
        assert!(excerpt.path.ends_with("refresh.ts"));
        assert_eq!(excerpt.lines.len(), 10);
        assert!(excerpt.lines[0].text.contains("function refreshSession("));
        assert!(excerpt.lines.iter().any(|line| line.old.is_none()));
        assert!(excerpt.lines.iter().any(|line| line.new.is_none()));
        assert!(Excerpt::from_snapshot(&demo::source(&prs[1], false)).is_none());
    }
}
