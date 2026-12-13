use super::*;

pub(in crate::window) fn motion_reduced(app: &Workbench) -> bool {
    app.config.reduce_motion || app.window_hidden
}

/// Animate only on a route/visibility change, never on telemetry or resize.
#[derive(Clone, PartialEq)]
struct Motion {
    route: Option<Workspace>,
    open: bool,
    instant: bool,
    geometry: [f32; 3],
}

impl Motion {
    fn new(app: &Workbench, route: Option<Workspace>, open: bool, width: f32) -> Self {
        let bounds = *Platform::get().current_window().root_size.read();
        Self {
            route,
            open,
            instant: motion_reduced(app)
                || app.settings_open
                || AnimationClock::get().speed() >= AnimationClock::MAX_SPEED,
            geometry: [bounds.width, bounds.height, width],
        }
    }

    fn progress(&self) -> f32 {
        use freya_animation::prelude::{
            AnimNum, Ease, Function, OnChange, OnCreation, use_animation_with_dependencies,
        };
        let previous = use_hook(|| Rc::new(RefCell::new(None::<Self>)));
        let value = use_hook(|| Rc::new(Cell::new(1_f32)));
        let from = value.clone();
        let animation = use_animation_with_dependencies(self, move |config, motion| {
            let old = previous.replace(Some(motion.clone()));
            let to = f32::from(motion.open);
            config.on_creation(OnCreation::Finish);
            let route_changed = old.as_ref().is_some_and(|old| old.route != motion.route);
            let moving = !motion.instant
                && old.is_some_and(|old| {
                    !old.instant
                        && old.geometry == motion.geometry
                        && (route_changed || old.open != motion.open)
                });
            let start = if moving {
                config.on_change(OnChange::Rerun);
                if route_changed { 0. } else { from.get() }
            } else {
                config.on_change(OnChange::Finish);
                to
            };
            let duration = if motion.route.is_some() { 200 } else { 185 };
            AnimNum::new(start, to)
                .time(((to - start).abs() * duration as f32).round().max(36.) as u64)
                .function(Function::Cubic)
                .ease(Ease::Out)
        });
        let progress = animation.get().value();
        value.set(progress);
        progress
    }
}

#[derive(PartialEq)]
pub(in crate::window) struct WorkspaceFade {
    motion: Motion,
    content: Element,
}

impl WorkspaceFade {
    pub fn new(app: &Workbench, content: Element) -> Self {
        Self {
            motion: Motion::new(app, Some(app.config.last_workspace), true, 0.),
            content,
        }
    }
}

impl Component for WorkspaceFade {
    fn render(&self) -> impl IntoElement {
        let progress = self.motion.progress();
        rect()
            .expanded()
            .offset_y(8. * (1. - progress))
            .opacity(0.65 + 0.35 * progress)
            .maybe(progress < 1., |pane| pane.overflow(Overflow::Clip))
            .child(self.content.clone())
    }
}

#[derive(PartialEq)]
pub(in crate::window) struct SlidingDock {
    motion: Motion,
    left: bool,
    theme: Palette,
    content: Option<Element>,
}

impl SlidingDock {
    pub fn new(
        app: &Workbench,
        left: bool,
        width: f32,
        theme: Palette,
        content: Option<Element>,
    ) -> Self {
        Self {
            motion: Motion::new(app, None, content.is_some(), width),
            left,
            theme,
            content,
        }
    }
}

impl Component for SlidingDock {
    fn render(&self) -> impl IntoElement {
        let progress = self.motion.progress();
        let width = self.motion.geometry[2];
        let opaque = self.content.is_none() && progress > 0.;
        rect()
            .width(Size::px(width * progress))
            .height(Size::fill())
            .opacity(progress)
            .overflow(Overflow::Clip)
            // Remove the live contents immediately on close; no offscreen
            // actions, keyboard stops or stale accessibility nodes survive it.
            .maybe(opaque, |dock| {
                dock.background(self.theme.panel).interactive(false)
            })
            .maybe_child(self.content.as_ref().map(|content| {
                rect()
                    .width(Size::px(width))
                    .height(Size::fill())
                    .position(Position::new_absolute().top(0.).left(if self.left {
                        width * (progress - 1.)
                    } else {
                        0.
                    }))
                    .child(content.clone())
            }))
    }
}
