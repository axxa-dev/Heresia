use freya_core::{
    integration::*,
    prelude::*,
};
use ragnarok::{
    EventsExecutorRunner,
    EventsMeasurerRunner,
};
use torin::size::Size;

use crate::core::{
    bench,
    measure_layout,
    mounted_runner,
};

const GRID_SIDE: usize = 30;

fn grid_app(global_listeners: bool) -> Element {
    rect()
        .on_mouse_up(|_| {})
        .children((0..GRID_SIDE).map(move |row| {
            rect()
                .key(row)
                .horizontal()
                .height(Size::percent(100.0 / GRID_SIDE as f32))
                .children((0..GRID_SIDE).map(move |column| {
                    rect()
                        .key(column)
                        .width(Size::percent(100.0 / GRID_SIDE as f32))
                        .maybe(global_listeners, |el| el.on_global_pointer_up(|_| {}))
                        .maybe(!global_listeners, |el| {
                            el.on_mouse_move(|_| {}).on_mouse_down(|_| {})
                        })
                        .child(
                            rect()
                                .width(Size::px(20.0))
                                .height(Size::px(20.0))
                                .background((0, 119, 255)),
                        )
                        .into_element()
                }))
                .into_element()
        }))
        .into()
}

pub(crate) fn hit_test_grid() {
    let (_runner, mut tree, _) = mounted_runner(|| grid_app(false));
    measure_layout(&mut tree);

    let mut nodes_state = NodesState::default();
    let mut cursor_x = 0.0;
    bench("events: hit test a grid of listeners", || {
        cursor_x = (cursor_x + 1.0) % 400.0;
        EventsMeasurerAdapter {
            tree: &mut tree,
            scale_factor: 1.0,
        }
        .run(
            &mut vec![PlatformEvent::Mouse {
                name: MouseEventName::MouseMove,
                cursor: (cursor_x, 200.0).into(),
                button: None,
            }],
            &mut nodes_state,
            None,
        )
    });
}

pub(crate) fn dispatch_global_listeners() {
    let (mut runner, mut tree, _) = mounted_runner(|| grid_app(true));
    measure_layout(&mut tree);

    let mut nodes_state = NodesState::default();
    bench("events: dispatch to a grid of global listeners", || {
        let processed_events = EventsMeasurerAdapter {
            tree: &mut tree,
            scale_factor: 1.0,
        }
        .run(
            &mut vec![PlatformEvent::Mouse {
                name: MouseEventName::MouseUp,
                cursor: (5.0, 5.0).into(),
                button: Some(MouseButton::Left),
            }],
            &mut nodes_state,
            None,
        );

        EventsExecutorAdapter {
            runner: &mut runner,
        }
        .run(&mut nodes_state, processed_events)
    });
}
