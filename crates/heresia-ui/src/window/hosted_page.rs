use super::*;
use freya_core::elements::image::{AspectRatio, ImageHandle, SamplingMode, image};
use freya_engine::prelude::{AlphaType, ColorType, Data, ImageInfo, raster_from_data};
use heresia_api::surface::{
    COORDINATE_MAX, Input as PageInput, MAX_VIEWPORT, Point, raster::Bitmap,
};
use heresia_plugins::host::PageMount;
use std::{cell::RefCell, rc::Rc};

#[derive(PartialEq)]
pub(super) struct Page {
    pub link: Link,
    pub mount: PageMount,
    pub content: Element,
}

impl Component for Page {
    fn render_key(&self) -> DiffKey {
        (&self.mount.token).into()
    }

    fn render(&self) -> impl IntoElement {
        let focused = Platform::get().current_window().is_app_focused;
        let focus_link = self.link.clone();
        let focus_mount = self.mount.clone();
        use_side_effect(move || {
            let focused = *focused.read();
            focus_link.send_page_input(&focus_mount, PageInput::Focus { focused });
        });
        let sizing = self.link.clone();
        let mount = self.mount.clone();
        rect()
            .expanded()
            .on_sized(move |event: Event<SizedEventData>| {
                if let Some((width, height)) = viewport(&event) {
                    sizing.send_page_input(&mount, PageInput::Resize { width, height });
                }
            })
            .child(self.content.clone())
    }
}

impl Link {
    fn send_page_input(&self, mount: &PageMount, input: PageInput) {
        let mut app = self.0.app.borrow_mut();
        if !app.settings_open
            && app.config.last_workspace == Workspace::PluginView
            && !app.plugin_confirm_open()
            && app.pending_control.is_none()
        {
            app.page_input(mount, input);
            self.request_repaint_after(Duration::from_millis(16));
        }
    }
}

fn viewport(event: &SizedEventData) -> Option<(u16, u16)> {
    let (w, h) = (event.area.width(), event.area.height());
    (w.is_finite() && h.is_finite() && w > 0. && h > 0.).then(|| {
        let dimension = |value: f32| value.round().clamp(1., f32::from(MAX_VIEWPORT)) as u16;
        (dimension(w), dimension(h))
    })
}

#[derive(PartialEq)]
pub(super) struct Canvas {
    pub link: Link,
    pub mount: PageMount,
    pub canvas: String,
    pub label: String,
    pub height: u16,
    pub theme: Palette,
    pub pixels: Option<Bitmap>,
}

impl Component for Canvas {
    fn render_key(&self) -> DiffKey {
        (&(self.mount.token, &self.canvas)).into()
    }

    fn render(&self) -> impl IntoElement {
        let a11y = use_a11y();
        let focus = use_focus(a11y);
        let mut size = use_state(|| (0., 0.));
        let sizing = self.link.clone();
        let mount = self.mount.clone();
        let id = self.canvas.clone();
        let activate = self.link.clone();
        let activate_mount = self.mount.clone();
        let activate_id = self.canvas.clone();
        let cache = use_hook(|| Rc::new(RefCell::new(None::<(Bitmap, ImageHandle)>)));
        let picture = {
            let mut cached = cache.borrow_mut();
            match &self.pixels {
                Some(bitmap) if cached.as_ref().is_some_and(|(old, _)| old == bitmap) => {}
                Some(bitmap) => {
                    *cached = bitmap_image(bitmap.clone()).map(|image| (bitmap.clone(), image))
                }
                None => *cached = None,
            }
            cached.as_ref().map(|(_, handle)| {
                rect().expanded().interactive(false).child(
                    image(handle.clone())
                        .expanded()
                        .aspect_ratio(AspectRatio::None)
                        .sampling_mode(SamplingMode::Bilinear),
                )
            })
        };
        let theme = self.theme;
        rect()
            .width(Size::fill())
            .height(Size::px(f32::from(self.height)))
            .background(theme.background)
            .border(Border::new().width(1.).fill(if focus() == Focus::Keyboard {
                theme.accent
            } else {
                theme.muted.with_a(66)
            }))
            .overflow(Overflow::Clip)
            .cursor(CursorIcon::Pointer)
            .a11y_id(a11y)
            .a11y_alt(self.label.clone())
            .a11y_role(AccessibilityRole::Button)
            .a11y_focusable(true)
            .on_sized(move |event: Event<SizedEventData>| {
                if let Some((width, height)) = viewport(&event) {
                    size.set_if_modified((
                        f64::from(event.area.width()),
                        f64::from(event.area.height()),
                    ));
                    sizing.send_page_input(
                        &mount,
                        PageInput::CanvasResize {
                            canvas: id.clone(),
                            width,
                            height,
                        },
                    );
                }
            })
            .on_press(move |event: Event<PressEventData>| {
                let local = match &*event {
                    PressEventData::Mouse(mouse) => Some(mouse.element_location),
                    PressEventData::Touch(touch) => Some(touch.element_location),
                    _ => None,
                };
                let (width, height) = *size.peek();
                let point = if let Some(local) = local {
                    let Some(point) = normalized(local.x, local.y, width, height) else {
                        return;
                    };
                    Some(point)
                } else {
                    None
                };
                event.stop_propagation();
                a11y.request_focus();
                activate.send_page_input(
                    &activate_mount,
                    PageInput::Activate {
                        canvas: activate_id.clone(),
                        point,
                    },
                );
            })
            .maybe_child(picture)
    }
}

fn bitmap_image(bitmap: Bitmap) -> Option<ImageHandle> {
    let (width, height) = bitmap.layout.dimensions();
    let info = ImageInfo::new(
        (i32::from(width), i32::from(height)),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let image = raster_from_data(&info, Data::new_with_owner(bitmap), usize::from(width) * 4)?;
    Some(ImageHandle::new(image, Bytes::new()))
}

fn normalized(x: f64, y: f64, width: f64, height: f64) -> Option<Point> {
    let local = |value: f64, max: f64| {
        (max > 0. && (0. ..max).contains(&value))
            .then(|| (value / max * f64::from(COORDINATE_MAX)).round() as u16)
    };
    Some(Point {
        x: local(x, width)?,
        y: local(y, height)?,
    })
}
