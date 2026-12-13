mod accessibility;
mod bulk_rows;
mod core;
mod dashboard;
mod events;
mod painting;

use crate::core::{
    ROWS,
    RunnerReorder,
    SPARSE_ROWS,
};

const WORKLOADS: &[(&str, fn())] = &[
    ("build_rows_1000", || profile(core::elements)),
    ("mount_flat_rows_1000", || profile(core::mount_flat)),
    ("mount_nested_rows_1000", || profile(core::mount_nested)),
    ("mount_grid_100x100", || profile(core::mount_grid)),
    ("rebuild_unchanged_1000", || {
        profile(|| core::reconcile(RunnerReorder::None, ROWS))
    }),
    ("rotate_keys_1000", || {
        profile(|| core::reconcile(RunnerReorder::Rotate, ROWS))
    }),
    ("swap_tail_keys_1000", || {
        profile(|| core::reconcile(RunnerReorder::SwapTail, ROWS))
    }),
    ("swap_tail_keys_10000", || {
        profile(|| core::reconcile(RunnerReorder::SwapTail, SPARSE_ROWS))
    }),
    ("hit_test_grid", || profile(events::hit_test_grid)),
    ("dispatch_global_listeners", || {
        profile(events::dispatch_global_listeners)
    }),
    ("a11y_full_build", || profile(accessibility::accessibility)),
    ("a11y_toggle_rows", || {
        profile(accessibility::accessibility_toggle_rows)
    }),
    ("paint_small_ui", || profile(painting::small_ui)),
    ("paint_medium_ui", || profile(painting::medium_ui)),
    ("paint_large_switch_grid", || {
        profile(painting::large_switches)
    }),
    ("paint_images", || profile(painting::images_medium)),
    ("paint_medium_text", || profile(painting::medium_text)),
    ("paint_large_text", || profile(painting::large_text)),
    ("editor_type", || {
        profile(painting::medium_code_editor_typing)
    }),
    ("scroll_regular", || profile(painting::medium_scrolling)),
    ("scroll_virtual", || {
        profile(painting::medium_virtualscrolling)
    }),
    ("animation_tick", || profile(painting::medium_animation)),
    ("clear_rows_3000", bulk_rows::clear_rows),
    ("restore_rows_3000", bulk_rows::restore_rows),
    (
        "restore_rows_new_parent_3000",
        bulk_rows::restore_rows_new_parent,
    ),
    (
        "dashboard_search_toggle",
        dashboard::dashboard_search_toggle,
    ),
];

fn main() {
    let mut arguments = std::env::args()
        .skip(1)
        .filter(|argument| argument != "--bench");
    match (arguments.next().as_deref(), arguments.next()) {
        (None | Some("--list"), None) => {
            for (name, _) in WORKLOADS {
                println!("{name}");
            }
        }
        (Some(name), None) => {
            if let Some((_, workload)) = WORKLOADS.iter().find(|(workload, _)| *workload == name) {
                workload();
            } else {
                eprintln!(
                    "Unknown workload: {name}. Run with --list to see the available workloads."
                );
                std::process::exit(2);
            }
        }
        _ => {
            eprintln!("Pass one workload name, or --list.");
            std::process::exit(2);
        }
    }
}

#[cfg_attr(feature = "hotpath", hotpath::main(percentiles = [50, 95, 99], functions_limit = 0))]
fn profile(workload: impl FnOnce()) {
    workload();
}
