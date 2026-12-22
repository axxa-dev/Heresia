//! Theme-coloured UI glyphs from the pinned IconPark assets in the crate.
//!
//! Each SVG uses `currentColor` for its outline and three roles for broad tint and details. A shape of the
//! engine has one ink, so each file is read as four shapes: one per role and the outline above them.
//! Settings leaves the broad tint empty and uses the configured accent for the details.

use super::paint::{Palette, Rgb, ink, mixed};
use crate::config::Workspace;
use heresia_core::{ProcessContext, ProcessRow};
use std::{cell::RefCell, collections::HashMap};
use xen::{Rect, Scene, Shape};

pub(super) const CONTROL_SIZE: f32 = 18.;
pub(super) const TAB_SIZE: f32 = 24.;
pub(super) const ROW_SIZE: f32 = 18.;

/// The native 64 px raster of the approved icon with its background.
pub(super) const APP_ICON_PNG: &[u8] =
    include_bytes!("../../../../assets/icon/heresia-window-icon.png");

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub(super) enum Glyph {
    Settings,
    More,
    Sidebar,
    DockLeft,
    DockRight,
    Float,
    Close,
    Bell,
    Search,
    Target,
    Graph,
    Apps,
    Performance,
    Services,
    Containers,
    Extension,
    SystemWithoutExecutable,
    SystemProcess,
    Program,
    Window,
    Contrast,
    Table,
    Layout,
    Keyboard,
    Shield,
    Diagnostics,
    Info,
    Moon,
    StateRunning,
    StatePaused,
    StateWaiting,
}

/// The palette hues a glyph's fills are drawn from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hue {
    Mint,
    Amber,
    Coral,
    Cream,
}

impl Hue {
    /// The hue on dark or light surfaces; the light variants keep 3:1 against white.
    fn color(self, dark: bool) -> Rgb {
        match (self, dark) {
            (Self::Mint, true) => (122, 214, 197),
            (Self::Amber, true) => (242, 166, 90),
            (Self::Coral, true) => (238, 123, 100),
            (Self::Cream, true) => (247, 241, 227),
            (Self::Mint, false) => (14, 128, 110),
            (Self::Amber, false) => (184, 98, 10),
            (Self::Coral, false) => (204, 70, 46),
            (Self::Cream, false) => (58, 74, 116),
        }
    }
}

/// The colours the three roles stand for in the files, in role order.
const TOKENS: [&str; 3] = ["#7AD6C5", "#F2A65A", "#EE7B64"];

/// The colours of the three roles; an absent role is not drawn.
type Roles = [Option<Rgb>; 3];

/// One layer of a file as an SVG of its own: role `keep` (or the outline for `None`) stays painted, every
/// other paint becomes `none`.
fn layer(source: &str, keep: Option<usize>) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    loop {
        let next_token = TOKENS
            .iter()
            .enumerate()
            .filter_map(|(role, token)| {
                find_ignore_case(rest, token).map(|at| (at, role, token.len()))
            })
            .min_by_key(|(at, ..)| *at);
        let next_current = rest.find("currentColor").map(|at| (at, usize::MAX, 12));
        let next = match (next_token, next_current) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        };
        let Some((at, role, len)) = next else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..at]);
        let kept = match keep {
            Some(keep) => role == keep,
            None => role == usize::MAX,
        };
        out.push_str(if kept { "#000000" } else { "none" });
        rest = &rest[at + len..];
    }
}

fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

/// The four shapes of a glyph: the three roles and the outline. A layer the file does not paint is `None`.
fn shapes(glyph: Glyph) -> [Option<Shape>; 4] {
    thread_local! {
        static READ: RefCell<HashMap<Glyph, [Option<Shape>; 4]>> = RefCell::default();
    }
    READ.with_borrow_mut(|read| {
        read.entry(glyph)
            .or_insert_with(|| {
                let source = std::str::from_utf8(glyph.svg()).unwrap_or_default();
                let read = |keep| {
                    let svg = layer(source, keep);
                    // A layer that paints nothing is left out rather than drawn empty.
                    let paints = svg.contains("#000000");
                    paints
                        .then(|| xen_vector::shape(svg.as_bytes()).ok())
                        .flatten()
                };
                [read(Some(0)), read(Some(1)), read(Some(2)), read(None)]
            })
            .clone()
    })
}

/// The opaque resting ink of an icon drawn in muted text: the muted tone pulled a third of the way
/// toward the text colour, so the line stays apart from its coloured fill.
fn resting(theme: Palette, ground: Rgb) -> Rgb {
    let muted = theme.muted_at(255, ground);
    mixed(theme.text, muted, 0.35)
}

impl Glyph {
    pub(super) fn workspace(workspace: Workspace) -> Self {
        match workspace {
            Workspace::Processes | Workspace::Inspect => Self::Apps,
            Workspace::Resources => Self::Performance,
            Workspace::Services => Self::Services,
            Workspace::Containers => Self::Containers,
            Workspace::Plugins | Workspace::PluginView => Self::Extension,
        }
    }

    pub(super) fn section(section: crate::app::preferences::Section) -> Self {
        use crate::app::preferences::Section;
        match section {
            Section::Appearance => Self::Contrast,
            Section::Tables => Self::Table,
            Section::Navigation => Self::Layout,
            Section::Monitoring => Self::Performance,
            Section::Keyboard => Self::Keyboard,
            Section::Plugins => Self::Extension,
            Section::Permissions => Self::Shield,
            Section::Diagnostics => Self::Diagnostics,
            Section::About => Self::Info,
        }
    }

    pub(super) fn process(process: &ProcessRow) -> Self {
        match (process.context, process.executable.is_some()) {
            // A missing executable is not proof of a kernel thread.
            (ProcessContext::System, false) => Self::SystemWithoutExecutable,
            (ProcessContext::System, true) => Self::SystemProcess,
            _ => Self::Program,
        }
    }

    fn svg(self) -> &'static [u8] {
        match self {
            Self::Settings => include_bytes!("../../assets/icons/settings.svg"),
            Self::More => include_bytes!("../../assets/icons/more.svg"),
            Self::Sidebar => include_bytes!("../../assets/icons/sidebar.svg"),
            Self::DockLeft => include_bytes!("../../assets/icons/dock-left.svg"),
            Self::DockRight => include_bytes!("../../assets/icons/dock-right.svg"),
            Self::Float => include_bytes!("../../assets/icons/float.svg"),
            Self::Close => include_bytes!("../../assets/icons/close.svg"),
            Self::Bell => include_bytes!("../../assets/icons/bell.svg"),
            Self::Search => include_bytes!("../../assets/icons/search.svg"),
            Self::Target => include_bytes!("../../assets/icons/target.svg"),
            Self::Graph => include_bytes!("../../assets/icons/graph.svg"),
            Self::Apps => include_bytes!("../../assets/icons/apps.svg"),
            Self::Performance => include_bytes!("../../assets/icons/performance.svg"),
            Self::Services => include_bytes!("../../assets/icons/services.svg"),
            Self::Containers => include_bytes!("../../assets/icons/containers.svg"),
            Self::Extension => include_bytes!("../../assets/icons/extension.svg"),
            Self::SystemWithoutExecutable => {
                include_bytes!("../../assets/icons/system-no-executable.svg")
            }
            Self::SystemProcess => include_bytes!("../../assets/icons/system-process.svg"),
            Self::Program => include_bytes!("../../assets/icons/program.svg"),
            Self::Window => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="1.5" y="2.5" width="13" height="11" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.5"/><path stroke="currentColor" stroke-width="1.5" d="M2 6h12.5"/><circle cx="4" cy="4.2" r=".6" fill="currentColor"/></svg>"#,
            Self::Contrast => include_bytes!("../../assets/icons/contrast.svg"),
            Self::Table => include_bytes!("../../assets/icons/table.svg"),
            Self::Layout => include_bytes!("../../assets/icons/layout.svg"),
            Self::Keyboard => include_bytes!("../../assets/icons/keyboard.svg"),
            Self::Shield => include_bytes!("../../assets/icons/shield.svg"),
            Self::Diagnostics => include_bytes!("../../assets/icons/diagnostics.svg"),
            Self::Info => include_bytes!("../../assets/icons/info.svg"),
            Self::Moon => include_bytes!("../../assets/icons/moon.svg"),
            Self::StateRunning => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M4 1L15 8L4 15Z"/></svg>"#,
            Self::StatePaused => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M3 2H6V14H3ZM10 2H13V14H10Z"/></svg>"#,
            Self::StateWaiting => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" stroke-width="2"/></svg>"#,
        }
    }

    /// The hues of the tint, spark and warm roles: each place has its own colour identity.
    fn hues(self) -> [Hue; 3] {
        use Hue::{Amber, Coral, Cream, Mint};
        match self {
            Self::Apps
            | Self::Search
            | Self::Sidebar
            | Self::DockLeft
            | Self::DockRight
            | Self::Float
            | Self::More
            | Self::Program
            | Self::Target
            | Self::Window => [Mint, Amber, Coral],
            Self::Performance | Self::Bell | Self::SystemWithoutExecutable => [Amber, Coral, Mint],
            Self::Services | Self::SystemProcess => [Coral, Amber, Mint],
            Self::Containers | Self::Settings | Self::Graph | Self::Contrast | Self::Layout => {
                [Cream, Mint, Amber]
            }
            Self::Extension | Self::Shield => [Mint, Coral, Amber],
            Self::Table => [Mint, Amber, Coral],
            Self::Keyboard | Self::Diagnostics => [Amber, Coral, Mint],
            Self::Info => [Cream, Mint, Coral],
            Self::Moon | Self::StateRunning | Self::StatePaused | Self::StateWaiting => {
                [Mint, Amber, Coral]
            }
            Self::Close => [Coral, Coral, Coral],
        }
    }

    fn paint_roles<A: Copy>(self, scene: &mut Scene<A>, rect: Rect, line: Rgb, roles: Roles) {
        let [first, second, third, outline] = shapes(self);
        for (shape, colour) in [first, second, third]
            .into_iter()
            .zip(roles)
            .chain([(outline, Some(line))])
        {
            if let (Some(shape), Some(colour)) = (shape, colour) {
                scene.shape(rect, &shape, ink(colour));
            }
        }
    }

    /// The glyph in its own hues, its line in `line`. A muted line takes the opaque resting ink.
    pub(super) fn paint<A: Copy>(
        self,
        scene: &mut Scene<A>,
        rect: Rect,
        theme: Palette,
        line: Rgb,
        ground: Rgb,
    ) {
        let line = if line == theme.muted {
            resting(theme, ground)
        } else {
            line
        };
        let roles = self.hues().map(|hue| Some(hue.color(theme.dark)));
        self.paint_roles(scene, rect, line, roles);
    }

    /// The glyph in one colour, fills included.
    pub(super) fn paint_mono<A: Copy>(self, scene: &mut Scene<A>, rect: Rect, color: Rgb) {
        self.paint_roles(scene, rect, color, [Some(color); 3]);
    }

    /// The settings picture: no broad tint, the accent in its details.
    pub(super) fn paint_settings<A: Copy>(
        self,
        scene: &mut Scene<A>,
        rect: Rect,
        theme: Palette,
        ground: Rgb,
    ) {
        let line = resting(theme, ground);
        self.paint_roles(
            scene,
            rect,
            line,
            [None, Some(theme.accent), Some(theme.accent)],
        );
    }

    /// A navigation picture as Peersus draws its places: the main shape in the accent, the other shapes in
    /// a lighter accent, and the line in the resting ink, or in the text colour on the selected tab so that
    /// the line stays apart from an accent-filled shape.
    pub(super) fn paint_navigation<A: Copy>(
        self,
        scene: &mut Scene<A>,
        rect: Rect,
        theme: Palette,
        selected: bool,
    ) {
        let line = if selected {
            theme.text
        } else {
            theme.navigation_ink(false)
        };
        // The accent lightened halfway toward white: lighter than the main shape on a dark page and on a
        // light one alike.
        let soft = mixed((255, 255, 255), theme.accent, 0.5);
        self.paint_roles(
            scene,
            rect,
            line,
            [Some(theme.accent), Some(soft), Some(soft)],
        );
    }
}

/// The application icon for the About page, decoded once.
pub(super) fn about_icon() -> Option<xen::Picture> {
    thread_local! {
        static ICON: Option<xen::Picture> = decode_png(APP_ICON_PNG);
    }
    ICON.with(Clone::clone)
}

fn decode_png(bytes: &[u8]) -> Option<xen::Picture> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => pixels
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    xen::Picture::rgba(info.width, info.height, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_window_uses_the_64_px_icon() {
        // A PNG names its size in the header: width and height are the first two numbers after "IHDR".
        let number = |at: usize| u32::from_be_bytes(APP_ICON_PNG[at..at + 4].try_into().unwrap());
        assert_eq!(&APP_ICON_PNG[12..16], b"IHDR");
        assert_eq!((number(16), number(20)), (64, 64));
    }

    #[test]
    fn a_layer_keeps_only_its_own_paint() {
        let source = r##"<path fill="#7ad6c5" stroke="currentColor"/><path fill="#F2A65A"/>"##;
        assert_eq!(
            layer(source, Some(0)),
            r##"<path fill="#000000" stroke="none"/><path fill="none"/>"##
        );
        assert_eq!(
            layer(source, None),
            r##"<path fill="none" stroke="#000000"/><path fill="none"/>"##
        );
    }

    const EVERY_GLYPH: [Glyph; 30] = [
        Glyph::Settings,
        Glyph::More,
        Glyph::Sidebar,
        Glyph::DockLeft,
        Glyph::DockRight,
        Glyph::Float,
        Glyph::Close,
        Glyph::Bell,
        Glyph::Search,
        Glyph::Graph,
        Glyph::Apps,
        Glyph::Performance,
        Glyph::Services,
        Glyph::Containers,
        Glyph::Extension,
        Glyph::SystemWithoutExecutable,
        Glyph::SystemProcess,
        Glyph::Program,
        Glyph::Window,
        Glyph::Contrast,
        Glyph::Table,
        Glyph::Layout,
        Glyph::Keyboard,
        Glyph::Shield,
        Glyph::Diagnostics,
        Glyph::Info,
        Glyph::Moon,
        Glyph::StateRunning,
        Glyph::StatePaused,
        Glyph::StateWaiting,
    ];

    #[test]
    fn every_glyph_has_an_outline() {
        // Close is a cross and More three dots, both in their role hues with no line by design.
        for glyph in EVERY_GLYPH
            .into_iter()
            .filter(|glyph| !matches!(glyph, Glyph::Close | Glyph::More))
        {
            assert!(shapes(glyph)[3].is_some(), "{glyph:?} draws no line");
        }
    }

    #[test]
    fn the_about_icon_decodes() {
        assert!(about_icon().is_some());
    }
}
