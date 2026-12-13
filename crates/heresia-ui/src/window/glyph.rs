//! Theme-coloured UI glyphs from the pinned IconPark assets in the crate.
//!
//! Each SVG uses `currentColor` for its outline and three roles for broad tint and details.
//! Settings leaves the broad tint empty and uses the configured accent for the details.
//! Rasters are shared by glyph, size and the effective colours.

use super::{ColorRole, Size, SvgViewer, Theme, Workspace};
use freya_core::{
    elements::image::{Image, ImageHandle},
    prelude::*,
};
use freya_engine::prelude::{FontMgr, raster_n32_premul, svg};
use heresia_core::{ProcessContext, ProcessRow};
use std::{cell::RefCell, collections::HashMap, fmt::Write as _};

pub(super) const CONTROL_SIZE: f32 = 18.;
pub(super) const TAB_SIZE: f32 = 24.;
pub(super) const ROW_SIZE: f32 = 18.;
/// The native 64 px window raster comes from the approved icon with its background.
pub(super) const APP_ICON_PNG: &[u8] =
    include_bytes!("../../../../assets/icon/heresia-window-icon.png");

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub(super) enum Glyph {
    Settings,
    More,
    Sidebar,
    DockRight,
    Float,
    Close,
    Bell,
    Search,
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

/// Muted text is a translucent outline in the dark theme. Give the icon its own opaque resting
/// ink rather than blending the line over its coloured fill and dimming the fill a second time.
fn resting_ink(muted: Color, text: Color, surface: Color) -> Color {
    let blend = |muted_channel, text_channel, surface_channel| {
        let alpha = f32::from(muted.a()) / 255.;
        let visible = f32::from(muted_channel) * alpha + f32::from(surface_channel) * (1. - alpha);
        (visible * 0.65 + f32::from(text_channel) * 0.35).round() as u8
    };
    Color::from_rgb(
        blend(muted.r(), text.r(), surface.r()),
        blend(muted.g(), text.g(), surface.g()),
        blend(muted.b(), text.b(), surface.b()),
    )
}

fn appearance(ink: Color) -> (Color, bool) {
    let Some(theme) = try_consume_context::<State<Theme>>() else {
        return (ink, true);
    };
    let theme = theme.peek();
    let page = theme.color(ColorRole::Background);
    let dark = u16::from(page.r()) + u16::from(page.g()) + u16::from(page.b()) < 384;
    let ink = if ink == theme.color(ColorRole::TextSecondary) {
        resting_ink(ink, theme.color(ColorRole::TextPrimary), page)
    } else {
        ink
    };
    (ink, dark)
}

/// The line colour and the fills of a navigation picture; see [`Glyph::draw_navigation`].
fn navigation_roles(theme: super::Palette, selected: bool) -> (Color, Roles) {
    let ink = if selected {
        theme.text
    } else {
        theme.navigation_ink(false)
    };
    // The accent lightened halfway toward white: lighter than the main shape on a dark page and on
    // a light one alike.
    let soft = |channel: u8| (u16::from(channel) + 255).div_ceil(2) as u8;
    let accent = theme.accent;
    let soft = Color::from_rgb(soft(accent.r()), soft(accent.g()), soft(accent.b()));
    (ink, [Some(accent), Some(soft), Some(soft)])
}

impl Hue {
    /// The hue on dark or light surfaces; the light variants keep 3:1 against white.
    fn color(self, dark: bool) -> Color {
        let (r, g, b) = match (self, dark) {
            (Self::Mint, true) => (122, 214, 197),
            (Self::Amber, true) => (242, 166, 90),
            (Self::Coral, true) => (238, 123, 100),
            (Self::Cream, true) => (247, 241, 227),
            (Self::Mint, false) => (14, 128, 110),
            (Self::Amber, false) => (184, 98, 10),
            (Self::Coral, false) => (204, 70, 46),
            (Self::Cream, false) => (58, 74, 116),
        };
        Color::from_rgb(r, g, b)
    }
}

type Roles = [Option<Color>; 3];

/// Resolve paint in one pass, keeping absent fills transparent.
fn recolour(source: &str, roles: Roles) -> String {
    const TOKENS: [&str; 3] = ["#7AD6C5", "#F2A65A", "#EE7B64"];
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find('#') {
        let (before, token) = rest.split_at(at);
        out.push_str(before);
        if let Some(role) = TOKENS.iter().position(|known| token.starts_with(known)) {
            if let Some(color) = roles[role] {
                let _ = write!(out, "#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b());
            } else {
                out.push_str("none");
            }
            rest = &token[TOKENS[role].len()..];
        } else {
            out.push('#');
            rest = &token[1..];
        }
    }
    out.push_str(rest);
    out
}

#[derive(Default)]
struct RasterCache {
    scale: u64,
    entries: HashMap<(Glyph, i32, Color, Roles), ImageHandle>,
}

thread_local! {
    static RASTERS: RefCell<RasterCache> = RefCell::default();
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

    pub(super) fn section(section: super::preferences::Section) -> Self {
        use super::preferences::Section;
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
            Self::DockRight => include_bytes!("../../assets/icons/dock-right.svg"),
            Self::Float => include_bytes!("../../assets/icons/float.svg"),
            Self::Close => include_bytes!("../../assets/icons/close.svg"),
            Self::Bell => include_bytes!("../../assets/icons/bell.svg"),
            Self::Search => include_bytes!("../../assets/icons/search.svg"),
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
            | Self::DockRight
            | Self::Float
            | Self::More
            | Self::Program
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

    pub(super) fn draw(self, size: f32, color: Color) -> Image {
        let (color, dark) = appearance(color);
        self.draw_with_roles(size, color, self.hues().map(|hue| Some(hue.color(dark))))
    }

    pub(super) fn draw_mono(self, size: f32, color: Color) -> Image {
        self.draw_with_roles(size, color, [Some(color); 3])
    }

    pub(super) fn draw_settings(self, size: f32, theme: super::Palette) -> Image {
        let ink = resting_ink(theme.muted, theme.text, theme.panel);
        self.draw_with_roles(size, ink, [None, Some(theme.accent), Some(theme.accent)])
    }

    /// A navigation picture as Peersus draws its places: the main shape in the accent, the other
    /// shapes in a lighter accent, and the line in the resting ink, or in the text colour on the
    /// selected tab so that the line stays apart from an accent-filled shape.
    pub(super) fn draw_navigation(self, size: f32, theme: super::Palette, selected: bool) -> Image {
        let (ink, roles) = navigation_roles(theme, selected);
        self.draw_with_roles(size, ink, roles)
    }

    fn draw_with_roles(self, size: f32, color: Color, roles: Roles) -> Image {
        let scale = *Platform::get().current_window().scale_factor.read();
        let pixels = (size * scale as f32).round().max(1.) as i32;
        let key = (self, pixels, color, roles);
        let handle = RASTERS.with_borrow_mut(|cache| {
            if cache.scale != scale.to_bits() {
                cache.scale = scale.to_bits();
                cache.entries.clear();
            }
            if let Some(raster) = cache.entries.get(&key) {
                return raster.clone();
            }
            if cache.entries.len() == 72 {
                cache.entries.clear();
            }
            let raster = self.rasterize_roles(pixels, color, roles);
            cache.entries.insert(key, raster.clone());
            raster
        });
        decorative(
            image(handle)
                .width(Size::px(size))
                .height(Size::px(size))
                .snap_to_grid(true),
        )
    }

    fn rasterize_roles(self, pixels: i32, color: Color, roles: Roles) -> ImageHandle {
        let source = std::str::from_utf8(self.svg()).expect("embedded glyph SVG is UTF-8");
        let svg = recolour(source, roles);
        let mut dom = svg::Dom::from_bytes(svg.as_bytes(), FontMgr::empty())
            .expect("embedded glyph SVG must be valid");
        dom.set_container_size((pixels, pixels));
        let mut root = dom.root();
        let size = svg::Length::new(pixels as f32, svg::LengthUnit::PX);
        root.set_width(size);
        root.set_height(size);
        root.set_color(color.into());
        let mut surface = raster_n32_premul((pixels, pixels))
            .expect("a surface for an embedded glyph must be available");
        dom.render(surface.canvas());
        ImageHandle::new(surface.image_snapshot(), Bytes::new())
    }
}

pub(super) fn decorative<T: AccessibilityExt + EffectExt>(mut viewer: T) -> T {
    viewer.effect_mut().interactive = false.into();
    viewer.a11y_builder(|node| node.set_hidden())
}

pub(super) fn about_icon(dark: bool) -> SvgViewer {
    const DARK: &[u8] =
        include_bytes!("../../../../assets/icon/heresia-cu-fundal-dark-preview.svg");
    const LIGHT: &[u8] =
        include_bytes!("../../../../assets/icon/heresia-cu-fundal-light-preview.svg");
    let dark_or_light = if dark { DARK } else { LIGHT };
    SvgViewer::new((("Heresia icon", dark), dark_or_light))
        .width(Size::px(64.))
        .height(Size::px(64.))
        .a11y_alt("Heresia icon")
        .asset_age(std::time::Duration::ZERO)
        .show_loader(false)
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

    const EVERY_GLYPH: [Glyph; 22] = [
        Glyph::Settings,
        Glyph::More,
        Glyph::Sidebar,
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
        Glyph::Contrast,
        Glyph::Table,
        Glyph::Layout,
        Glyph::Keyboard,
        Glyph::Shield,
        Glyph::Diagnostics,
        Glyph::Info,
    ];

    fn luminance(color: Color) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The straight (unpremultiplied) colours of the mostly opaque pixels of a raster.
    fn opaque_colors(handle: &ImageHandle) -> Vec<[u8; 3]> {
        let pixmap = handle.image.peek_pixels().expect("a raster image");
        let bytes = pixmap.bytes().expect("raster bytes");
        bytes
            .chunks_exact(4)
            .filter(|pixel| pixel[3] >= 60)
            .map(|pixel| {
                let straight =
                    |channel: u8| (u16::from(channel) * 255 / u16::from(pixel[3])).min(255) as u8;
                [straight(pixel[0]), straight(pixel[1]), straight(pixel[2])]
            })
            .collect()
    }

    fn near(found: [u8; 3], wanted: Color) -> bool {
        let wanted = [wanted.r(), wanted.g(), wanted.b()];
        let distance = |pixel: [u8; 3]| {
            pixel
                .iter()
                .zip(wanted)
                .map(|(a, b)| i16::from(*a).abs_diff(i16::from(b)))
                .max()
                .unwrap()
        };
        // The raster is BGRA or RGBA by platform.
        distance(found) <= 16 || distance([found[2], found[1], found[0]]) <= 16
    }

    #[test]
    fn role_colours_are_replaced_in_one_pass() {
        // Mint, Amber, Coral rotated by one: a second pass over the result would turn spark into warm.
        let roles = [Hue::Amber, Hue::Coral, Hue::Mint].map(|hue| Some(hue.color(true)));
        let svg =
            r##"<a fill="#7AD6C5"/><b stroke="#F2A65A"/><c fill="#EE7B64"/><d fill="#abcdef"/>"##;
        assert_eq!(
            recolour(svg, roles),
            r##"<a fill="#F2A65A"/><b stroke="#EE7B64"/><c fill="#7AD6C5"/><d fill="#abcdef"/>"##
        );
    }

    #[test]
    fn hues_keep_three_to_one_on_both_surfaces() {
        for (dark, surface) in [(true, Color::BLACK), (false, Color::WHITE)] {
            for hue in [Hue::Mint, Hue::Amber, Hue::Coral, Hue::Cream] {
                let color = hue.color(dark);
                assert!(contrast(color, surface) >= 3., "{hue:?} dark={dark}");
            }
        }
    }

    #[test]
    fn every_glyph_is_drawn_in_its_own_hues_beside_the_ink() {
        for glyph in EVERY_GLYPH {
            for dark in [true, false] {
                let ink = if dark {
                    Color::WHITE
                } else {
                    Color::from_rgb(30, 38, 45)
                };
                let roles = glyph.hues().map(|hue| Some(hue.color(dark)));
                let colors = opaque_colors(&glyph.rasterize_roles(48, ink, roles));
                let hues = glyph.hues();
                let mut distinct = hues.to_vec();
                distinct.dedup();
                let shown = distinct
                    .iter()
                    .filter(|hue| {
                        let wanted = hue.color(dark);
                        colors.iter().any(|&pixel| near(pixel, wanted))
                    })
                    .count();
                assert!(
                    shown >= distinct.len().min(2),
                    "{glyph:?} dark={dark} shows {shown} of {distinct:?}"
                );
                if !matches!(glyph, Glyph::Close | Glyph::More) {
                    assert!(
                        colors.iter().any(|&pixel| near(pixel, ink)),
                        "{glyph:?} dark={dark} lost its line"
                    );
                }
            }
        }
    }

    #[test]
    fn every_settings_section_has_its_own_picture() {
        use super::super::preferences::Section;
        let sections = [
            Section::Appearance,
            Section::Tables,
            Section::Navigation,
            Section::Monitoring,
            Section::Keyboard,
            Section::Plugins,
            Section::Permissions,
            Section::Diagnostics,
            Section::About,
        ];
        let mut pictures: Vec<u8> = sections
            .iter()
            .map(|section| Glyph::section(*section) as u8)
            .collect();
        pictures.sort_unstable();
        pictures.dedup();
        assert_eq!(pictures.len(), sections.len());
    }

    #[test]
    fn navigation_pictures_fill_their_shapes_with_the_accent_and_mark_the_selected_line() {
        use super::super::{Config, Palette};
        for dark in [false, true] {
            let theme = Palette::of(&Config {
                dark,
                accent: [197, 95, 151],
                ..Config::default()
            });
            let resting = theme.navigation_ink(false);
            assert!(contrast(resting, theme.background) >= 3.);
            for glyph in [
                Glyph::Apps,
                Glyph::Performance,
                Glyph::Services,
                Glyph::Containers,
            ] {
                let mut lines = Vec::new();
                for selected in [false, true] {
                    let (ink, roles) = navigation_roles(theme, selected);
                    let pixels = opaque_colors(&glyph.rasterize_roles(32, ink, roles));
                    assert!(
                        pixels.iter().any(|&pixel| near(pixel, theme.accent)),
                        "{glyph:?} dark={dark} selected={selected} has no accent shape"
                    );
                    assert!(
                        pixels.iter().any(|&pixel| near(pixel, ink)),
                        "{glyph:?} dark={dark} selected={selected} has no line"
                    );
                    lines.push(ink);
                }
                assert_eq!(lines[0], resting);
                assert_ne!(
                    lines[1], theme.accent,
                    "a selected line must not vanish in its fill"
                );
            }
        }
    }
}
