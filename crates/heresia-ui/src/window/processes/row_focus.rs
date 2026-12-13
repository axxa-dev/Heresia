use super::*;

#[derive(PartialEq)]
pub(super) struct ProcessRowFocus {
    pub(super) link: Link,
    pub(super) index: usize,
    pub(super) key: ProcessKey,
    pub(super) focus: RowFocus,
    pub(super) line: Element,
    pub(super) width: f32,
    pub(super) theme: Palette,
}

impl Component for ProcessRowFocus {
    fn render(&self) -> impl IntoElement {
        let id = use_a11y();
        let focused = use_focus(id);
        let index = self.index;
        let focus = self.focus.clone();
        focus.register(index, id);
        let layout_focus = focus.clone();
        let link = self.link.clone();
        let mouse = link.clone();
        let key = self.key;
        let point = use_hook(|| Rc::new(Cell::new([0_f32; 2])));
        let measure = point.clone();
        let theme = self.theme;
        rect()
            .width(Size::px(self.width))
            .height(Size::px(focus.height))
            .a11y_id(id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Row)
            .on_sized(move |event: Event<SizedEventData>| {
                measure.set([event.area.min_x() + 30., event.area.center().y]);
                layout_focus.laid_out(index, id);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                if event.is_primary() {
                    id.request_focus();
                    mouse.0.inspector_row_focus.set(Some(id));
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if !id.is_focused() {
                    return;
                }
                let menu = (event.key == Key::Named(NamedKey::ContextMenu) && event.modifiers.is_empty())
                    || (event.key == Key::Named(NamedKey::F10) && event.modifiers == Modifiers::SHIFT);
                if menu {
                    event.stop_propagation();
                    event.prevent_default();
                    link.0.inspector_row_focus.set(Some(id));
                    link.dispatch(|app, _| app.open_process_menu(key, point.get()));
                    return;
                }
                if !event.modifiers.is_empty() {
                    return;
                }
                if event.is_press_event() {
                    event.stop_propagation();
                    event.prevent_default();
                    link.0.inspector_row_focus.set(Some(id));
                    link.dispatch(|app, ui| {
                        app.process_menu = None;
                        app.open_inspector(ui, key, app.opening_tab(), false);
                    });
                    return;
                }
                let Key::Named(named) = event.key else { return };
                if !matches!(named, NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Home | NamedKey::End | NamedKey::ArrowLeft | NamedKey::ArrowRight) {
                    return;
                }
                event.stop_propagation();
                event.prevent_default();
                let target = {
                    let app = link.0.app.borrow();
                    let is_process = |row: &hierarchy::DisplayRow| matches!(row, hierarchy::DisplayRow::Process(_));
                    let rows = &app.display_rows;
                    match named {
                        NamedKey::ArrowUp => rows.get(..index).and_then(|rows| rows.iter().rposition(is_process)),
                        NamedKey::ArrowDown => rows.get(index + 1..).and_then(|rows| rows.iter().position(is_process)).map(|next| index + 1 + next),
                        NamedKey::Home => rows.iter().position(is_process),
                        NamedKey::End => rows.iter().rposition(is_process),
                        NamedKey::ArrowLeft | NamedKey::ArrowRight => {
                            let Some(hierarchy::DisplayRow::Process(row)) = rows.get(index).copied() else { return };
                            let expand = named == NamedKey::ArrowRight;
                            if app.branches[row] && app.collapsed.contains(&key) == expand {
                                drop(app);
                                link.dispatch(|app, _| app.toggle_process_children(key));
                                return;
                            }
                            if expand { return; }
                            let hierarchy::Siblings::Children(parent) = app.siblings[row] else { return };
                            rows[..index].iter().rposition(|entry| {
                                matches!(entry, hierarchy::DisplayRow::Process(row) if app.snapshot.processes[app.rows[*row]].key == parent)
                            })
                        }
                        _ => None,
                    }
                };
                if let Some(target) = target {
                    focus.go(target);
                }
            })
            .child(self.line.clone())
            .maybe_child((focused() == Focus::Keyboard).then(|| {
                rect().interactive(false).position(Position::new_absolute().left(0.).top(0.))
                    .width(Size::fill()).height(Size::fill()).border(Border::left(theme.accent, 2.))
            }))
    }
}
