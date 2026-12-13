use super::*;

pub(in crate::window) fn inventory_columns(workspace: Workspace) -> [(&'static str, f32); 4] {
    match workspace {
        Workspace::Services => [
            ("Name", 3.),
            ("PID", 1.),
            ("State", 2.),
            ("Description", 4.),
        ],
        Workspace::Containers => [("Name", 2.), ("Image", 2.), ("Engine", 1.), ("State", 1.)],
        _ => unreachable!("only inventories provide these columns"),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::window) struct InventoryLayout {
    order: [usize; 4],
    pub widths: [f32; 4],
    pub total: f32,
    workspace_width: f32,
    /// The size of this page's rows, pictures and text (`Config::page_scales`).
    pub scale: f32,
}

impl InventoryLayout {
    pub fn new(app: &Workbench, workspace: Workspace, inspector: bool) -> Self {
        let columns = inventory_columns(workspace);
        let prefs = app.config.inventory_columns(workspace);
        let window = Platform::get().current_window().root_size.read().width;
        let view = plugin_view::view_name(workspace, None);
        let left = app.side_panel_at(&view, heresia_api::api::Side::Left);
        let devices = if performance_view::sidebar_open(app, left.as_deref()) {
            performance_view::sidebar_width(app) + 14.
        } else {
            0.
        };
        let workspace_width = window - devices;
        let available = workspace_width
            - if inspector {
                inspector::dock_width(app, workspace_width) + 8.
            } else {
                0.
            };
        let (fixed, weights, count) =
            (0..4)
                .filter(|&i| !prefs.hidden[i])
                .fold((0., 0., 0), |(fixed, weights, count), i| {
                    if prefs.widths[i] == 0 {
                        (fixed, weights + columns[i].1, count + 1)
                    } else {
                        (fixed + f32::from(prefs.widths[i]), weights, count)
                    }
                });
        let extra = (available - fixed - count as f32 * 54.).max(0.);
        let widths = std::array::from_fn(|i| {
            if prefs.hidden[i] {
                0.
            } else if prefs.widths[i] != 0 {
                f32::from(prefs.widths[i])
            } else {
                54. + extra * columns[i].1 / weights
            }
        });
        Self {
            order: prefs.order,
            widths,
            total: widths.iter().sum(),
            workspace_width,
            scale: app.config.page_scale(workspace),
        }
    }

    /// The height of one row of this page: the row density at the page's size.
    pub fn row_height(self, app: &Workbench) -> f32 {
        app.config.row_density.height() * self.scale
    }

    pub fn dock(
        self,
        link: &Link,
        app: &Workbench,
        theme: Palette,
        content: Option<Element>,
    ) -> SlidingDock {
        let width = self.workspace_width;
        SlidingDock::new(
            app,
            false,
            inspector::dock_width(app, width) + 8.,
            theme,
            content.map(|content| {
                rect()
                    .expanded()
                    .horizontal()
                    .content(Content::Flex)
                    .child(inspector::splitter(link, app, theme, width))
                    .child(content)
                    .into_element()
            }),
        )
    }

    fn visible(self) -> impl DoubleEndedIterator<Item = usize> {
        self.order
            .into_iter()
            .filter(move |&column| self.widths[column] > 0.)
    }

    pub fn cells(
        self,
        theme: Palette,
        values: [String; 4],
        color: impl Fn(usize, &str) -> Color,
    ) -> Element {
        self.cells_led(theme, values, None, color)
    }

    /// As `cells`, with a small mark before the text of the first column.
    pub fn cells_led(
        self,
        theme: Palette,
        values: [String; 4],
        lead: Option<Element>,
        color: impl Fn(usize, &str) -> Color,
    ) -> Element {
        let mut values = values.map(Some);
        let mut lead = lead;
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .horizontal()
            .cross_align(Alignment::Center)
            .children(self.visible().map(|column| {
                let value = values[column].take().expect("unique column");
                let text = label()
                    .color(color(column, &value))
                    .text(value)
                    .font_size(13. * self.scale)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis);
                let mark = if column == 0 { lead.take() } else { None };
                let content = match mark {
                    Some(mark) => rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .spacing(6.)
                        .child(mark)
                        .child(text.width(Size::flex(1.)))
                        .into_element(),
                    None => text.into_element(),
                };
                rect()
                    .width(Size::px(self.widths[column]))
                    .height(Size::fill())
                    .padding((0., 8.))
                    .main_align(Alignment::Center)
                    .overflow(Overflow::Clip)
                    .a11y_role(AccessibilityRole::Cell)
                    .child(content)
                    .border(Border::right(theme.muted.with_a(22), 1.))
            }))
            .into_element()
    }
}

#[derive(Clone, PartialEq)]
pub(in crate::window) struct RowFocus {
    visible: Rc<RefCell<BTreeMap<usize, AccessibilityId>>>,
    pending: Rc<Cell<Option<usize>>>,
    scroll: ScrollController,
    pub height: f32,
}

impl RowFocus {
    pub fn new(scroll: ScrollController, height: f32) -> Self {
        Self {
            visible: use_hook(|| Rc::new(RefCell::new(BTreeMap::new()))),
            pending: use_hook(|| Rc::new(Cell::new(None))),
            scroll,
            height,
        }
    }

    pub fn register(&self, index: usize, id: AccessibilityId) {
        let visible = self.visible.clone();
        use_side_effect_with_deps(&index, move |index| {
            let mut visible = visible.borrow_mut();
            visible.retain(|_, entry| *entry != id);
            visible.insert(*index, id);
        });
        let visible = self.visible.clone();
        use_drop(move || visible.borrow_mut().retain(|_, entry| *entry != id));
    }

    pub fn laid_out(&self, index: usize, id: AccessibilityId) {
        if self.pending.get() == Some(index) {
            self.pending.set(None);
            id.request_focus();
        }
    }

    pub fn go(&self, index: usize) {
        let mut scroll = self.scroll;
        let viewport = scroll
            .bounds
            .peek()
            .map_or(0., |(_, size)| size.height as f32);
        let start = index as f32 * self.height;
        let offset = -scroll.position().y as f32;
        if start + offset < 0. {
            scroll.scroll_to_y(f64::from(start.ceil() as i32));
        } else if start + self.height + offset > viewport && viewport > 0. {
            scroll.scroll_to_y(f64::from((start + self.height - viewport).ceil() as i32));
        }
        self.focus_at(index);
    }

    pub fn focus_at(&self, index: usize) {
        if let Some(id) = self.visible.borrow().get(&index) {
            self.pending.set(None);
            id.request_focus();
        } else {
            self.pending.set(Some(index));
        }
    }
}

pub(in crate::window) fn inventory_rows<D, B>(
    data: D,
    length: usize,
    height: f32,
    build: B,
) -> impl IntoElement
where
    D: Clone + PartialEq + 'static,
    B: Fn(VirtualItem, &D, &RowFocus, usize) -> Element + Clone + 'static,
{
    inventory_rows_at(data, length, height, None, build)
}

/// As `inventory_rows`, scrolled so that row `.0` is in view whenever the request `.1` is new.
pub(in crate::window) fn inventory_rows_at<D, B>(
    data: D,
    length: usize,
    height: f32,
    reveal: Option<(usize, u64)>,
    build: B,
) -> impl IntoElement
where
    D: Clone + PartialEq + 'static,
    B: Fn(VirtualItem, &D, &RowFocus, usize) -> Element + Clone + 'static,
{
    InventoryRows {
        data,
        length,
        height,
        reveal,
        build,
    }
}

struct InventoryRows<D, B> {
    data: D,
    length: usize,
    height: f32,
    reveal: Option<(usize, u64)>,
    build: B,
}

impl<D: PartialEq, B> PartialEq for InventoryRows<D, B> {
    fn eq(&self, other: &Self) -> bool {
        // As with VirtualScrollView, render-varying values must be in data.
        self.data == other.data
            && self.length == other.length
            && self.height == other.height
            && self.reveal == other.reveal
    }
}

impl<D, B> Component for InventoryRows<D, B>
where
    D: Clone + PartialEq + 'static,
    B: Fn(VirtualItem, &D, &RowFocus, usize) -> Element + Clone + 'static,
{
    fn render(&self) -> impl IntoElement {
        let scroll = use_scroll_controller(ScrollConfig::default);
        let height = self.height;
        use_side_effect_with_deps(&self.reveal, move |reveal| {
            if let Some((index, _)) = *reveal {
                let mut scroll = scroll;
                let viewport = scroll
                    .bounds
                    .peek()
                    .map_or(0., |(_, size)| size.height as f32);
                let target = (index as f32 * height - ((viewport - height) / 2.).max(0.)).max(0.);
                scroll.scroll_to_y(f64::from(target.round() as i32));
            }
        });
        let focus = RowFocus::new(scroll, self.height);
        let build = self.build.clone();
        VirtualScrollView::new_with_data(
            (self.data.clone(), focus, self.length),
            move |item, (data, focus, length)| build(item, data, focus, *length),
        )
        .scroll_controller(scroll)
        .item_size(self.height)
        .length(self.length)
        .expanded()
    }
}

#[derive(PartialEq)]
pub(in crate::window) struct InventoryRow {
    pub key: String,
    pub link: Link,
    pub theme: Palette,
    pub selected: bool,
    pub height: f32,
    pub navigation: (usize, usize, RowFocus),
    pub cells: Element,
    pub select: EventHandler<()>,
    pub menu: EventHandler<[f32; 2]>,
}

impl Component for InventoryRow {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.key)
    }

    fn render(&self) -> impl IntoElement {
        let id = use_a11y();
        let focused = use_focus(id);
        let (index, length, focus) = &self.navigation;
        let (index, length, focus) = (*index, *length, focus.clone());
        focus.register(index, id);
        let layout_focus = focus.clone();
        let keyboard = focused() == Focus::Keyboard;
        let pos = use_hook(|| Rc::new(Cell::new([0_f32; 2])));
        let measure = pos.clone();
        let select = self.select.clone();
        let select_key = select.clone();
        let menu = self.menu.clone();
        let mouse_menu = self.menu.clone();
        let link = self.link.clone();
        let primary_link = link.clone();
        let secondary_link = link.clone();
        let theme = self.theme;
        rect()
            .width(Size::fill())
            .height(Size::px(self.height))
            .a11y_id(id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Row)
            .a11y_builder(|node| node.set_selected(self.selected))
            .border(if keyboard || self.selected {
                Border::left(theme.accent, 2.)
            } else {
                Border::bottom(theme.muted.with_a(38), 1.)
            })
            .background(if self.selected {
                theme.fill
            } else {
                theme.background
            })
            .on_sized(move |event: Event<SizedEventData>| {
                measure.set([event.area.min_x() + 30., event.area.center().y]);
                layout_focus.laid_out(index, id);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                id.request_focus();
                primary_link.0.inspector_row_focus.set(Some(id));
                select.call(());
            })
            .on_secondary_down(move |event: Event<PressEventData>| {
                let PressEventData::Mouse(mouse) = &*event else {
                    return;
                };
                event.stop_propagation();
                id.request_focus();
                secondary_link.0.inspector_row_focus.set(Some(id));
                mouse_menu.call([
                    mouse.global_location.x as f32,
                    mouse.global_location.y as f32,
                ]);
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                let context = (event.key == Key::Named(NamedKey::ContextMenu)
                    && event.modifiers.is_empty())
                    || (event.key == Key::Named(NamedKey::F10)
                        && event.modifiers == Modifiers::SHIFT);
                if !id.is_focused() {
                    return;
                }
                if context {
                    event.stop_propagation();
                    event.prevent_default();
                    link.0.inspector_row_focus.set(Some(id));
                    menu.call(pos.get());
                    return;
                }
                if !event.modifiers.is_empty() || length == 0 {
                    return;
                }
                // `on_press` installs a key handler; this handler replaces it to
                // support navigation, so explicitly preserve keyboard activation.
                if event.is_press_event() {
                    event.stop_propagation();
                    event.prevent_default();
                    link.0.inspector_row_focus.set(Some(id));
                    select_key.call(());
                    return;
                }
                let target = match event.key {
                    Key::Named(NamedKey::ArrowUp) => index.saturating_sub(1),
                    Key::Named(NamedKey::ArrowDown) => (index + 1).min(length - 1),
                    Key::Named(NamedKey::Home) => 0,
                    Key::Named(NamedKey::End) => length - 1,
                    _ => return,
                };
                event.stop_propagation();
                event.prevent_default();
                focus.go(target);
            })
            .child(self.cells.clone())
    }
}

pub(in crate::window) fn restore_inspector_focus(link: &Link) {
    if let Some(row) = link.0.inspector_row_focus.get() {
        row.request_focus();
    }
}

pub(in crate::window) fn inventory_header(
    link: &Link,
    theme: Palette,
    workspace: Workspace,
    layout: InventoryLayout,
    view: &InventoryView,
) -> Element {
    let columns = inventory_columns(workspace);
    let items = layout
        .visible()
        .map(|column| {
            let name = columns[column].0;
            let width = layout.widths[column];
            let sort = link.clone();
            let menu = link.clone();
            let resize = link.clone();
            let direction = view
                .sort
                .filter(|(i, _)| *i == column)
                .map(|(_, descending)| descending);
            let face = rect()
                .expanded()
                .a11y_role(AccessibilityRole::ColumnHeader)
                .on_secondary_down(move |event: Event<PressEventData>| {
                    workspace_menu::show(
                        &menu,
                        &event,
                        workspace_menu::Target::Inventory(workspace, Some(column)),
                    );
                })
                .child(
                    control(theme, direction.is_some(), true)
                        .expanded()
                        .on_press(move |event: Event<PressEventData>| {
                            if reorder::released(&sort, &event) {
                                return;
                            }
                            sort.dispatch(|app, _| {
                                app.inventory_grid_mut(workspace).cycle_sort(column)
                            })
                        })
                        .child(
                            label()
                                .text(name.to_owned())
                                .color(theme.text)
                                .font_size(12. * layout.scale)
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis),
                        )
                        .maybe_child(direction.map(|down| {
                            label()
                                .text(if down { "▼" } else { "▲" })
                                .color(theme.accent)
                        })),
                )
                .into_element();
            reorder::Item {
                id: reorder::KeyId::Inventory(workspace, column),
                title: name.to_owned(),
                width,
                face,
                resize: Some(ResizeHandle {
                    name: format!("Resize {name} column"),
                    value: width,
                    direction: 1.,
                    color: theme.muted,
                    resize: (move |value: f32| {
                        resize.dispatch(|app, _| {
                            app.config.inventory_columns_mut(workspace).widths[column] =
                                value.round().clamp(54., 1600.) as u16;
                        })
                    })
                    .into(),
                }),
            }
        })
        .collect();
    surface(theme)
        .height(Size::px(32. * layout.scale))
        .child(reorder::Strip {
            link: link.clone(),
            theme,
            viewport: reorder::Viewport::Inventory,
            height: 31. * layout.scale,
            gap: 0.,
            items,
        })
        .into_element()
}

pub(in crate::window) fn inventory_state_button(
    link: &Link,
    theme: Palette,
    workspace: Workspace,
    grid: &InventoryView,
) -> Element {
    let menu = link.clone();
    let value = grid.state.as_deref().unwrap_or("All states");
    control(theme, grid.state.is_some(), true)
        .child(label().text(format!("State filter: {value}")))
        .on_press(move |event: Event<PressEventData>| {
            let position = match &*event {
                PressEventData::Mouse(mouse) => [
                    mouse.global_location.x as f32,
                    mouse.global_location.y as f32,
                ],
                _ => [12., 102.],
            };
            workspace_menu::show_at(
                &menu,
                workspace_menu::Target::Inventory(workspace, None),
                position,
            );
        })
        .into_element()
}
