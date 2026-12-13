use freya::prelude::{
    Input,
    ScrollView,
    Size,
};
use freya_core::prelude::*;
use freya_testing::TestingRunner;

pub(crate) fn dashboard_search_toggle() {
    let (mut runner, search) = TestingRunner::new(
        || {
            let search = use_consume::<State<String>>();
            let rows = if search.read().is_empty() { 3000 } else { 0 };
            rect()
                .expanded()
                .child(Input::new(search))
                .child(ScrollView::new().children((0..rows).map(|row| {
                    rect().key(row).horizontal().height(Size::px(24.)).children(
                        (0..5).map(|column| label().text(format!("Order {row}: {column}"))),
                    )
                })))
        },
        (900., 600.).into(),
        |runner| runner.provide_root_context(|| State::create(String::new())),
        1.,
    );
    runner.animation_clock().disable();
    runner.click_at((20., 12.));
    runner.render_to_surface();
    crate::profile(|| {
        dashboard_hide_frame(&mut runner);
        assert_eq!(&*search.read(), "z");
        dashboard_restore_frame(&mut runner);
        assert!(search.read().is_empty());
    });
}

#[cfg_attr(
    feature = "hotpath",
    hotpath::measure(label = "painting::dashboard_hide_frame")
)]
fn dashboard_hide_frame(runner: &mut TestingRunner) {
    hotpath::measure_block!("hide/update", {
        runner.write_text("z");
    });
    hotpath::measure_block!("hide/paint", {
        runner.render_to_surface();
    });
}

#[cfg_attr(
    feature = "hotpath",
    hotpath::measure(label = "painting::dashboard_restore_frame")
)]
fn dashboard_restore_frame(runner: &mut TestingRunner) {
    hotpath::measure_block!("restore/update", {
        runner.press_key(Key::Named(NamedKey::Backspace));
    });
    hotpath::measure_block!("restore/paint", {
        runner.render_to_surface();
    });
}
