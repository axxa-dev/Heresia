//! Heresia's own glyphs, in the colours of the theme. `scripts/gen-glyphs.py` draws them.
//!
//! Each SVG uses `currentColor` for its line and three roles for the parts in colour. A shape of the engine has one
//! ink, so each file is read as four shapes: one per role and the line above them.

use super::paint::{Palette, Rgb, ink, mixed};
use crate::config::Workspace;
use heresia_core::{ProcessContext, ProcessRow};
use std::{cell::RefCell, collections::HashMap};
use xen::{Rect, Scene, Shape};

pub(super) const CONTROL_SIZE: f32 = 18.;
pub(super) const TAB_SIZE: f32 = 24.;
pub(super) const ROW_SIZE: f32 = 18.;

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub(super) enum Glyph {
    Settings,
    More,
    Sidebar,
    DockLeft,
    DockRight,
    Attach,
    Float,
    Close,
    Back,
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
    Overview,
    Language,
    Display,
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

/// The colours of the three parts of a glyph that are not its line: the living thing in it (a beat, a spark, a leaf), her
/// gold, and a warning. The light ones keep 3:1 against white.
fn hues(theme: Palette) -> Roles {
    let warn = if theme.dark {
        (236, 120, 108)
    } else {
        (190, 62, 46)
    };
    [Some(theme.accent), Some(gold(theme)), Some(warn)]
}

/// The gold of her hair.
pub(super) fn gold(theme: Palette) -> Rgb {
    if theme.dark {
        (238, 192, 120)
    } else {
        (158, 104, 14)
    }
}

/// The colours the three roles stand for in the files, in role order.
const TOKENS: [&str; 3] = ["#7AD6C5", "#F2A65A", "#EE7B64"];

/// The colours of the three roles; an absent role is not drawn.
type Roles = [Option<Rgb>; 3];

/// One layer of a file as an SVG of its own: role `keep` (or the blades for `None`) stays painted, every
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

/// The four shapes of a glyph: the three roles and the line. A layer the file does not paint is `None`. At a `step` of its
/// gesture (`super::signs`) the parts that move are drawn where they are then.
fn shapes(glyph: Glyph, step: Option<u8>) -> [Option<Shape>; 4] {
    type Read = HashMap<(Glyph, Option<u8>), [Option<Shape>; 4]>;
    thread_local! {
        static READ: RefCell<Read> = RefCell::default();
    }
    if let Some(shapes) = READ.with_borrow(|read| read.get(&(glyph, step)).cloned()) {
        return shapes;
    }
    // A part that does not move is the same shape in every step.
    let rest = step.map(|_| shapes(glyph, None));
    let source = std::str::from_utf8(glyph.svg()).unwrap_or_default();
    let read = |role: usize| {
        let mut svg = layer(source, (role < 3).then_some(role));
        // A layer that paints nothing is left out rather than drawn empty.
        if !svg.contains("#000000") {
            return None;
        }
        if let (Some(step), Some(rest)) = (step, &rest) {
            let Some(moved) = super::signs::moved(glyph, role, step, &svg) else {
                return rest[role].clone();
            };
            svg = moved;
        }
        xen_vector::shape(svg.as_bytes()).ok()
    };
    let shapes = [read(0), read(1), read(2), read(3)];
    READ.with_borrow_mut(|read| read.insert((glyph, step), shapes.clone()));
    shapes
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
            Workspace::Installed => Self::Program,
            Workspace::Device => Self::Performance,
            Workspace::Resources => Self::Performance,
            Workspace::Services => Self::Services,
            Workspace::Containers => Self::Containers,
            Workspace::Plugins | Workspace::PluginView => Self::Extension,
        }
    }

    pub(super) fn section(section: crate::app::preferences::Section) -> Self {
        use crate::app::preferences::Section;
        match section {
            Section::Overview => Self::Overview,
            Section::Language => Self::Language,
            Section::Appearance => Self::Contrast,
            Section::Display => Self::Display,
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
            Self::Attach => include_bytes!("../../assets/icons/attach.svg"),
            Self::Float => include_bytes!("../../assets/icons/float.svg"),
            Self::Close => include_bytes!("../../assets/icons/close.svg"),
            Self::Back => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M10 3L5 8L10 13" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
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
            Self::Overview => include_bytes!("../../assets/icons/overview.svg"),
            Self::Language => include_bytes!("../../assets/icons/language.svg"),
            Self::Display => include_bytes!("../../assets/icons/display.svg"),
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

    fn paint_roles<A: Copy>(
        self,
        scene: &mut Scene<A>,
        rect: Rect,
        line: Rgb,
        roles: Roles,
        step: Option<u8>,
    ) {
        let [first, second, third, blades] = shapes(self, step);
        for (shape, colour) in [first, second, third]
            .into_iter()
            .zip(roles)
            .chain([(blades, Some(line))])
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
        self.paint_at(scene, rect, theme, line, ground, None);
    }

    /// The same at a `step` of its gesture (`super::signs`).
    pub(super) fn paint_at<A: Copy>(
        self,
        scene: &mut Scene<A>,
        rect: Rect,
        theme: Palette,
        line: Rgb,
        ground: Rgb,
        step: Option<u8>,
    ) {
        let line = if line == theme.muted {
            resting(theme, ground)
        } else {
            line
        };
        self.paint_roles(scene, rect, line, hues(theme), step);
    }

    /// The glyph in one colour, fills included.
    pub(super) fn paint_mono<A: Copy>(self, scene: &mut Scene<A>, rect: Rect, color: Rgb) {
        self.paint_roles(scene, rect, color, [Some(color); 3], None);
    }

    /// The picture of a place in the navigation: its line in the resting ink, or in the text colour when it is the one shown.
    pub(super) fn paint_navigation<A: Copy>(
        self,
        scene: &mut Scene<A>,
        rect: Rect,
        theme: Palette,
        selected: bool,
        step: Option<u8>,
    ) {
        let line = if selected {
            theme.text
        } else {
            theme.navigation_ink(false)
        };
        let step = if selected {
            super::signs::open(step)
        } else {
            step
        };
        self.paint_roles(scene, rect, line, hues(theme), step);
    }
}

/// The woman of the site's first page before her ring, for the About page: decoded once, when that page is first opened.
pub(super) fn portrait() -> Option<xen::Picture> {
    thread_local! {
        static HER: Option<xen::Picture> = decode_png(include_bytes!("../../assets/portrait.png"));
    }
    HER.with(Clone::clone)
}

/// She alone, for the head of a page.
pub(super) fn her() -> Option<xen::Picture> {
    thread_local! {
        static HER: Option<xen::Picture> = decode_png(include_bytes!("../../assets/her.png"));
    }
    HER.with(Clone::clone)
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

    const EVERY_GLYPH: [Glyph; 35] = [
        Glyph::Settings,
        Glyph::More,
        Glyph::Sidebar,
        Glyph::DockLeft,
        Glyph::DockRight,
        Glyph::Attach,
        Glyph::Float,
        Glyph::Close,
        Glyph::Back,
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
        Glyph::Overview,
        Glyph::Language,
        Glyph::Display,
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
    fn every_glyph_has_its_blades() {
        // Close is a cross in one colour by design.
        for glyph in EVERY_GLYPH
            .into_iter()
            .filter(|glyph| !matches!(glyph, Glyph::Close))
        {
            assert!(shapes(glyph, None)[3].is_some(), "{glyph:?} draws no blade");
        }
    }

    #[test]
    fn every_step_of_every_gesture_is_a_drawing() {
        for glyph in EVERY_GLYPH {
            let rest = shapes(glyph, None).map(|shape| shape.is_some());
            for step in (1..=34).chain(100..=134) {
                let drawn = shapes(glyph, Some(step)).map(|shape| shape.is_some());
                assert_eq!(drawn, rest, "{glyph:?} at {step}");
            }
        }
    }

    #[test]
    fn the_portrait_decodes() {
        assert!(portrait().is_some());
        assert!(her().is_some());
    }
}
