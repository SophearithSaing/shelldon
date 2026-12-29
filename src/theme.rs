use std::{
    borrow::Cow,
    env, fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::LazyLock,
};

use gpui::{
    App, AssetSource, Div, ElementId, FontWeight, Global, Hsla, Img, Pixels, Result, Rgba, Role,
    SharedString, Stateful, Svg, Window, div, img, prelude::*, px, rgb, svg,
};
pub use gpui_component::ThemeMode;
use gpui_component::{ActiveTheme, Theme, ThemeConfig, ThemeRegistry, tooltip::Tooltip};
use rust_embed::Embed;

pub const SANS_FONT: &str = "DM Sans";
pub const MONO_FONT: &str = "JetBrains Mono";
pub const WORKSPACE_BAR_HEIGHT: Pixels = px(40.);
pub const STATUS_BAR_HEIGHT: Pixels = px(28.);

macro_rules! palette {
    ($($role:ident: $light:literal, $dark:literal;)*) => {
        /// Semantic colors from the Shelldon handoff tokens.
        #[derive(Debug)]
        pub struct Palette {
            $(pub $role: Hsla,)*
        }

        static LIGHT: LazyLock<Palette> = LazyLock::new(|| Palette {
            $($role: rgb($light).into(),)*
        });

        static DARK: LazyLock<Palette> = LazyLock::new(|| Palette {
            $($role: rgb($dark).into(),)*
        });
    };
}

palette! {
    canvas:          0xf4f6f7, 0x1c2028;
    paper:           0xffffff, 0x171b22;
    surface:         0xe9eef0, 0x242a34;
    ink:             0x1b2b32, 0xedf0f3;
    muted:           0x4e6066, 0xadb7c3;
    border:          0xd6e0e4, 0x323b49;
    border_strong:   0x90a5ac, 0x606d7e;
    navigation:      0xdceee7, 0x303945;
    accent:          0x075b46, 0xb1e77d;
    accent_hover:    0x064d3c, 0x9fd466;
    accent_pressed:  0x043e30, 0x8fc157;
    on_accent:       0xffffff, 0x172019;
    accent_soft:     0xe8f1e6, 0x303640;
    lime:            0xb8e77c, 0xb1e77d;
    selected:        0xe4efc9, 0x353e4a;
    success:         0x246044, 0xa3c8a9;
    success_soft:    0xeff7ec, 0x1d2420;
    error:           0xa0473c, 0xe4a49c;
    error_soft:      0xfcefeb, 0x272023;
    diff_add:        0xdef2df, 0x20352a;
    diff_add_gutter: 0xcae7ce, 0x2a4735;
    diff_del:        0xfbe5e2, 0x3a242a;
    diff_del_gutter: 0xf7d9d4, 0x512c34;
    warning:         0x87600e, 0xe7c47a;
    warning_soft:    0xfff4d6, 0x2b261d;
    syntax_key:      0x805a95, 0xc9b3e3;
    syntax_str:      0x36705a, 0xa8c9b3;
    focus_ring:      0xe8f1e6, 0x3a4640;
}

impl Palette {
    pub fn current(cx: &App) -> &'static Self {
        Self::for_mode(cx.theme().mode)
    }

    pub fn for_mode(mode: ThemeMode) -> &'static Self {
        match mode {
            ThemeMode::Light => &LIGHT,
            ThemeMode::Dark => &DARK,
        }
    }
}

/// Install the same families and native-control colors in both component themes.
/// Call after `gpui_component::init` and registering the bundled fonts.
pub fn install(cx: &mut App) {
    let registry = ThemeRegistry::global(cx);
    let light = component_theme(registry.default_light_theme(), ThemeMode::Light);
    let dark = component_theme(registry.default_dark_theme(), ThemeMode::Dark);
    let file = appearance_path();
    let preference = file.as_ref().and_then(|file| load_appearance(file.path()));
    let mode = preference.unwrap_or_default();
    cx.set_global(Appearance { file, preference });
    Theme::update(cx, |theme| {
        theme.light_theme = Rc::new(light);
        theme.dark_theme = Rc::new(dark);
    });
    Theme::change(mode, None, cx);
}

fn component_theme(base: &ThemeConfig, mode: ThemeMode) -> ThemeConfig {
    let mut config = base.clone();
    config.mode = mode;
    config.name = if mode.is_dark() {
        "Shelldon Dark".into()
    } else {
        "Shelldon Light".into()
    };
    config.font_family = Some(SANS_FONT.into());
    config.mono_font_family = Some(MONO_FONT.into());
    config.font_size = Some(14.);
    config.mono_font_size = Some(12.);

    let palette = Palette::for_mode(mode);
    let hex = |color: Hsla| {
        let Rgba { r, g, b, .. } = color.into();
        let byte = |channel: f32| (channel * 255.).round() as u8;
        Some(format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)).into())
    };
    let colors = &mut config.colors;
    colors.background = hex(palette.paper);
    colors.foreground = hex(palette.ink);
    colors.border = hex(palette.border);
    colors.input = hex(palette.border_strong);
    colors.ring = hex(palette.accent);
    colors.caret = hex(palette.ink);
    colors.muted = hex(palette.surface);
    colors.muted_foreground = hex(palette.muted);
    colors.accent = hex(palette.navigation);
    colors.accent_foreground = hex(palette.ink);
    colors.primary = hex(palette.accent);
    colors.primary_foreground = hex(palette.on_accent);
    colors.primary_hover = hex(palette.accent_hover);
    colors.primary_active = hex(palette.accent_pressed);
    colors.selection = hex(palette.selected);
    colors.popover = hex(palette.paper);
    colors.popover_foreground = hex(palette.ink);
    colors.list_hover = hex(palette.canvas);
    colors.list_active = hex(palette.navigation);
    colors.list_active_border = hex(palette.border_strong);
    config
}

struct Appearance {
    file: Option<AppearanceFile>,
    preference: Option<ThemeMode>,
}

impl Global for Appearance {}

enum AppearanceFile {
    DataDir(PathBuf),
    Config(PathBuf),
}

impl AppearanceFile {
    fn path(&self) -> &Path {
        match self {
            Self::DataDir(path) | Self::Config(path) => path,
        }
    }

    fn save(&self, mode: ThemeMode) -> Result<()> {
        match self {
            Self::DataDir(_) => shelldon::repository::ensure_data_dir()?,
            Self::Config(path) => {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
            }
        }
        fs::write(
            self.path(),
            match mode {
                ThemeMode::Light => "light\n",
                ThemeMode::Dark => "dark\n",
            },
        )?;
        Ok(())
    }
}

fn appearance_path() -> Option<AppearanceFile> {
    if let Some(path) = env::var_os("SHELLDON_HOME").filter(|path| !path.is_empty()) {
        return Some(AppearanceFile::DataDir(
            PathBuf::from(path).join("appearance"),
        ));
    }
    let directory = match env::consts::OS {
        "windows" => env::var_os("APPDATA").map(PathBuf::from),
        "macos" => env::home_dir().map(|home| home.join("Library/Application Support")),
        _ => env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".config"))),
    };
    directory.map(|path| AppearanceFile::Config(path.join("shelldon/appearance")))
}

fn load_appearance(path: &Path) -> Option<ThemeMode> {
    match fs::read_to_string(path).ok()?.trim() {
        "light" => Some(ThemeMode::Light),
        "dark" => Some(ThemeMode::Dark),
        _ => None,
    }
}

/// Follow the desktop until the user explicitly chooses a Shelldon appearance.
pub fn observe_system_appearance(window: &mut Window, cx: &mut App) {
    fn sync(window: &mut Window, cx: &mut App) {
        if cx.global::<Appearance>().preference.is_none() {
            let mode = ThemeMode::from(window.appearance());
            if mode != cx.theme().mode {
                Theme::change(mode, Some(window), cx);
            }
        }
    }

    sync(window, cx);
    window.observe_window_appearance(sync).detach();
}

/// Switch the appearance of every Shelldon window and remember it on next launch.
pub fn toggle(cx: &mut App) {
    let mode = if cx.theme().mode.is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    let appearance = cx.global_mut::<Appearance>();
    appearance.preference = Some(mode);
    if let Some(file) = &appearance.file
        && let Err(error) = file.save(mode)
    {
        eprintln!(
            "Could not save Shelldon appearance to {}: {error}",
            file.path().display()
        );
    }
    Theme::change(mode, None, cx);
}

#[derive(Embed)]
#[folder = "shelldon-handoff/source/"]
#[include = "assets/fonts/*.ttf"]
#[include = "assets/fonts/*-LICENSE.txt"]
#[include = "assets/material/*.svg"]
#[include = "assets/material/LICENSE"]
#[include = "assets/mascot-*.svg"]
#[include = "design-system/brand/*.svg"]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(asset) = Self::get(path) {
            return Ok(Some(asset.data));
        }
        if path.starts_with("icons/") {
            return gpui_kit_assets::Assets.load(path);
        }
        Ok(None)
    }

    fn list(&self, prefix: &str) -> Result<Vec<SharedString>> {
        let mut paths = Self::iter()
            .filter(|path| path.starts_with(prefix))
            .map(|path| path.as_ref().into())
            .collect::<Vec<_>>();
        paths.extend(gpui_kit_assets::Assets.list(prefix)?);
        Ok(paths)
    }
}

const FONT_PATHS: [&str; 2] = [
    "assets/fonts/DMSans-Variable.ttf",
    "assets/fonts/JetBrainsMono-Variable.ttf",
];
pub const APP_ICON_PATH: &str = "design-system/brand/app-icon.svg";
const LOGO_LIGHT: &str = "design-system/brand/mark-light.svg";
const LOGO_DARK: &str = "design-system/brand/mark-dark.svg";

impl Assets {
    pub fn register_fonts(cx: &App) -> Result<()> {
        let fonts = FONT_PATHS
            .into_iter()
            .map(|path| {
                Self::get(path)
                    .map(|file| file.data)
                    .ok_or_else(|| anyhow::anyhow!("Missing bundled font: {path}"))
            })
            .collect::<Result<Vec<_>>>()?;
        cx.text_system().add_fonts(fonts)
    }
}

macro_rules! material_icons {
    ($($variant:ident: $file:literal,)*) => {
        #[derive(Clone, Copy, Debug)]
        pub enum MaterialIcon {
            $($variant,)*
        }

        impl MaterialIcon {
            pub const fn path(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("assets/material/", $file, ".svg"),)*
                }
            }
        }

        #[cfg(test)]
        const MATERIAL_ICONS: &[MaterialIcon] = &[$(MaterialIcon::$variant,)*];
    };
}

material_icons! {
    AccountTree: "account_tree",
    ArrowForward: "arrow_forward",
    ArrowUpward: "arrow_upward",
    Check: "check",
    CheckCircle: "check_circle",
    Circle: "circle",
    Close: "close",
    Code: "code",
    Commit: "commit",
    DarkMode: "dark_mode",
    Description: "description",
    Difference: "difference",
    ExpandMore: "expand_more",
    Folder: "folder",
    FolderCode: "folder_code",
    FolderOpen: "folder_open",
    Forum: "forum",
    Inbox: "inbox",
    KeyboardArrowDown: "keyboard_arrow_down",
    KeyboardArrowUp: "keyboard_arrow_up",
    KeyboardReturn: "keyboard_return",
    LibraryBooks: "library_books",
    LightMode: "light_mode",
    ListAlt: "list_alt",
    Merge: "merge",
    NorthEast: "north_east",
    Person: "person",
    Quiz: "quiz",
    Refresh: "refresh",
    Search: "search",
    SmartToy: "smart_toy",
    ViewList: "view_list",
}

impl MaterialIcon {
    pub fn render(self, size: Pixels, tint: Hsla) -> Svg {
        svg().path(self.path()).size(size).text_color(tint)
    }
}

fn button_base(id: impl Into<ElementId>, palette: &Palette) -> Stateful<Div> {
    let (hover, active, focus) = (palette.surface, palette.navigation, palette.accent);
    div()
        .id(id)
        .role(Role::Button)
        .tab_index(0)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .rounded(px(5.))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_color(palette.ink)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .focus_visible(move |style| style.border_color(focus))
}

/// A compact text button; attach an `on_click` handler in the owning view.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    palette: &Palette,
) -> Stateful<Div> {
    let label = label.into();
    button_base(id, palette)
        .aria_label(label.clone())
        .h(px(28.))
        .px(px(8.))
        .text_size(px(12.))
        .child(label)
}

/// A compact square button, named for both screen readers and its tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    label: impl Into<SharedString>,
    palette: &Palette,
) -> Stateful<Div> {
    let label = label.into();
    button_base(id, palette)
        .aria_label(label.clone())
        .size(px(28.))
        .child(icon.render(px(16.), palette.muted))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

#[derive(Clone, Copy, Debug)]
pub enum Mascot {
    Quiz,
    SemanticReview,
}

impl Mascot {
    pub const fn path(self) -> &'static str {
        match self {
            Self::Quiz => "assets/mascot-quiz.svg",
            Self::SemanticReview => "assets/mascot-semantic-review.svg",
        }
    }

    /// GPUI `img` renders SVGs as full-color images, preserving the gradients.
    pub fn render(self) -> Img {
        img(self.path()).size(px(144.)).flex_none()
    }
}

pub fn logo(mode: ThemeMode) -> Img {
    img(if mode.is_dark() {
        LOGO_DARK
    } else {
        LOGO_LIGHT
    })
    .size(px(26.))
    .flex_none()
}

pub fn wordmark(mode: ThemeMode) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .font_family(SANS_FONT)
        .font_weight(FontWeight(720.))
        .text_size(px(17.))
        .text_color(Palette::for_mode(mode).ink)
        .child(logo(mode))
        .child("Shelldon")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn ships_fonts_material_and_component_icons() {
        use gpui_component::{IconName, IconNamed as _};

        for path in FONT_PATHS {
            let font = Assets.load(path).unwrap().unwrap();
            assert!(matches!(font, Cow::Borrowed(_)));
            assert!(font.starts_with(&[0, 1, 0, 0]));
        }
        for icon in MATERIAL_ICONS {
            let bytes = Assets.load(icon.path()).unwrap().unwrap();
            assert!(bytes.starts_with(b"<svg"), "{}", icon.path());
        }
        for icon in [
            IconName::ChevronDown,
            IconName::WindowMinimize,
            IconName::WindowMaximize,
            IconName::WindowRestore,
            IconName::WindowClose,
        ] {
            let path = icon.path();
            assert!(
                Assets
                    .load(&path)
                    .unwrap()
                    .is_some_and(|svg| !svg.is_empty()),
                "missing bundled icon {path}"
            );
        }
    }

    #[test]
    fn image_renderer_preserves_authored_artwork() {
        let renderer = gpui::SvgRenderer::new(Arc::new(Assets));
        for path in [
            LOGO_LIGHT,
            LOGO_DARK,
            APP_ICON_PATH,
            Mascot::Quiz.path(),
            Mascot::SemanticReview.path(),
        ] {
            let original = Assets.load(path).unwrap().unwrap();
            let image = renderer.render_single_frame(&original, 1.).unwrap();
            let (pixels, remainder) = image.as_bytes(0).unwrap().as_chunks::<4>();
            assert!(remainder.is_empty(), "{path}");
            assert!(pixels.iter().any(|px| px[3] == 0), "{path}");
            assert!(
                pixels.iter().any(|px| px[3] == 255 && px[0] != px[1]),
                "{path}"
            );
        }
    }

    #[test]
    fn light_and_dark_colors_preserve_distinct_diff_roles() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let palette = Palette::for_mode(mode);
            assert_ne!(palette.diff_add, palette.diff_add_gutter);
            assert_ne!(palette.diff_del, palette.diff_del_gutter);
            assert_ne!(palette.selected, palette.diff_add);
            assert_ne!(palette.selected, palette.diff_del);
            assert_ne!(palette.ink, palette.muted);
        }
        let light = component_theme(&ThemeConfig::default(), ThemeMode::Light);
        let dark = component_theme(&ThemeConfig::default(), ThemeMode::Dark);
        assert_eq!(light.colors.background.as_deref(), Some("#ffffff"));
        assert_eq!(dark.colors.background.as_deref(), Some("#171b22"));
        assert_eq!(dark.colors.primary.as_deref(), Some("#b1e77d"));
        assert_eq!(light.font_family.as_deref(), Some(SANS_FONT));
        assert_eq!(dark.mono_font_family.as_deref(), Some(MONO_FONT));
    }

    #[test]
    fn appearance_survives_restart_and_invalid_files_fall_back() {
        let directory = tempfile::tempdir().unwrap();
        let file = AppearanceFile::Config(directory.path().join("shelldon/appearance"));
        let path = file.path();
        assert_eq!(load_appearance(path), None);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            file.save(mode).unwrap();
            assert_eq!(load_appearance(path), Some(mode));
        }
        fs::write(path, "invalid").unwrap();
        assert_eq!(load_appearance(path), None);
    }

    #[cfg(unix)]
    #[test]
    fn custom_home_appearance_uses_private_data_root() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        // Keep the override out of the environment shared by other tests.
        const CHILD: &str = "SHELLDON_TEST_APPEARANCE_CHILD";
        if env::var_os(CHILD).is_none() {
            let temp = tempfile::tempdir()?;
            let output = std::process::Command::new(env::current_exe()?)
                .args([
                    "--exact",
                    "theme::tests::custom_home_appearance_uses_private_data_root",
                ])
                .env("SHELLDON_HOME", temp.path().join("data"))
                .env(CHILD, "1")
                .output()?;
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return Ok(());
        }

        let root = shelldon::repository::data_dir();
        let file = appearance_path().unwrap();
        assert!(!root.exists());
        file.save(ThemeMode::Dark)?;
        assert_eq!(fs::metadata(&root)?.permissions().mode() & 0o077, 0);
        assert!(shelldon::repository::load_index()?.is_empty());

        fs::set_permissions(&root, fs::Permissions::from_mode(0o755))?;
        assert!(file.save(ThemeMode::Light).is_err());
        assert_eq!(load_appearance(file.path()), Some(ThemeMode::Dark));
        Ok(())
    }
}
