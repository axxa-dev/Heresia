use std::time::Duration;

use freya::prelude::*;
use freya_testing::prelude::*;

#[test]
fn future_restarts_when_subscribed_state_changes() {
    fn app() -> impl IntoElement {
        let mut value = use_state(|| 1);
        let future = use_future(move || {
            let value = value();
            async move { value * 2 }
        });

        rect()
            .width(Size::fill())
            .height(Size::fill())
            .on_mouse_up(move |_| value.set(value() + 1))
            .child(match &*future.read() {
                FutureState::Fulfilled(doubled) => doubled.to_string(),
                _ => "loading".to_string(),
            })
    }

    let mut test = launch_test(app);
    test.wait_until(Duration::from_secs(1), |test| {
        test.query(&find::text("2")).find().is_some()
    });

    test.click_at((50.0, 50.0));
    test.wait_until(Duration::from_secs(1), |test| {
        test.query(&find::text("4")).find().is_some()
    });
}
