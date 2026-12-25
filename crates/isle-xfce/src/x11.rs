// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::RefCell;
use std::sync::mpsc;

use gtk::prelude::*;
use gtk4 as gtk;
use x11rb::connection::Connection as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClipOrdering, ConfigureWindowAux, ConnectionExt as _,
    ModMask, PropMode, Rectangle, StackMode, Window,
};
use x11rb::rust_connection::RustConnection;

type Error = Box<dyn std::error::Error>;

thread_local! {
    static CONNECTION: RefCell<Option<RustConnection>> = const { RefCell::new(None) };
}

fn with_connection<T>(
    request: impl FnOnce(&RustConnection) -> Result<T, Error>,
) -> Result<T, Error> {
    CONNECTION.with_borrow_mut(|cached| {
        let conn = match cached.take() {
            Some(conn) => conn,
            None => x11rb::connect(None)?.0,
        };
        let res = request(&conn)?;
        *cached = Some(conn);
        Ok(res)
    })
}

fn intern_atom(conn: &RustConnection, name: &[u8]) -> Result<u32, Error> {
    Ok(conn.intern_atom(false, name)?.reply()?.atom)
}

/// Configures the realized, unmapped GTK window as an override-redirect XFCE overlay
/// that stays above panels and windows on all workspaces.
pub fn configure_island_window(window: &gtk::Window) -> Result<(), Error> {
    let xid = xid(window)?;
    sync_gdk(window);
    with_connection(|conn| {
        let attrs = ChangeWindowAttributesAux::new().override_redirect(1);
        conn.change_window_attributes(xid, &attrs)?.check()?;

        // Set EWMH dock/sticky/skip hints for compositors (xfwm4, picom).
        let wm_type = intern_atom(conn, b"_NET_WM_WINDOW_TYPE")?;
        let dock_type = intern_atom(conn, b"_NET_WM_WINDOW_TYPE_DOCK")?;
        conn.change_property(
            PropMode::REPLACE,
            xid,
            wm_type,
            AtomEnum::ATOM,
            32,
            1,
            &dock_type.to_ne_bytes(),
        )?
        .check()?;

        let wm_state = intern_atom(conn, b"_NET_WM_STATE")?;
        let states = [
            intern_atom(conn, b"_NET_WM_STATE_ABOVE")?,
            intern_atom(conn, b"_NET_WM_STATE_STICKY")?,
            intern_atom(conn, b"_NET_WM_STATE_SKIP_TASKBAR")?,
            intern_atom(conn, b"_NET_WM_STATE_SKIP_PAGER")?,
        ];
        let mut bytes = Vec::with_capacity(states.len() * 4);
        for s in states {
            bytes.extend_from_slice(&s.to_ne_bytes());
        }
        conn.change_property(
            PropMode::REPLACE,
            xid,
            wm_state,
            AtomEnum::ATOM,
            32,
            states.len() as u32,
            &bytes,
        )?
        .check()?;

        // Show on all workspaces.
        let desktop = intern_atom(conn, b"_NET_WM_DESKTOP")?;
        conn.change_property(
            PropMode::REPLACE,
            xid,
            desktop,
            AtomEnum::CARDINAL,
            32,
            1,
            &0xFFFF_FFFFu32.to_ne_bytes(),
        )?
        .check()?;

        Ok(())
    })
}

/// Moves, resizes, and raises the window above other windows. Coordinates are in logical pixels.
pub fn place(window: &gtk::Window, x: i32, y: i32, width: i32, height: i32) -> Result<(), Error> {
    let scale = window.scale_factor();
    let xid = xid(window)?;
    sync_gdk(window);
    let geometry = ConfigureWindowAux::new()
        .x(x * scale)
        .y(y * scale)
        .width((width.max(1) * scale) as u32)
        .height((height.max(1) * scale) as u32)
        .stack_mode(StackMode::ABOVE);
    with_connection(|conn| Ok(conn.configure_window(xid, &geometry)?.check()?))
}

/// Restricts X11 pointer input to the given rectangle (in logical pixels) inside the window,
/// so transparent margins pass clicks through to XFCE panels and windows underneath.
pub fn set_input_rect(
    window: &gtk::Window,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), Error> {
    let scale = window.scale_factor();
    let xid = xid(window)?;
    let rect = Rectangle {
        x: (x * scale) as i16,
        y: (y * scale) as i16,
        width: (width.max(1) * scale) as u16,
        height: (height.max(1) * scale) as u16,
    };
    with_connection(|conn| {
        Ok(conn
            .shape_rectangles(
                SO::SET,
                SK::INPUT,
                ClipOrdering::UNSORTED,
                xid,
                0,
                0,
                &[rect],
            )?
            .check()?)
    })
}

/// Returns `(app_id, app_name)` of the currently focused X11 window via `_NET_ACTIVE_WINDOW`.
pub fn active_window_info() -> Option<(String, String)> {
    with_connection(|conn| {
        let root = conn.setup().roots[0].root;
        let active_atom = intern_atom(conn, b"_NET_ACTIVE_WINDOW")?;
        let reply = conn
            .get_property(false, root, active_atom, AtomEnum::WINDOW, 0, 1)?
            .reply()?;
        let win = reply.value32().and_then(|mut it| it.next()).filter(|&w| w != 0);
        let Some(win) = win else {
            return Ok(None);
        };

        // Read WM_CLASS: two NUL-terminated strings (instance\0class\0).
        let class_reply = conn
            .get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)?
            .reply()?;
        let class_parts: Vec<&str> = class_reply
            .value
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .filter_map(|s| std::str::from_utf8(s).ok())
            .collect();
        let app_id = class_parts
            .last()
            .or_else(|| class_parts.first())
            .copied()
            .unwrap_or("")
            .to_owned();
        if app_id.is_empty() {
            return Ok(None);
        }

        // Prefer _NET_WM_NAME, fallback to WM_CLASS class name.
        let utf8_atom = intern_atom(conn, b"UTF8_STRING").ok();
        let net_name_atom = intern_atom(conn, b"_NET_WM_NAME").ok();
        let title = if let (Some(utf8), Some(net_name)) = (utf8_atom, net_name_atom) {
            conn.get_property(false, win, net_name, utf8, 0, 256)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| String::from_utf8(r.value).ok())
                .filter(|s| !s.trim().is_empty())
        } else {
            None
        };

        let name = title.unwrap_or_else(|| app_id.clone());
        Ok(Some((app_id, name)))
    })
    .ok()
    .flatten()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hotkey {
    Assistant,
    Toggle,
}

/// Spawns a background X11 listener for global hotkeys (`Super+I` for Assistant,
/// `Super+Shift+I` to toggle the island). Fails silently if another client grabbed them.
pub fn spawn_hotkey_listener() -> mpsc::Receiver<Hotkey> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((conn, screen_num)) = x11rb::connect(None) else {
            return;
        };
        let root = conn.setup().roots[screen_num].root;
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let Some(mapping) = conn
            .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return;
        };
        let syms_per_kc = mapping.keysyms_per_keycode as usize;
        let mut kc_i: Option<u8> = None;
        for (idx, chunk) in mapping.keysyms.chunks(syms_per_kc).enumerate() {
            if chunk.first().copied() == Some(0x0069) || chunk.first().copied() == Some(0x0049) {
                kc_i = Some(min_kc + idx as u8);
                break;
            }
        }
        let Some(kc_i) = kc_i else {
            return;
        };

        let lock_masks = [
            0u16,
            u16::from(ModMask::LOCK),
            u16::from(ModMask::M2),
            u16::from(ModMask::LOCK | ModMask::M2),
        ];
        for lock in lock_masks {
            let _ = conn.grab_key(
                false,
                root,
                (u16::from(ModMask::M4) | lock).into(),
                kc_i,
                x11rb::protocol::xproto::GrabMode::ASYNC,
                x11rb::protocol::xproto::GrabMode::ASYNC,
            );
            let _ = conn.grab_key(
                false,
                root,
                (u16::from(ModMask::M4 | ModMask::SHIFT) | lock).into(),
                kc_i,
                x11rb::protocol::xproto::GrabMode::ASYNC,
                x11rb::protocol::xproto::GrabMode::ASYNC,
            );
        }
        let _ = conn.flush();

        loop {
            match conn.wait_for_event() {
                Ok(x11rb::protocol::Event::KeyPress(ev)) => {
                    if ev.detail == kc_i {
                        let hk = if ev.state.contains(ModMask::SHIFT) {
                            Hotkey::Toggle
                        } else {
                            Hotkey::Assistant
                        };
                        if tx.send(hk).is_err() {
                            break;
                        }
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });
    rx
}

fn sync_gdk(window: &gtk::Window) {
    WidgetExt::display(window).sync();
}

fn xid(window: &gtk::Window) -> Result<Window, Error> {
    let surface = window
        .surface()
        .ok_or("the window has no surface")?
        .downcast::<gdk4_x11::X11Surface>()
        .map_err(|_| "the window is not an X11 window")?;
    Ok(Window::try_from(surface.xid())?)
}
