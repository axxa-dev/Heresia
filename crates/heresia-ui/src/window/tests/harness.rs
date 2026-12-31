//! A window driven like the person would: found by what it shows and names, pressed, typed at and scrolled.
use super::*;

/// A worker that reads what the host sends and answers nothing until its input closes: `cat` would echo the
/// host's own events back, which the host rightly stops as a protocol violation.
#[cfg(unix)]
pub(super) const QUIET_WORKER: &str = "tail";

pub(super) struct H {
    pub w: xen::Headless<Window>,
    width: u32,
    height: u32,
    /// The extensions installed in this window's fixture runtime.
    packages: Vec<crate::plugin_host::Package>,
}

impl H {
    pub fn new(app: Workbench) -> Self {
        Self::sized(app, (1180, 780))
    }

    pub fn sized(app: Workbench, (width, height): (u32, u32)) -> Self {
        let window = Window::new(app, Arc::default(), Rc::default())
            .expect("the embedded typeface is a font");
        let mut h = Self {
            w: xen::Headless::new(window, width, height),
            width,
            height,
            packages: Vec::new(),
        };
        h.settle();
        h
    }

    /// The workbench with eight synthetic processes and no owner.
    pub fn fixture() -> Self {
        Self::fixture_sized((1180, 780))
    }

    pub fn fixture_sized(size: (u32, u32)) -> Self {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            "test".into(),
            Services::default(),
            None,
        );
        app.set_snapshot(crate::view::synthetic(8));
        Self::sized(app, size)
    }

    pub fn app(&self) -> &Workbench {
        &self.w.app().app
    }

    pub fn app_mut(&mut self) -> &mut Workbench {
        &mut self.w.app_mut().app
    }

    pub fn ui(&self) -> &Ui {
        &self.w.app().ui
    }

    pub fn view(&self) -> &Window {
        self.w.app()
    }

    pub fn window(&mut self) -> &mut Window {
        self.w.app_mut()
    }

    /// The desktop shows windows attached to this one, as the engine's Wayland host reports it; `maximized` is
    /// whether the window fills the screen.
    pub fn desktop_with_attached_windows(&mut self, maximized: bool) {
        let mut state = xen::WindowState::new((self.width as f32, self.height as f32), 1.);
        state.satellites = true;
        state.maximized = maximized;
        self.w.window(state);
        self.settle();
    }

    /// What is on the screen: the windows attached to this one, the topmost first, and the window.
    pub fn scenes(&self) -> impl Iterator<Item = &xen::Scene<Action>> {
        let window = self.w.scene();
        let attached = window.satellites().iter().rev();
        attached
            .filter_map(|satellite| self.w.satellite(satellite.id))
            .chain(std::iter::once(window))
    }

    /// Let animations and timers run out and compose again.
    pub fn settle(&mut self) {
        for _ in 0..6 {
            self.w.advance(Duration::from_millis(120));
            self.w.frame();
        }
    }

    /// The topmost unblocked described region named `name`, of any role. A control wins over a passage of text
    /// that only repeats its name, such as its tooltip.
    pub fn named(&self, name: &str) -> Option<Rect> {
        self.scenes().find_map(|scene| Self::named_in(scene, name))
    }

    fn named_in(scene: &xen::Scene<Action>, name: &str) -> Option<Rect> {
        let regions = || {
            scene
                .described()
                .iter()
                .rev()
                .filter(|region| !region.blocked && scene.name(region) == name)
        };
        regions()
            .find(|region| region.target.is_some())
            .or_else(|| regions().next())
            .map(|region| region.bounds)
    }

    /// Where `text` is shown: a region named so, or a run of text that reads exactly so and is not clipped away.
    pub fn visible(&self, text: &str) -> Option<(f32, f32)> {
        self.scenes()
            .find_map(|scene| Self::visible_in(scene, text))
    }

    /// The same in the window alone, whatever the windows attached to it show.
    pub fn visible_in_window(&self, text: &str) -> Option<(f32, f32)> {
        Self::visible_in(self.w.scene(), text)
    }

    fn visible_in(scene: &xen::Scene<Action>, text: &str) -> Option<(f32, f32)> {
        if let Some(r) = Self::named_in(scene, text) {
            return Some((r.x + r.w / 2., r.y + r.h / 2.));
        }
        // The runs of text drawn and seen, in paint order: a wrapped passage is one run per line.
        let runs: Vec<(&str, (f32, f32))> = scene
            .primitives
            .iter()
            .filter_map(|primitive| match primitive {
                xen::Primitive::Text {
                    x,
                    y,
                    size,
                    range,
                    clip,
                    ..
                } if clip.w > 0. && clip.h > 0. => {
                    let point = (x + 2., y + size * 0.6);
                    let seen = point.0 >= clip.x
                        && point.0 <= clip.x + clip.w
                        && point.1 >= clip.y
                        && point.1 <= clip.y + clip.h;
                    seen.then(|| (scene.text.get(range.clone()).unwrap_or_default(), point))
                }
                _ => None,
            })
            .collect();
        if let Some((_, point)) = runs.iter().rev().find(|(run, _)| *run == text) {
            return Some(*point);
        }
        // A passage broken into lines reads as its lines joined by the spaces the breaks took.
        let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let wanted = words(text);
        (0..runs.len()).find_map(|start| {
            let mut joined = Vec::new();
            for (run, _) in &runs[start..] {
                joined.extend(words(run));
                if joined.len() >= wanted.len() {
                    break;
                }
            }
            (joined == wanted).then_some(runs[start].1)
        })
    }

    /// The name of the control the keyboard is on: in an open menu, the entry it moves along.
    pub fn focused(&self) -> Option<String> {
        if let Some(entry) = crate::window::menu::keyboard_entry(self.view()) {
            return Some(entry);
        }
        if let Some(button) = crate::window::confirmation::keyboard_button(self.view()) {
            return Some(button);
        }
        if let Some(disc) = crate::window::window_frame::keyboard_disc(self.view()) {
            return Some(disc);
        }
        let scene = self.w.scene();
        let focused = scene.feedback.focused?;
        scene
            .described()
            .iter()
            .rev()
            .find(|region| region.target == Some(focused))
            .map(|region| scene.name(region).into_owned())
    }

    /// Whether a passage the window draws reads `text` somewhere in it: a wrapped paragraph is found by one of
    /// its sentences. Line breaks count as spaces.
    pub fn reads(&self, text: &str) -> bool {
        let scene = self.w.scene();
        let drawn: Vec<&str> = scene
            .primitives
            .iter()
            .filter_map(|primitive| match primitive {
                xen::Primitive::Text { range, clip, .. } if clip.w > 0. && clip.h > 0. => {
                    scene.text.get(range.clone())
                }
                _ => None,
            })
            .flat_map(str::split_whitespace)
            .collect();
        let wanted: Vec<&str> = text.split_whitespace().collect();
        !wanted.is_empty() && drawn.windows(wanted.len()).any(|words| words == wanted)
    }

    pub fn shows(&self, text: &str) -> bool {
        self.visible(text).is_some()
    }

    pub fn bounds(&self, name: &str) -> Rect {
        self.named(name)
            .unwrap_or_else(|| panic!("missing visible control: {name}"))
    }

    pub fn click(&mut self, text: &str) {
        let (x, y) = self
            .visible(text)
            .unwrap_or_else(|| panic!("missing visible control: {text}"));
        self.click_at(x, y);
    }

    pub fn click_at(&mut self, x: f32, y: f32) {
        self.w.click(x, y);
        self.settle();
    }

    pub fn secondary(&mut self, text: &str) {
        let (x, y) = self
            .visible(text)
            .unwrap_or_else(|| panic!("missing {text}"));
        self.w.secondary_click(x, y);
        self.settle();
    }

    pub fn key(&mut self, key: KeyValue<'_>, modifiers: xen::Modifiers) {
        let mut stroke = xen::Keystroke::new(key);
        stroke.modifiers = modifiers;
        self.w.key(stroke);
        self.settle();
    }

    pub fn named_key(&mut self, key: NamedKey) {
        self.key(KeyValue::Named(key), xen::Modifiers::default());
    }

    pub fn escape(&mut self) {
        self.named_key(NamedKey::Escape);
    }

    pub fn type_text(&mut self, text: &str) {
        self.w.type_text(text);
        self.settle();
    }

    pub fn wheel(&mut self, (x, y): (f32, f32), dy: f32) {
        self.w.wheel_by(x, y, (0., dy), true);
        self.settle();
    }

    /// One report of a wheel and the one frame it asks for.
    pub fn wheel_only(&mut self, (x, y): (f32, f32), dy: f32) {
        self.w.wheel_by(x, y, (0., dy), true);
        self.w.advance(Duration::from_millis(6));
        self.w.frame();
    }

    /// How many texts and how many primitives of any kind the window has now.
    pub fn primitives(&self) -> (usize, usize) {
        let all = &self.w.scene().primitives;
        let text = |one: &&xen::Primitive| matches!(one, xen::Primitive::Text { .. });
        (all.iter().filter(text).count(), all.len())
    }

    /// Drag with the primary pointer from one point to another in small steps, as a hand does.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.hold(from, to);
        self.release(to);
    }

    /// Press at `from` and take the pointer to `to` in small steps, still holding it.
    pub fn hold(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.w.press(xen::Pointer::Mouse, from.0, from.1);
        self.w.frame();
        self.move_held(from, to);
    }

    /// Take the held pointer from `from` to `to` in small steps.
    pub fn move_held(&mut self, from: (f32, f32), to: (f32, f32)) {
        for step in 1..=12 {
            let t = step as f32 / 12.;
            self.w.advance(Duration::from_millis(16));
            self.w.move_to(
                xen::Pointer::Mouse,
                from.0 + (to.0 - from.0) * t,
                from.1 + (to.1 - from.1) * t,
            );
            self.w.frame();
        }
        self.settle();
    }

    /// Take the held pointer out of the window at `at`, as a desktop reports a pointer that left it.
    pub fn leave(&mut self, at: (f32, f32)) {
        self.w.leave(xen::Pointer::Mouse, at.0, at.1);
        self.settle();
    }

    pub fn release(&mut self, at: (f32, f32)) {
        self.w.release(xen::Pointer::Mouse, at.0, at.1);
        self.settle();
    }

    /// Let timers run for `ms` milliseconds, a frame every 16.
    pub fn wait(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(16) {
            self.w.advance(Duration::from_millis(16));
            self.w.frame();
        }
    }

    /// Where the first run of text reading `text` is laid out, whether or not a clip hides it: the one in the page,
    /// before anything painted over it repeats it.
    pub fn laid_out(&self, text: &str) -> Option<(f32, f32)> {
        let scene = self.w.scene();
        let runs = || {
            scene
                .primitives
                .iter()
                .filter_map(|primitive| match primitive {
                    xen::Primitive::Text {
                        x, y, size, range, ..
                    } => Some((
                        scene.text.get(range.clone()).unwrap_or_default(),
                        (x + 2., y + size * 0.6),
                    )),
                    _ => None,
                })
        };
        runs().find(|(run, _)| *run == text).map(|(_, point)| point)
    }

    /// A control's left, top, width and height.
    pub fn control_bounds(&self, name: &str) -> (f32, f32, f32, f32) {
        let r = self.bounds(name);
        (r.x, r.y, r.w, r.h)
    }

    /// Where a run of text reading `text` starts, and its middle height.
    pub fn label_start(&self, text: &str) -> Option<(f32, f32)> {
        self.laid_out(text).map(|(x, y)| (x - 2., y))
    }

    /// Opening a process on one press shows its properties.
    pub fn open_on_select(&mut self) {
        self.app_mut().config.quick_view_on_select = true;
        self.settle();
    }

    /// Properties open on one press, docked at the side.
    pub fn docked_panel(&mut self) {
        let app = self.app_mut();
        app.config.quick_view_on_select = true;
        app.config.inspector_placement = crate::config::InspectorPlacement::Docked;
        self.settle();
    }

    pub fn click_point(&mut self, (x, y): (f32, f32)) {
        self.click_at(x, y);
    }

    /// Move the mouse over `at` without pressing, and let what it brings out come out: 160 ms pass, as long as
    /// a menu or a batch takes to appear and less than any grace or guard that starts here.
    pub fn pointer_to(&mut self, (x, y): (f32, f32)) {
        self.w.move_to(xen::Pointer::Mouse, x, y);
        self.w.frame();
        for _ in 0..10 {
            self.w.advance(Duration::from_millis(16));
            self.w.frame();
        }
    }

    pub fn press_at(&mut self, (x, y): (f32, f32)) {
        self.w.press(xen::Pointer::Mouse, x, y);
        self.settle();
    }

    /// A wheel turned at `at`: positive `dy` scrolls back toward the top, as the person's content moves down.
    pub fn scroll_at(&mut self, (x, y): (f32, f32), (dx, dy): (f32, f32)) {
        self.w.wheel_by(x, y, (-dx, -dy), true);
        self.settle();
    }

    pub fn scroll_settings_by(&mut self, offset: f32) {
        self.scroll_at((690., 520.), (0., offset));
    }

    /// The picture drawn just left of the text `text` and level with it, as what tells pictures apart: the pixels of
    /// an image, or the drawings and inks of a glyph.
    pub fn icon_left_of(&self, text: &str) -> Option<Vec<(usize, u32)>> {
        let scene = self.w.scene();
        let (x, middle) = scene
            .primitives
            .iter()
            .find_map(|primitive| match primitive {
                xen::Primitive::Text {
                    x, y, size, range, ..
                } if scene.text.get(range.clone()) == Some(text) => Some((*x, y + size * 0.55)),
                _ => None,
            })?;
        // An unselected tab's glyph sits 4 px lower than its label's middle, until the tab is chosen.
        let beside = |rect: &Rect| {
            (-0.5..=14.).contains(&(x - (rect.x + rect.w)))
                && (rect.y + rect.h / 2. - middle).abs() <= 6.
        };
        let parts: Vec<(usize, u32)> = scene
            .primitives
            .iter()
            .filter_map(|primitive| match primitive {
                xen::Primitive::Image { rect, image, .. } if beside(rect) => {
                    Some((image.resource().id(), u32::MAX))
                }
                xen::Primitive::Shape {
                    rect, shape, color, ..
                } if beside(rect) => Some((shape.id(), *color)),
                _ => None,
            })
            .collect();
        (!parts.is_empty()).then_some(parts)
    }

    /// Install, approve with every capability it declares, and run an extension whose worker is
    /// [`QUIET_WORKER`]: what the window's own updates keep running.
    #[cfg(unix)]
    pub fn attach_plugin(&mut self, manifest: heresia_api::api::Manifest) {
        let grants: std::collections::BTreeSet<_> = manifest.capabilities.iter().copied().collect();
        self.packages
            .retain(|package| package.manifest.id != manifest.id);
        self.packages.push(crate::plugin_host::Package {
            manifest: manifest.clone(),
            directory: None,
            digest: "fixture".into(),
            launch: crate::plugin_host::Launch::Fixture(QUIET_WORKER.into()),
        });
        let packages = self.packages.clone();
        let app = self.app_mut();
        app.config.plugins.insert(
            manifest.id.clone(),
            crate::config::PluginConfig {
                enabled: true,
                digest: "fixture".into(),
                granted_capabilities: Some(grants.clone()),
                ..Default::default()
            },
        );
        app.plugins.set_fixture_packages(packages);
        let worker = heresia_plugins::service::Service::spawn(
            std::path::Path::new(QUIET_WORKER),
            &[],
            None,
            None,
        )
        .expect("the quiet worker starts");
        app.plugins
            .host
            .attach(manifest, "fixture".into(), grants, worker);
    }

    /// The colour drawn at a point of the window, as red, green and blue.
    pub fn pixel(&mut self, x: f32, y: f32) -> [u8; 3] {
        let width = self.width as usize;
        let at = (y.floor() as usize) * width + x.floor() as usize;
        let [_, red, green, blue] = self.w.pixels()[at].to_be_bytes();
        [red, green, blue]
    }

    /// The colours drawn in `rect`, row by row.
    pub fn pixels_in(&mut self, rect: Rect) -> Vec<u32> {
        let width = self.width as usize;
        let pixels = self.w.pixels();
        let (left, top) = (rect.x.ceil() as usize, rect.y.ceil() as usize);
        let (right, bottom) = (
            (rect.x + rect.w).floor() as usize,
            (rect.y + rect.h).floor() as usize,
        );
        (top..bottom)
            .flat_map(|y| pixels[y * width + left..y * width + right].to_vec())
            .collect()
    }

    /// Scroll Settings' page until `text` shows.
    pub fn reveal_settings(&mut self, text: &str) {
        for _ in 0..40 {
            if self.shows(text) {
                return;
            }
            self.wheel((690., 520.), 64.);
        }
        assert!(self.shows(text), "not reachable in Settings: {text}");
    }
}
