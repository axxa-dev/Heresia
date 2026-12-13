use std::collections::HashMap;

use freya::prelude::*;
use freya_core::elements::paragraph::ParagraphElement;
use freya_engine::prelude::VariationCoordinate;
use freya_testing::prelude::*;

#[test]
fn font_axis_changes_relayout_labels_and_preserve_span_overrides() {
    fn app() -> impl IntoElement {
        let mut expanded = use_state(|| false);
        let on_press = move |_| expanded.set(true);
        let width = if expanded() { 125. } else { 50. };

        rect()
            .font_family("Variable")
            .font_size(30.)
            .font_variation(("wdth", width))
            .font_variation(("wght", 650.))
            .child(label().on_press(on_press).text("abcabc"))
            .child(
                paragraph().span("a").span(
                    Span::new("b")
                        .font_variation(("wdth", 100.))
                        .font_variation(("wdth", 200.))
                        .font_variation(("wdth", f32::NAN)),
                ),
            )
    }

    let mut test = launch_test(app);
    test.set_fonts(HashMap::from([(
        "Variable",
        include_bytes!("../../../examples/fonts/Variable.ttf").as_slice(),
    )]));
    test.sync_and_update();

    let label = find::text("abcabc");
    let assert_span_axes = |test: &TestingRunner, inherited_width| {
        let paragraph = test
            .query(&find::element_type::<ParagraphElement>())
            .get()
            .downcast::<ParagraphElement>()
            .unwrap();
        let holder_data = paragraph.sk_paragraph.0.borrow();
        let paragraph = &holder_data
            .as_ref()
            .expect("paragraph should be laid out")
            .paragraph;

        for (index, width) in [(0, inherited_width), (1, 200.)] {
            let coordinates = paragraph
                .get_font_at(index)
                .typeface()
                .variation_design_position()
                .expect("span should use the variable font");
            for (axis, value) in [
                (VariationCoordinate::wdth, width),
                (VariationCoordinate::wght, 650.),
            ] {
                let actual = coordinates
                    .iter()
                    .find(|coordinate| coordinate.axis == axis)
                    .map(|coordinate| coordinate.value);
                assert_eq!(actual, Some(value), "axis {axis:?} at text index {index}");
            }
        }
    };

    let width_before = test.query(&label).get().layout().area.width();
    assert_span_axes(&test, 50.);

    test.click(&label);

    let width_after = test.query(&label).get().layout().area.width();
    assert!(
        width_after > width_before,
        "label should grow after widening the font axis"
    );
    assert_span_axes(&test, 125.);
}
