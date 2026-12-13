use super::*;
use freya_animation::prelude::{
    AnimNum, Ease, Function, OnChange, OnCreation, use_animation_with_dependencies,
};

pub(in crate::window) const ENTER_MS: u64 = 150;
pub(in crate::window) const EXIT_MS: u64 = 140;

/// Whether transitions run at all: not with Reduce motion, a hidden window or the
/// test clock at maximum speed.
pub(in crate::window) fn instant(app: &Workbench) -> bool {
    motion_reduced(app) || AnimationClock::get().speed() >= AnimationClock::MAX_SPEED
}

/// Progress of an appear/disappear transition, 0 (gone) to 1 (shown). It moves only when
/// `open` flips; the animation is finite and nothing runs while the state is steady.
pub(in crate::window) fn use_presence(open: bool, instant: bool) -> f32 {
    let value = use_hook(|| Rc::new(Cell::new(0_f32)));
    let from = value.clone();
    let animation = use_animation_with_dependencies(&(open, instant), move |config, deps| {
        let (open, instant) = *deps;
        let to = f32::from(open);
        // A new presence enters from nothing; an interrupted one reverses from where it is.
        let start = if instant { to } else { from.get() };
        config.on_creation(if instant {
            OnCreation::Finish
        } else {
            OnCreation::Run
        });
        config.on_change(if instant {
            OnChange::Finish
        } else {
            OnChange::Rerun
        });
        let millis = if open { ENTER_MS } else { EXIT_MS };
        AnimNum::new(start, to)
            .time(((to - start).abs() * millis as f32).round().max(1.) as u64)
            .function(Function::Cubic)
            .ease(Ease::Out)
    });
    let progress = animation.get().value();
    value.set(progress);
    progress
}
