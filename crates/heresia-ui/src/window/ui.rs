//! Native building blocks shared by workspaces, settings and plugin contributions.
use super::*;
use freya_components::scrollviews::{ScrollController, VirtualItem};
use std::collections::BTreeMap;

mod controls;
mod grid;
mod menus;
mod motion;
mod presence;
mod scoped_menu;
mod segments;
mod tooltip;

pub(super) use controls::{
    ICON_BUTTON_SIZE, ResizeHandle, action, bar, card, heading, icon_button, notice, popup_button,
    surface,
};
pub(super) use grid::{
    InventoryLayout, InventoryRow, RowFocus, inventory_columns, inventory_header, inventory_rows,
    inventory_rows_at, inventory_state_button, restore_inspector_focus,
};
pub(super) use menus::{MenuPane, menu, menu_button, menu_button_with_hint, submenu_button};
pub(super) use motion::{SlidingDock, WorkspaceFade, motion_reduced};
pub(super) use presence::{EXIT_MS, instant, use_presence};
pub(super) use scoped_menu::{Entry, Kind, MenuState, ScopedMenu, step_back};
pub(super) use segments::choice;
pub(super) use tooltip::{TipSide, tip, wrapped_tip};
