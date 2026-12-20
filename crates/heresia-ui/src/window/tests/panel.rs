//! The floating Properties panel of a process or a service, read and pressed like the person would.
use super::harness::H;

pub(super) fn open_properties(h: &mut H) {
    h.secondary("benchmark-process-00000");
    h.click("Properties");
}

pub(super) fn title_grip(h: &H) -> (f32, f32) {
    let (x, y, _, _) = h.control_bounds("Process overlay title bar");
    (x + 40., y + 10.)
}

pub(super) fn placement(h: &H) -> crate::config::InspectorPlacement {
    h.app().config.inspector_placement
}

/// Every run of text drawn inside the floating Properties panel of a process or a service, with where it reads. The
/// list behind the panel is still drawn, under the shade the panel lies on, and shares many of its texts.
pub(super) fn panel_texts(h: &H) -> Vec<(String, (f32, f32))> {
    let scene = h.w.scene();
    let card = scene
        .described()
        .iter()
        .rev()
        .find(|region| {
            region.role == xen::Role::Dialog
                && matches!(
                    scene.name(region).as_ref(),
                    "Process properties" | "Service properties"
                )
        })
        .map(|region| region.bounds)
        .expect("the floating panel is open");
    // The shade over the whole window comes first; the panel is what is drawn after it.
    let start = scene
        .primitives
        .iter()
        .rposition(|primitive| {
            matches!(primitive, xen::Primitive::Quad { rect, .. }
                if rect.x <= card.x && rect.y <= card.y && rect.w > card.w + 1. && rect.h > card.h + 1.)
        })
        .unwrap_or(0);
    scene.primitives[start..]
        .iter()
        .filter_map(|primitive| match primitive {
            xen::Primitive::Text {
                x, y, size, range, ..
            } => {
                let point = (x + 2., y + size * 0.6);
                (card.contains(point.0, point.1)).then(|| {
                    (
                        scene.text.get(range.clone()).unwrap_or_default().to_owned(),
                        point,
                    )
                })
            }
            _ => None,
        })
        .collect()
}

/// How many times the open panel shows `text`.
pub(super) fn in_panel(h: &H, text: &str) -> usize {
    panel_texts(h)
        .iter()
        .filter(|(shown, _)| shown == text)
        .count()
}

/// Click the topmost text of the open panel that reads `text` (the tabs sit above the content, which can repeat
/// their names).
pub(super) fn click_in_panel(h: &mut H, text: &str) {
    let point = panel_texts(h)
        .into_iter()
        .filter(|(shown, _)| shown == text)
        .min_by(|(_, left), (_, right)| left.1.total_cmp(&right.1))
        .unwrap_or_else(|| panic!("missing control in the panel: {text}"))
        .1;
    h.click_point(point);
}
