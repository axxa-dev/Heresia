//! Where a graph carried out of the bar ends up: in the page's graph panel, which the page makes room for, or outside
//! the window in a widget attached to one of its sides, a window of its own the desktop shows beside this one.
use super::harness::H;
use super::quick_graph_drag::{CPU, MEMORY, detached, pinned, pins, stack};
use super::*;
use crate::app::graph_widget::Lands;
use crate::window::attached::{Shows, Who};
use crate::window::graph_widget::layout;
use heresia_api::layout::{ATTACHED_GAP, ATTACHED_REACH, Attached, Side};
use xen::Rect;

const WINDOW: (f32, f32) = (1180., 780.);
const PREVIEW: Shows = Shows::Preview;

fn widget(id: u32) -> Shows {
    Shows::One(Who::Widget(id))
}

/// A window with the tiles of CPU and memory in a bar at the bottom, on a desktop that shows windows attached to it.
fn window() -> (tempfile::TempDir, crate::jobs::Runtime, PathBuf, H) {
    let (directory, worker, path, mut h) = pinned(true);
    h.desktop_with_attached_windows(false);
    (directory, worker, path, h)
}

/// Where the window that shows `shows` stands, in the coordinates of this one.
fn stands(h: &H, shows: Shows) -> Option<Rect> {
    let id = h.ui().attached.window_of(shows)?;
    let named = h.w.scene().satellites();
    named.iter().find(|one| one.id == id).map(|one| one.bounds)
}

/// Whether nothing is shown beside the window: the windows there are rest, in its corner.
fn none_beside(h: &H) -> bool {
    h.w.scene().satellites().len() == h.ui().attached.resting()
}

fn ids(h: &H) -> Vec<u32> {
    let widgets = &h.app().config.performance.widgets;
    widgets.iter().map(|widget| widget.id).collect()
}

fn kept(h: &H, id: u32) -> Option<Attached> {
    let kept = &h.app().config.graph_widget_attached;
    kept.get(&id.to_string()).copied()
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// The middle of a widget's strip, and of its card at `index`.
fn strip(at: Rect) -> (f32, f32) {
    (at.x + at.w / 2., at.y + layout::GRIP / 2.)
}

fn card(at: Rect, index: usize) -> (f32, f32) {
    let slot = layout::slot(index);
    (at.x + slot.x + slot.w / 2., at.y + slot.y + slot.h / 2.)
}

/// Where the list of the page starts: its head.
fn list(h: &H) -> f32 {
    h.laid_out("Name").expect("the head of the process list").1
}

#[test]
fn a_graph_let_go_over_the_page_is_a_panel_of_the_page_and_the_list_makes_room_for_it() {
    for (at, top) in [((500., 200.), true), ((900., 560.), false)] {
        let (_directory, _worker, _path, mut h) = window();
        let cpu = h.visible(CPU).unwrap();
        let before = list(&h);
        h.hold(cpu, at);
        // Still held, the page has opened a place for it as wide as the page, and nothing is outside the window.
        let place = h.bounds("The graph goes here");
        assert!(place.w > 400., "{place:?}");
        assert!(none_beside(&h));
        let moved = list(&h) - before;
        if top {
            assert!(moved > place.h, "the list starts under it: {moved}");
        } else {
            assert_eq!(moved, 0., "the list ends above it");
            assert!(place.y > 500. && place.y + place.h < cpu.1 - 19.);
        }
        h.release(at);
        let panel = &h.app().config.performance.panel;
        let (here, other) = if top {
            (&panel.top, &panel.bottom)
        } else {
            (&panel.bottom, &panel.top)
        };
        assert_eq!(
            (here.as_slice(), other.len()),
            (&["cpu/utilization".to_owned()][..], 0)
        );
        assert_eq!(pins(&h), ["memory/used"]);
        assert!(detached(&h).is_empty() && none_beside(&h));
        // Let go it is where its place was, a card of the page's own.
        let (_, legend) = h.visible(CPU).unwrap();
        assert!(legend > place.y - 8. && legend < place.y + place.h);
    }
}

#[test]
fn a_graph_carried_out_to_a_side_stands_there_before_and_after_it_is_let_go_and_never_in_the_window()
 {
    let size = attached::size_of(1);
    for (side, at) in [
        (Side::Right, (WINDOW.0 + 60., 400.)),
        (Side::Left, (-60., 300.)),
        (Side::Bottom, (500., WINDOW.1 + 50.)),
        (Side::Top, (700., -50.)),
    ] {
        let (_directory, _worker, _path, mut h) = window();
        let cpu = h.visible(CPU).unwrap();
        h.hold(cpu, at);
        let preview = stands(&h, PREVIEW).unwrap_or_else(|| panic!("{side:?}: not shown"));
        assert_eq!((preview.w, preview.h), size, "{side:?}: at its own size");
        assert!(!overlap(preview, Rect::new(0., 0., WINDOW.0, WINDOW.1)));
        let flush = match side {
            Side::Right => (preview.x, WINDOW.0),
            Side::Left => (preview.x + preview.w, 0.),
            Side::Bottom => (preview.y, WINDOW.1),
            Side::Top => (preview.y + preview.h, 0.),
        };
        assert_eq!(flush.0, flush.1, "{side:?}: against that side");
        // Its middle is where the pointer is along the side.
        let (along, middle) = if side.along_width() {
            (at.0, preview.x + preview.w / 2.)
        } else {
            (at.1, preview.y + preview.h / 2.)
        };
        assert!((along - middle).abs() < 1., "{side:?}");
        h.release(at);
        assert_eq!(detached(&h), [stack(&["cpu/utilization"])]);
        let id = ids(&h)[0];
        assert_eq!(kept(&h, id).unwrap().side, side);
        assert_eq!(
            stands(&h, widget(id)),
            Some(preview),
            "{side:?}: where it was shown"
        );
        assert_eq!(stands(&h, PREVIEW), None);
        // The window itself draws none of it: the page is as it was before anything was attached.
        let own = h.w.scene();
        let names = own.described().iter().map(|region| own.name(region));
        assert!(
            !names
                .into_iter()
                .any(|name| name == "Move the graph widget")
        );
        assert!(
            h.visible("Move the graph widget").is_some(),
            "its own window does"
        );
    }
}

#[test]
fn only_the_corners_away_from_the_window_are_cut_so_that_the_two_read_as_one() {
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    let id = widget(ids(&h)[0]);
    let at = stands(&h, id).unwrap();
    let (w, h_) = (at.w as usize, at.h as usize);
    let window = h.ui().attached.window_of(id).unwrap();
    let pixels = h.w.satellite_pixels(window).unwrap();
    let alpha = |x: usize, y: usize| pixels[y * w + x] >> 24;
    assert_eq!(
        (alpha(0, 0), alpha(0, h_ - 1)),
        (255, 255),
        "against the window"
    );
    assert_eq!((alpha(w - 1, 0), alpha(w - 1, h_ - 1)), (0, 0), "free");
}

#[test]
fn a_widget_slides_along_its_side_with_the_pointer_and_goes_to_another_side() {
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 300.));
    let id = ids(&h)[0];
    let first = stands(&h, widget(id)).unwrap();
    let grip = strip(first);
    let lower = (grip.0 + 5., grip.1 + 180.);
    h.hold(grip, lower);
    // It is seen 180 points further down, and no more where it was taken from.
    let preview = stands(&h, PREVIEW).unwrap();
    assert_eq!((preview.x, preview.y), (first.x, first.y + 180.));
    let old = h.ui().attached.window_of(widget(id)).unwrap();
    let left = h.w.satellite_pixels(old).unwrap();
    assert!(
        left.iter().all(|pixel| *pixel == 0),
        "its old place is empty"
    );
    h.release(lower);
    assert_eq!(stands(&h, widget(id)), Some(preview));
    assert_eq!(kept(&h, id).unwrap().offset, preview.y);
    // Under the window, across a corner: the same widget, at the bottom.
    let grip = strip(preview);
    let under = (400., WINDOW.1 + 30.);
    h.drag(grip, under);
    assert_eq!(kept(&h, id).unwrap().side, Side::Bottom);
    let now = stands(&h, widget(id)).unwrap();
    assert_eq!(now.y, WINDOW.1);
    assert_eq!(ids(&h), [id], "it is still one widget");
    // Past the end of the side it stops where the window's corner begins.
    let grip = strip(now);
    h.drag(grip, (-20., WINDOW.1 + 60.));
    let now = stands(&h, widget(id)).unwrap();
    assert_eq!((now.x, now.y), (attached::CORNER, WINDOW.1));
    // Escape while it is carried leaves it where it was.
    let grip = strip(now);
    h.hold(grip, (600., WINDOW.1 + 60.));
    h.escape();
    h.release((600., WINDOW.1 + 60.));
    assert_eq!(stands(&h, widget(id)), Some(now));
}

#[test]
fn a_second_widget_let_go_where_the_first_is_stands_beside_it_and_can_be_carried_as_well() {
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    let first = stands(&h, widget(ids(&h)[0])).unwrap();
    // Just below the first, so close that the two would lie over each other.
    let memory = h.visible(MEMORY).unwrap();
    let close = (WINDOW.0 + 60., first.y + first.h + 10.);
    h.drag(memory, close);
    assert_eq!(
        detached(&h),
        [stack(&["cpu/utilization"]), stack(&["memory/used"])]
    );
    let second_id = ids(&h)[1];
    let second = stands(&h, widget(second_id)).unwrap();
    assert!(!overlap(first, second), "{first:?} {second:?}");
    assert_eq!(second.y, first.y + first.h + ATTACHED_GAP);
    // The second is taken by its only card as well as by its strip.
    let from = card(second, 0);
    h.drag(from, (-40., 300.));
    assert_eq!(kept(&h, second_id).unwrap().side, Side::Left);
    assert_eq!(stands(&h, widget(second_id)).unwrap().x, -second.w);
    assert_eq!(
        stands(&h, widget(ids(&h)[0])),
        Some(first),
        "the first did not move"
    );
}

#[test]
fn a_widget_let_go_over_another_joins_it_and_every_card_can_be_taken_out_again() {
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 200.));
    let memory = h.visible(MEMORY).unwrap();
    h.drag(memory, (WINDOW.0 + 60., 500.));
    let (first, second) = (ids(&h)[0], ids(&h)[1]);
    let (a, b) = (
        stands(&h, widget(first)).unwrap(),
        stands(&h, widget(second)).unwrap(),
    );
    // Held over the first, that one opens for it; nothing would be attached to the window.
    h.hold(strip(b), card(a, 0));
    let opened = h.bounds("Join preview");
    assert_eq!(opened.y, a.y + layout::slot(1).y);
    assert_eq!(stands(&h, widget(first)).unwrap().h, layout::height(2));
    assert_eq!(stands(&h, PREVIEW), None);
    h.release(card(a, 0));
    assert_eq!(detached(&h), [stack(&["cpu/utilization", "memory/used"])]);
    // The second card, up over the first: the stack is arranged.
    let at = stands(&h, widget(first)).unwrap();
    h.drag(card(at, 1), card(at, 0));
    assert_eq!(detached(&h), [stack(&["memory/used", "cpu/utilization"])]);
    // The second card again, out to the left side: a widget of its own.
    let at = stands(&h, widget(first)).unwrap();
    h.hold(card(at, 1), (-50., 350.));
    let preview = stands(&h, PREVIEW).unwrap();
    assert_eq!((preview.w, preview.h), attached::size_of(1));
    h.release((-50., 350.));
    assert_eq!(
        detached(&h),
        [stack(&["memory/used"]), stack(&["cpu/utilization"])]
    );
    let alone = ids(&h)[1];
    assert_eq!(kept(&h, alone).unwrap().side, Side::Left);
    // Into the window it is the page's again, and into the bar the bar's.
    let at = stands(&h, widget(alone)).unwrap();
    h.drag(strip(at), (600., 200.));
    assert_eq!(h.app().config.performance.panel.top, ["cpu/utilization"]);
    assert!(kept(&h, alone).is_none());
    let at = stands(&h, widget(first)).unwrap();
    h.drag(strip(at), (400., WINDOW.1 - 20.));
    assert_eq!(pins(&h), ["memory/used"]);
    assert!(detached(&h).is_empty() && none_beside(&h));
}

#[test]
fn a_whole_stack_carried_into_the_page_opens_a_place_for_each_of_its_graphs() {
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 200.));
    let id = ids(&h)[0];
    let memory = h.visible(MEMORY).unwrap();
    let at = stands(&h, widget(id)).unwrap();
    h.drag(memory, card(at, 0));
    assert_eq!(detached(&h), [stack(&["cpu/utilization", "memory/used"])]);
    let at = stands(&h, widget(id)).unwrap();
    h.hold(strip(at), (600., 650.));
    let scene = h.w.scene();
    let open = scene.described().iter().map(|region| scene.name(region));
    assert_eq!(open.filter(|name| name == "The graph goes here").count(), 2);
    h.release((600., 650.));
    let panel = &h.app().config.performance.panel;
    assert_eq!(panel.bottom, ["cpu/utilization", "memory/used"]);
    assert!(detached(&h).is_empty());
}

#[test]
fn further_out_it_is_a_window_over_the_others_where_one_can_stand_and_the_window_says_so() {
    let (_directory, _worker, _path, mut h) = window();
    let far = (WINDOW.0 + ATTACHED_REACH + 40., 400.);
    // Where none can, it is attached however far it is carried.
    let cpu = h.visible(CPU).unwrap();
    h.hold(cpu, far);
    assert!(stands(&h, PREVIEW).is_some());
    h.escape();
    h.release(far);
    h.app_mut().graphs_widget = true;
    h.settle();
    h.hold(cpu, far);
    assert_eq!(stands(&h, PREVIEW), None);
    let hint = h.bounds("Let go: a window over the others");
    assert_eq!(hint.x, WINDOW.0, "at the side the pointer is out of");
    h.release(far);
    assert_eq!(detached(&h), [stack(&["cpu/utilization"])]);
    assert!(kept(&h, ids(&h)[0]).is_none());
    assert!(none_beside(&h));
    // One attached to the window is made that by the button of its strip.
    let memory = h.visible(MEMORY).unwrap();
    h.drag(memory, (WINDOW.0 + 60., 400.));
    let id = ids(&h)[1];
    assert!(kept(&h, id).is_some());
    h.click("Make a window of its own over the other windows");
    assert!(kept(&h, id).is_none());
    assert_eq!(detached(&h).len(), 2, "its graph is still in it");
}

/// Where the picture of what is carried is drawn under the pointer, in the window and in the windows beside it.
fn in_the_hand(h: &H) -> Vec<Rect> {
    let window = h.w.scene();
    let beside = window.satellites().iter();
    let scenes = beside.filter_map(|one| h.w.satellite(one.id));
    scenes
        .chain(std::iter::once(window))
        .flat_map(|scene| scene.described().iter().map(move |region| (scene, region)))
        .filter(|(scene, region)| {
            let name = scene.name(region);
            name.starts_with("Moving ") || name.starts_with("Detaching ")
        })
        .map(|(_, region)| region.bounds)
        .collect()
}

#[test]
fn a_card_as_wide_as_the_page_is_never_cut_at_the_window_s_edge_nor_drawn_over_the_word_beside_it()
{
    let (_directory, _worker, _path, mut h) = window();
    h.app_mut().graphs_widget = true;
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (500., 200.));
    // Taken near its left end, so that all the rest of it is on the pointer's right.
    let card = h.visible(CPU).unwrap();
    h.hold(card, (WINDOW.0 + 60., 400.));
    assert!(stands(&h, PREVIEW).is_some());
    assert_eq!(in_the_hand(&h), [], "it is seen where it would stand");
    // Too far for a side, the window beside this one says what letting go does, and nothing lies over the word.
    let far = (WINDOW.0 + ATTACHED_REACH + 40., 400.);
    h.move_held((WINDOW.0 + 60., 400.), far);
    assert!(stands(&h, Shows::Hint).is_some());
    assert!(h.shows("Let go: a window over the others"));
    assert_eq!(in_the_hand(&h), []);
    // Over the bar it is the tile it would be there, in its place among the others.
    let bar = (WINDOW.0 / 2., WINDOW.1 - 20.);
    h.move_held(far, bar);
    let place = h.bounds("The graph goes here");
    assert!(
        place.w <= 130. && place.y > WINDOW.1 - 46.,
        "a tile of the bar: {place:?}"
    );
    assert_eq!(in_the_hand(&h), [], "nothing hides the bar");
    // Over the header, which takes none here, it would go back: it is in the hand, no larger than a tile.
    let header = (300., 20.);
    h.move_held(bar, header);
    let held = in_the_hand(&h);
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(held[0].contains(header.0, header.1), "{held:?}");
    assert!(held[0].w <= 130. && held[0].h <= 40., "{held:?}");
    h.escape();
    h.release(header);
    assert_eq!(h.app().config.performance.panel.top, ["cpu/utilization"]);
}

#[test]
fn over_a_header_with_no_room_for_one_more_tile_the_graph_is_seen_in_the_hand() {
    let mut seen = (0, 0);
    for width in [1180, 900, 760, 620] {
        // The quick graphs are in the header, which shows as many tiles as fit beside the navigation.
        let mut config = Config::default();
        config.performance.panel.top = vec!["cpu/utilization".into()];
        let mut app = Workbench::new(
            config,
            PathBuf::new(),
            "test".into(),
            Services::default(),
            None,
        );
        app.set_snapshot(crate::view::synthetic(8));
        let mut h = H::sized(app, (width, 780));
        let card = h.visible(CPU).expect("the card is in the page's panel");
        let header = (width as f32 / 2., 24.);
        h.hold(card, header);
        // It stays what it is while the pointer goes on along the header.
        let mut at = header;
        for _ in 0..3 {
            let to = (at.0 + 3., at.1);
            h.move_held(at, to);
            at = to;
            let (place, held) = (h.visible("The graph goes here"), in_the_hand(&h));
            match place {
                Some((_, y)) => {
                    seen.0 += 1;
                    assert!(y < 48., "{width}: in the header");
                    assert_eq!(held, [], "{width}: seen once");
                }
                None => {
                    seen.1 += 1;
                    assert_eq!(held.len(), 1, "{width}: seen nowhere");
                    assert!(held[0].w <= 130. && held[0].contains(at.0, at.1));
                }
            }
        }
        h.release(at);
        assert_eq!(pins(&h), ["cpu/utilization"], "{width}");
    }
    assert!(seen.0 > 0 && seen.1 > 0, "both happen: {seen:?}");
}

#[test]
fn a_widget_carried_far_out_leaves_no_piece_of_itself_behind_and_over_the_bar_it_is_its_tiles() {
    let (_directory, _worker, _path, mut h) = window();
    h.app_mut().graphs_widget = true;
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    let id = ids(&h)[0];
    let grip = strip(stands(&h, widget(id)).unwrap());
    let far = (WINDOW.0 + ATTACHED_REACH + 40., 400.);
    h.hold(grip, far);
    assert!(h.shows("Let go: a window over the others"));
    assert_eq!(in_the_hand(&h), []);
    let bar = (WINDOW.0 / 2., WINDOW.1 - 20.);
    h.move_held(far, bar);
    assert!(h.bounds("The graph goes here").w <= 130.);
    assert_eq!(in_the_hand(&h), []);
    h.release(bar);
    assert_eq!(pins(&h).len(), 2);
    assert!(detached(&h).is_empty());
}

#[test]
fn a_window_that_fills_the_screen_has_none_beside_it_and_has_them_back_after() {
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    let id = ids(&h)[0];
    let at = stands(&h, widget(id));
    h.desktop_with_attached_windows(true);
    assert!(h.w.scene().satellites().is_empty());
    assert!(
        h.visible("Move the graph widget").is_none(),
        "nor over the page instead"
    );
    // Nothing can be attached to it then either.
    let memory = h.visible(MEMORY).unwrap();
    h.drag(memory, (WINDOW.0 + 60., 400.));
    assert_eq!(pins(&h), ["memory/used"]);
    h.desktop_with_attached_windows(false);
    assert_eq!(stands(&h, widget(id)), at);
}

#[test]
fn on_a_desktop_that_attaches_no_windows_a_widget_is_a_window_of_the_desktop_s_own() {
    let (_directory, _worker, _path, mut h) = pinned(true);
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    assert_eq!(pins(&h).len(), 2, "there is nowhere to put it");
    // One attached on another desktop, with the same settings.
    h.app_mut().graphs_widget = true;
    h.window().dispatch(|app, ui| {
        let at = Attached {
            side: Side::Right,
            offset: 100.,
        };
        app.attach_graph(ui, "cpu/utilization", at);
    });
    h.settle();
    let id = ids(&h)[0];
    assert!(
        !h.app().draws_widget(id),
        "it is given to a program of its own"
    );
    assert!(h.w.scene().satellites().is_empty());
    h.desktop_with_attached_windows(false);
    assert!(h.app().draws_widget(id));
    assert!(stands(&h, widget(id)).is_some());
}

#[test]
fn a_card_opens_its_measurement_goes_back_by_its_cross_and_waits_behind_a_dialog() {
    use crate::config::Workspace;
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    let at = stands(&h, widget(ids(&h)[0])).unwrap();
    // A question over the page is answered first.
    h.click("benchmark-process-00000");
    h.key(KeyValue::Named(NamedKey::Delete), xen::Modifiers::SHIFT);
    let asked = confirmation::showing(h.app());
    assert_eq!(asked, heresia_core::ProcessAction::ForceEnd.supported());
    if asked {
        h.click_point(card(at, 0));
        assert_eq!(h.app().config.last_workspace, Workspace::Processes);
        h.escape();
    }
    h.click_point(card(at, 0));
    assert_eq!(h.app().config.last_workspace, Workspace::Resources);
    let focus = h.app().config.performance.focus_metric.clone();
    assert_eq!(focus.as_deref(), Some("cpu/utilization"));
    h.pointer_to(card(at, 0));
    h.click("Put back in the graph bar");
    assert_eq!(pins(&h), ["memory/used", "cpu/utilization"]);
    assert!(none_beside(&h));
}

#[test]
fn the_arrow_keys_slide_the_widget_whose_strip_was_pressed_last() {
    let (_directory, _worker, _path, mut h) = window();
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    let id = ids(&h)[0];
    let before = stands(&h, widget(id)).unwrap();
    h.click_point(strip(before));
    h.named_key(NamedKey::ArrowDown);
    let after = stands(&h, widget(id)).unwrap();
    assert_eq!((after.x, after.y), (before.x, before.y + 16.));
    h.named_key(NamedKey::ArrowUp);
    assert_eq!(stands(&h, widget(id)), Some(before));
    // Along the other axis there is nowhere to go.
    h.named_key(NamedKey::ArrowLeft);
    assert_eq!(stands(&h, widget(id)), Some(before));
}

#[test]
fn a_widget_over_the_other_windows_lands_at_the_side_or_on_the_page_it_is_carried_to() {
    /// Where this window stands on the desktop.
    const OWN: (f32, f32) = (300., 100.);
    let (_directory, _worker, _path, mut h) = window();
    h.app_mut().graphs_widget = true;
    h.window().ui.whereabouts.stand_at(OWN);
    h.window().ui.focused = true;
    let float = |h: &mut H, metric: &str| {
        h.window()
            .dispatch(|app, ui| app.widget_quick_graph(ui, metric));
        h.settle();
        *ids(h).last().unwrap()
    };
    // Carried by its strip so that its corner is at `corner` in this window's coordinates.
    let carry = |h: &mut H, id: u32, corner: (f32, f32), held: bool| {
        let there = |x: f32, y: f32| (x + OWN.0, y + OWN.1);
        let pointer = there(corner.0 + 116., corner.1 + 9.);
        h.window()
            .carried_on_desktop(id, pointer, there(corner.0, corner.1), held);
        h.settle();
    };
    let id = float(&mut h, "cpu/utilization");
    // Far from the window nothing is shown and nothing changes.
    carry(&mut h, id, (WINDOW.0 + 300., 300.), true);
    assert!(none_beside(&h));
    carry(&mut h, id, (WINDOW.0 + 300., 300.), false);
    assert!(h.app().floats_widget(id));
    // Brought to the right side it is shown against it before it is let go, and stands there after. The widget itself
    // is over what the window shows, so it is told to stand there as well.
    assert_eq!(h.view().lands(id), None);
    carry(&mut h, id, (WINDOW.0 + 14., 300.), true);
    let preview = stands(&h, PREVIEW).expect("shown against the side");
    assert_eq!((preview.x, preview.y), (WINDOW.0, 300.));
    let corner = (OWN.0 + preview.x, OWN.1 + preview.y);
    let side = Side::Right;
    assert_eq!(h.view().lands(id), Some(Lands::Beside { side, corner }));
    carry(&mut h, id, (WINDOW.0 + 14., 300.), false);
    assert_eq!(stands(&h, widget(id)), Some(preview));
    assert!(h.app().draws_widget(id));
    // Another over the page opens a place in it, and is a card of the page's panel.
    let id = float(&mut h, "memory/used");
    carry(&mut h, id, (400., 200.), true);
    assert!(h.visible("The graph goes here").is_some());
    assert_eq!(h.view().lands(id), Some(Lands::Inside));
    carry(&mut h, id, (400., 200.), false);
    assert_eq!(h.app().config.performance.panel.top, ["memory/used"]);
    assert_eq!(detached(&h), [stack(&["cpu/utilization"])]);
    // While the person works in another window it takes what is carried to where it is seen, and nothing where that
    // window covers it or nobody says what does.
    let id = float(&mut h, "memory/used");
    h.window().ui.focused = false;
    carry(&mut h, id, (WINDOW.0 + 14., 300.), true);
    assert_eq!(stands(&h, PREVIEW), None);
    let work = heresia_core::window_target::Place::new(0., 0., 900., 900.).unwrap();
    h.window()
        .ui
        .whereabouts
        .lie_over(Instant::now(), vec![work]);
    carry(&mut h, id, (WINDOW.0 + 14., 500.), true);
    assert!(stands(&h, PREVIEW).is_some());
    carry(&mut h, id, (300., 300.), true);
    assert_eq!(stands(&h, PREVIEW), None);
    assert!(h.visible("The graph goes here").is_none());
    assert_eq!(h.view().lands(id), None);
    carry(&mut h, id, (300., 300.), false);
    assert!(h.app().floats_widget(id), "let go over the other window");
    carry(&mut h, id, (WINDOW.0 + 14., 500.), true);
    carry(&mut h, id, (WINDOW.0 + 14., 500.), false);
    assert!(h.app().draws_widget(id));
}

/// What the desktop calls the windows beside this one, the lowest first.
fn windows(h: &H) -> Vec<Action> {
    let named = h.w.scene().satellites();
    named.iter().map(|one| one.id).collect()
}

#[test]
fn while_graphs_are_carried_no_window_beside_this_one_goes_away() {
    let (_directory, _worker, _path, mut h) = window();
    h.app_mut().graphs_widget = true;
    h.settle();
    let mut seen: Vec<Action> = Vec::new();
    // Whatever was there is there after every step: the desktop is never told that a window closed.
    let mut lasts = |h: &H, step: &str| {
        let now = windows(h);
        assert!(now.starts_with(&seen), "{step}: {seen:?} {now:?}");
        seen = now;
    };
    let cpu = h.visible(CPU).unwrap();
    let far = (WINDOW.0 + ATTACHED_REACH + 40., 500.);
    h.hold(cpu, (WINDOW.0 + 60., 400.));
    lasts(&h, "at the side");
    let shown = h.ui().attached.window_of(PREVIEW);
    h.move_held((WINDOW.0 + 60., 400.), far);
    lasts(&h, "far out");
    h.move_held(far, (600., 300.));
    lasts(&h, "over the page");
    assert!(none_beside(&h));
    h.move_held((600., 300.), (WINDOW.0 + 60., 400.));
    lasts(&h, "at the side again");
    h.release((WINDOW.0 + 60., 400.));
    lasts(&h, "let go");
    let first = ids(&h)[0];
    assert_eq!(
        h.ui().attached.window_of(widget(first)),
        shown,
        "the window that showed it is its own now"
    );
    // Slid along its side again and again it takes the two windows in turn, and needs no third.
    for step in 1..=6 {
        let at = strip(stands(&h, widget(first)).unwrap());
        let to = (at.0, if step % 2 == 0 { 200. } else { 420. });
        h.drag(at, to);
        lasts(&h, "slid");
    }
    assert!(windows(&h).len() <= 3, "{:?}", windows(&h));
    // Taken off by its button, its window stays as well.
    h.click("Make a window of its own over the other windows");
    lasts(&h, "off the window");
    assert!(none_beside(&h) && !windows(&h).is_empty());
    // A press that carries something out of the window lets none go, nor does a key.
    let memory = h.visible(MEMORY).unwrap();
    h.hold(memory, (WINDOW.0 + 60., 400.));
    lasts(&h, "another carried out");
    h.escape();
    h.release((WINDOW.0 + 60., 400.));
    lasts(&h, "put back");
    assert!(none_beside(&h) && !windows(&h).is_empty());
    // A click in the window, which is in front by that, and the ones with nothing to show go.
    h.click("Services");
    assert!(windows(&h).is_empty());
}

#[test]
fn a_widget_let_go_before_the_desktop_answered_lands_when_it_has() {
    use heresia_core::window_target::{Place, Standing};
    let (_directory, _worker, _path, mut h) = window();
    h.app_mut().graphs_widget = true;
    h.window()
        .dispatch(|app, ui| app.widget_quick_graph(ui, "cpu/utilization"));
    h.settle();
    let id = ids(&h)[0];
    let answer = h.window().ui.whereabouts.ask(Instant::now());
    // Let go near the right side of a window that stands at (300, 100): nobody has said so yet.
    let corner = (300. + WINDOW.0 + 14., 400.);
    let pointer = (corner.0 + 116., corner.1 + 9.);
    h.window().carried_on_desktop(id, pointer, corner, false);
    h.window().graph_widget_tick();
    assert!(h.app().floats_widget(id));
    let own = Place::new(300., 100., WINDOW.0.into(), WINDOW.1.into());
    answer
        .send(Some(Standing {
            own,
            over: Vec::new(),
        }))
        .unwrap();
    h.window().graph_widget_tick();
    h.settle();
    assert!(h.app().draws_widget(id));
    assert_eq!(kept(&h, id).unwrap().side, Side::Right);
}

#[test]
fn the_word_about_letting_go_is_seen_over_a_widget_that_stands_there() {
    let (_directory, _worker, _path, mut h) = window();
    h.app_mut().graphs_widget = true;
    h.settle();
    // Past the widget that is let go here first.
    let far = (WINDOW.0 + attached::size_of(1).0 + 40., 400.);
    let cpu = h.visible(CPU).unwrap();
    h.drag(cpu, (WINDOW.0 + 60., 400.));
    let own = h.ui().attached.window_of(widget(ids(&h)[0])).unwrap();
    let memory = h.visible(MEMORY).unwrap();
    h.hold(memory, far);
    let word = h.ui().attached.window_of(Shows::Hint).unwrap();
    let order = windows(&h);
    let place = |id: Action| order.iter().position(|one| *one == id);
    assert!(place(word) > place(own), "{order:?}");
    h.escape();
    h.release(far);
}
