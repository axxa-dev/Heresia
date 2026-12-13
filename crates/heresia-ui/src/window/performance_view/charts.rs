use super::*;

pub(super) fn device_color(theme: Palette, kind: DeviceKind, dark: bool) -> Color {
    let (r, g, b) = match (kind, dark) {
        (DeviceKind::Memory, true) => (132, 174, 221),
        (DeviceKind::Memory, false) => (50, 99, 154),
        (DeviceKind::Gpu, true) => (232, 129, 116),
        (DeviceKind::Gpu, false) => (166, 61, 50),
        (DeviceKind::Drive | DeviceKind::ProcessIo, true) => (145, 197, 123),
        (DeviceKind::Drive | DeviceKind::ProcessIo, false) => (66, 111, 45),
        (DeviceKind::Network, true) => (224, 174, 105),
        (DeviceKind::Network, false) => (140, 89, 26),
        (DeviceKind::Sensors, true) => (195, 155, 221),
        (DeviceKind::Sensors, false) => (117, 73, 153),
        (DeviceKind::Cpu, _) => return theme.accent,
    };
    Color::from_rgb(r, g, b)
}

pub(super) fn sparkline(model: &Performance, id: &str, color: Color) -> RenderCallback {
    let history: Vec<_> = model.history(id).into_iter().flatten().copied().collect();
    let bounds = axis_range_for(model, std::iter::once(id));
    sparkline_samples(history, bounds, color)
}

pub(in crate::window) fn sparkline_samples(
    history: Vec<heresia_core::performance::Sample>,
    bounds: Option<(f64, f64)>,
    color: Color,
) -> RenderCallback {
    RenderCallback::new(move |context| {
        let RenderTarget::Background { canvas, .. } = context.target else {
            return;
        };
        let (width, height) = (context.size.width, context.size.height);
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        let Some(((minimum, maximum), first, last)) = bounds
            .zip(history.first())
            .zip(history.last())
            .map(|((bounds, first), last)| (bounds, first, last))
        else {
            return;
        };
        let span = (last.time_millis - first.time_millis).max(1) as f64;
        let mut line = PathBuilder::new();
        let mut area = PathBuilder::new();
        let mut previous: Option<(f32, f32)> = None;
        for point in history
            .iter()
            .map(|sample| {
                sample.value.filter(|value| value.is_finite()).map(|value| {
                    let x = 1.
                        + (width - 2.)
                            * (1. - (last.time_millis - sample.time_millis) as f64 / span) as f32;
                    let y = (height - 4.)
                        * (1. - ((value - minimum) / (maximum - minimum)).clamp(0., 1.) as f32)
                        + 2.;
                    (x, y)
                })
            })
            .chain(std::iter::once(None))
        {
            match (previous, point) {
                (None, Some(point)) => {
                    line.move_to(point);
                    area.move_to((point.0, height));
                    area.line_to(point);
                }
                (Some(_), Some(point)) => {
                    line.line_to(point);
                    area.line_to(point);
                }
                (Some((x, _)), None) => {
                    area.line_to((x, height));
                    area.close();
                }
                (None, None) => {}
            }
            previous = point;
        }
        paint
            .set_color(color.with_a(29))
            .set_style(PaintStyle::Fill);
        canvas.draw_path(&area.detach(), &paint);
        paint
            .set_color(color.with_a(165))
            .set_style(PaintStyle::Stroke)
            .set_stroke_width(1.25);
        canvas.draw_path(&line.detach(), &paint);
        if history.len() == 1
            && let Some(value) = last.value
        {
            let y = (height - 4.)
                * (1. - ((value - minimum) / (maximum - minimum)).clamp(0., 1.) as f32)
                + 2.;
            paint.set_style(PaintStyle::Fill);
            canvas.draw_circle((width - 3., y), 1.8, &paint);
        }
    })
}

pub(super) fn unit_buttons(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let link = link.clone();
    ui::choice(
        theme,
        ui::motion_reduced(app),
        &[
            (ByteUnit::Auto, "Automatic"),
            (ByteUnit::MiB, "MiB"),
            (ByteUnit::GiB, "GiB"),
        ],
        app.config.performance.byte_unit,
        move |unit| {
            link.dispatch(move |app, ui| app.performance_command(ui, Command::SetByteUnit { unit }))
        },
    )
}

pub(super) fn chart_color(theme: Palette, unit: Unit, index: usize) -> Color {
    if unit == Unit::Celsius {
        return Color::from_rgb(210, 167, 96);
    }
    [
        theme.accent,
        Color::from_rgb(146, 200, 120),
        Color::from_rgb(237, 174, 95),
        Color::from_rgb(191, 152, 220),
    ][index % 4]
}

pub(super) struct PlotAxis {
    pub(super) unit: Unit,
    bounds: Option<(f64, f64)>,
    color: Color,
}

pub(super) fn plot_axes(model: &Performance, ids: &[String], theme: Palette) -> Vec<PlotAxis> {
    let mut axes = Vec::<PlotAxis>::new();
    for (index, metric) in ids.iter().filter_map(|id| model.metric(id)).enumerate() {
        let unit = metric.unit;
        if !axes.iter().any(|axis| axis.unit == unit) {
            let bounds = axis_range_for(
                model,
                ids.iter().filter_map(|id| {
                    model
                        .metric(id)
                        .filter(|item| item.unit == unit)
                        .map(|_| id.as_str())
                }),
            );
            axes.push(PlotAxis {
                unit,
                bounds,
                color: chart_color(theme, unit, index),
            });
        }
    }
    axes
}

fn axis_range_for<'a>(
    model: &Performance,
    ids: impl IntoIterator<Item = &'a str>,
) -> Option<(f64, f64)> {
    let mut reaches = (0_f64, 0_f64);
    let mut available = false;
    for metric in ids.into_iter().filter_map(|id| model.metric(id)) {
        if let Some(value) = metric.maximum {
            reaches.1 = reaches.1.max(value);
        }
        for value in model
            .history(&metric.id)
            .into_iter()
            .flatten()
            .filter_map(|sample| sample.value)
            .filter(|value| value.is_finite())
        {
            available = true;
            reaches.0 = reaches.0.min(value);
            reaches.1 = reaches.1.max(value);
        }
    }
    available.then(|| (reaches.0, reaches.1.max(reaches.0 + 1.)))
}

fn axis_ticks(unit: Unit, bounds: Option<(f64, f64)>, bytes: ByteUnit, steps: u8) -> Vec<String> {
    let Some((minimum, maximum)) = bounds else {
        return Vec::new();
    };
    (0..=steps)
        .map(|index| {
            unit.format(
                Some(maximum - f64::from(index) * (maximum - minimum) / f64::from(steps)),
                bytes,
            )
        })
        .collect()
}

pub(super) fn axis_labels(
    axis: &PlotAxis,
    bytes: ByteUnit,
    height: f32,
    compact: bool,
    right: bool,
) -> Option<Element> {
    let steps = if height < 80. { 2 } else { 4 };
    let ticks = axis_ticks(axis.unit, axis.bounds, bytes, steps);
    let font = if compact { 10. } else { 11. };
    let longest = ticks.iter().map(|tick| tick.chars().count()).max()?;
    let width = (longest as f32 * font * 0.65 + 7.).clamp(42., 112.);
    let color = axis.color;
    Some(
        rect()
            .width(Size::px(width))
            .height(Size::px(height))
            .children(ticks.into_iter().enumerate().map(|(index, text)| {
                label()
                    .position(
                        Position::new_absolute()
                            .left(2.)
                            .top(index as f32 * (height - 14.) / f32::from(steps)),
                    )
                    .width(Size::px(width - 4.))
                    .font_size(font)
                    .font_family("monospace")
                    .text_align(if right {
                        TextAlign::Left
                    } else {
                        TextAlign::Right
                    })
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .text(text)
                    .color(color)
            }))
            .into_element(),
    )
}

pub(super) fn graph(
    model: &Performance,
    ids: &[String],
    axes: &[PlotAxis],
    theme: Palette,
    height: f32,
    preview: bool,
) -> Element {
    let end = model.catalog().time_millis as f64;
    let series: Vec<_> = ids
        .iter()
        .enumerate()
        .filter_map(|(index, id)| {
            let metric = model.metric(id)?;
            let bounds = axes.iter().find(|axis| axis.unit == metric.unit)?.bounds?;
            let history = model.history(id)?.iter().copied().collect::<Vec<_>>();
            Some((chart_color(theme, metric.unit, index), bounds, history))
        })
        .collect();
    let available = !series.is_empty();
    let span = if preview {
        series
            .iter()
            .filter_map(|(_, _, history)| history.first())
            .map(|sample| end - sample.time_millis as f64)
            .fold(1., f64::max)
    } else {
        60_000.
    };
    rect()
        .width(Size::fill())
        .height(Size::px(height))
        .corner_radius(6.)
        .overflow(Overflow::Clip)
        .border(Border::new().fill(theme.accent.with_a(165)).width(1.))
        .center()
        .maybe_child((!available && !preview).then(|| {
            label()
                .text("No samples for this measurement")
                .font_size(12.)
                .color(theme.muted)
        }))
        .background(RenderCallback::new(move |context| {
            let RenderTarget::Background { canvas, .. } = context.target else {
                return;
            };
            let (width, height) = (context.size.width, context.size.height);
            let mut paint = Paint::default();
            paint.set_color(theme.background);
            canvas.draw_paint(&paint);
            paint.set_color(theme.muted.with_a(44));
            if !preview {
                let divisions = if height >= 80. { 4 } else { 2 };
                for i in 0..=divisions {
                    let y = (height - 1.) * i as f32 / divisions as f32 + 0.5;
                    canvas.draw_line((0., y), (width, y), &paint);
                }
                for i in 1..=5 {
                    let x = width * i as f32 / 6.;
                    canvas.draw_line((x, 0.), (x, height), &paint);
                }
            }
            paint.set_anti_alias(true).set_stroke_width(1.5);
            for (color, (minimum, maximum), history) in &series {
                let mut line = PathBuilder::new();
                let mut previous: Option<(f32, f32)> = None;
                let mut last = None;
                for point in history
                    .iter()
                    .map(|sample| {
                        sample.value.filter(|value| value.is_finite()).map(|value| {
                            (
                                1. + (width - 2.)
                                    * (1. - (end - sample.time_millis as f64) / span).clamp(0., 1.)
                                        as f32,
                                1. + (height - 2.)
                                    * (1.
                                        - ((value - minimum) / (maximum - minimum)).clamp(0., 1.)
                                            as f32),
                            )
                        })
                    })
                    .chain(std::iter::once(None))
                {
                    match (previous, point) {
                        (None, Some(point)) => {
                            line.move_to(point);
                        }
                        (Some(_), Some(point)) => {
                            line.line_to(point);
                        }
                        (_, None) => {}
                    }
                    last = previous;
                    previous = point;
                }
                paint.set_style(PaintStyle::Stroke).set_color(*color);
                canvas.draw_path(&line.detach(), &paint);
                if let Some(last) = last {
                    paint.set_style(PaintStyle::Fill);
                    canvas.draw_circle(last, if height >= 80. { 2.3 } else { 1.3 }, &paint);
                }
            }
        }))
        .into_element()
}
