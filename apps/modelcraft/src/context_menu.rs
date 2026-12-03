//! Context menus, opened the same way everywhere: a right click on the thing, or the Menu key or
//! Shift+F10 while it has the keyboard focus.
//!
//! A menu opened from the keyboard sits under the focused widget (there is no pointer position
//! to use) and takes the focus on its first entry, so the arrows, Enter and Esc work at once. When
//! the menu closes and nothing else took the focus (Esc, or an entry that closed it), the focus
//! goes back to the widget the menu belongs to: the keyboard user is never left with no focus.
//!
//! Each surface fills its menu with the actions that apply to it; entries are the same
//! [`Action`]s the menus, the command palette and the shortcuts run ([`entry`]).

use egui::{FocusDirection, Id, Key, Modifiers, Popup, Response, SetOpenCommand, Ui};

use crate::actions::Action;
use crate::app::ModelApp;

/// What is remembered about an open context menu between frames.
#[derive(Clone, Copy, Debug, Default)]
struct Open {
    /// It was opened from the keyboard: anchor it to the widget, not the pointer.
    keyboard: bool,
    /// Move the focus onto the first entry once the menu has been laid out.
    enter: bool,
}

fn state_id(popup: Id) -> Id {
    popup.with("modelcraft-context-menu")
}

/// How a context menu was asked for this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    None,
    Pointer,
    Keyboard,
}

/// The Menu key or Shift+F10, pressed while `r` has the focus (the key is used up).
pub fn keyboard_request(ui: &Ui, r: &Response) -> bool {
    r.has_focus() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Menu) || i.consume_key(Modifiers::SHIFT, Key::F10))
}

/// Whether a context menu should open for `r` this frame: a right click, or the Menu key or
/// Shift+F10 while it has the focus. Call it before [`show`] when the surface has to do something
/// first (the viewport selects what is under the pointer); [`attach`] does both.
pub fn requested(ui: &Ui, r: &Response) -> Request {
    if r.secondary_clicked() {
        Request::Pointer
    } else if keyboard_request(ui, r) {
        Request::Keyboard
    } else {
        Request::None
    }
}

/// Show `r`'s context menu: opened by a right click or, while `r` has the focus, the Menu key or
/// Shift+F10. Returns whether it is open.
pub fn attach(ui: &Ui, r: &Response, add: impl FnOnce(&mut Ui)) -> bool {
    let req = requested(ui, r);
    show(ui, r, req, add)
}

/// Show `r`'s context menu for a request from [`requested`]. Returns whether it is open.
pub fn show(ui: &Ui, r: &Response, req: Request, add: impl FnOnce(&mut Ui)) -> bool {
    let ctx = ui.ctx().clone();
    let popup_id = Popup::default_response_id(r);
    let sid = state_id(popup_id);
    let was_open = Popup::is_id_open(&ctx, popup_id);
    let mut st: Open = ctx.data(|d| d.get_temp(sid)).unwrap_or_default();
    match req {
        Request::Keyboard => st = Open { keyboard: true, enter: true },
        Request::Pointer => st = Open::default(),
        Request::None => {}
    }
    let mut popup = Popup::context_menu(r);
    if req == Request::Keyboard {
        popup = popup.open_memory(SetOpenCommand::Bool(true));
    }
    if st.keyboard {
        popup = popup.anchor(r.rect);
    }
    let anchor = r.id;
    let shown = popup.show(|ui| {
        // Enter the menu from the widget that has the focus, as a Down arrow press would.
        if st.enter && !ui.is_sizing_pass() && ui.memory(|m| m.focused()) == Some(anchor) {
            ui.memory_mut(|m| m.move_focus(FocusDirection::Down));
            st.enter = false;
        }
        add(ui);
    });
    let open = shown.is_some() && Popup::is_id_open(&ctx, popup_id);
    let rid = return_id(popup_id);
    if open {
        ctx.data_mut(|d| {
            d.insert_temp(sid, st);
            d.remove::<u8>(rid);
        });
    } else {
        ctx.data_mut(|d| d.remove::<Open>(sid));
        if was_open {
            // Watch the next frames: the entry that had the focus goes away with the menu.
            ctx.data_mut(|d| d.insert_temp(rid, RETURN_FRAMES));
        }
        if let Some(left) = ctx.data(|d| d.get_temp::<u8>(rid)) {
            match ctx.memory(|m| m.focused()) {
                // The focus fell out with the menu (Esc, or an entry that closed it): give it back
                // to the widget the menu belongs to.
                None => {
                    r.request_focus();
                    ctx.data_mut(|d| d.remove::<u8>(rid));
                }
                // Back on the widget already.
                Some(f) if f == anchor => {
                    ctx.data_mut(|d| d.remove::<u8>(rid));
                }
                // On something else (the entry that is going away, or a field the entry opened):
                // only an empty focus is given back, for a few frames.
                Some(_) if left == 0 => {
                    ctx.data_mut(|d| d.remove::<u8>(rid));
                }
                Some(_) => {
                    ctx.data_mut(|d| d.insert_temp(rid, left - 1));
                }
            }
            ctx.request_repaint();
        }
    }
    open
}

/// Frames after a menu closes during which a lost focus is given back to its widget.
const RETURN_FRAMES: u8 = 3;

fn return_id(popup: Id) -> Id {
    popup.with("modelcraft-context-menu-return")
}

/// One menu entry that runs `a` (its label and shortcut as everywhere else) and closes the menu.
pub fn entry(app: &mut ModelApp, ui: &mut Ui, a: Action) {
    crate::panels::action_button(app, ui, a);
}

/// Entries for several actions, in order.
pub fn entries(app: &mut ModelApp, ui: &mut Ui, actions: impl IntoIterator<Item = Action>) {
    for a in actions {
        entry(app, ui, a);
    }
}
