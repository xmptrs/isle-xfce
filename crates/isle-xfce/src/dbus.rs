// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use log::{debug, warn};

const BUS_NAME: &str = "io.github.zickrian.isle.Daemon";
const OBJECT_PATH: &str = "/io/github/zickrian/isle/Daemon";

pub const IFACE_MEDIA: &str = "io.github.zickrian.isle.Media1";
pub const IFACE_POMODORO: &str = "io.github.zickrian.isle.Pomodoro1";
pub const IFACE_TODO: &str = "io.github.zickrian.isle.Todo1";
pub const IFACE_CALENDAR: &str = "io.github.zickrian.isle.Calendar1";
pub const IFACE_CLIPBOARD: &str = "io.github.zickrian.isle.Clipboard1";
pub const IFACE_SHELF: &str = "io.github.zickrian.isle.Shelf1";
pub const IFACE_SYSTEM: &str = "io.github.zickrian.isle.System1";
pub const IFACE_USAGE: &str = "io.github.zickrian.isle.Usage1";
pub const IFACE_AGENTS: &str = "io.github.zickrian.isle.Agents1";
pub const IFACE_ASSISTANT: &str = "io.github.zickrian.isle.Assistant1";
pub const IFACE_APP_USAGE: &str = "io.github.zickrian.isle.AppUsage1";

/// Holds all D-Bus proxies to `isled` on the GLib session bus.
#[derive(Clone)]
pub struct DaemonClient {
    inner: Rc<Inner>,
}

struct Inner {
    connection: gio::DBusConnection,
    media: RefCell<Option<gio::DBusProxy>>,
    pomodoro: RefCell<Option<gio::DBusProxy>>,
    todo: RefCell<Option<gio::DBusProxy>>,
    calendar: RefCell<Option<gio::DBusProxy>>,
    clipboard: RefCell<Option<gio::DBusProxy>>,
    shelf: RefCell<Option<gio::DBusProxy>>,
    system: RefCell<Option<gio::DBusProxy>>,
    usage: RefCell<Option<gio::DBusProxy>>,
    agents: RefCell<Option<gio::DBusProxy>>,
    assistant: RefCell<Option<gio::DBusProxy>>,
    app_usage: RefCell<Option<gio::DBusProxy>>,
}

impl DaemonClient {
    pub fn connect(
        connection: gio::DBusConnection,
        on_prop: Rc<dyn Fn(&str, &str, &str)>,
        on_signal: Rc<dyn Fn(&str, &str, &glib::Variant)>,
        on_ready: Rc<dyn Fn(bool)>,
    ) -> Self {
        let client = Self {
            inner: Rc::new(Inner {
                connection: connection.clone(),
                media: RefCell::new(None),
                pomodoro: RefCell::new(None),
                todo: RefCell::new(None),
                calendar: RefCell::new(None),
                clipboard: RefCell::new(None),
                shelf: RefCell::new(None),
                system: RefCell::new(None),
                usage: RefCell::new(None),
                agents: RefCell::new(None),
                assistant: RefCell::new(None),
                app_usage: RefCell::new(None),
            }),
        };

        client.bind_all(&on_prop, &on_signal, &on_ready);

        // Watch for isled appearing/disappearing on the session bus.
        let c = client.clone();
        let op = on_prop.clone();
        let os = on_signal.clone();
        let or = on_ready.clone();
        gio::bus_watch_name_on_connection(
            &connection,
            BUS_NAME,
            gio::BusNameWatcherFlags::AUTO_START,
            move |_, _, _| {
                debug!("isled appeared on D-Bus");
                c.bind_all(&op, &os, &or);
            },
            {
                let or = on_ready.clone();
                move |_, _| {
                    debug!("isled vanished from D-Bus");
                    or(false);
                }
            },
        );

        client
    }

    fn bind_all(
        &self,
        on_prop: &Rc<dyn Fn(&str, &str, &str)>,
        on_signal: &Rc<dyn Fn(&str, &str, &glib::Variant)>,
        on_ready: &Rc<dyn Fn(bool)>,
    ) {
        let specs: [(&str, &RefCell<Option<gio::DBusProxy>>); 11] = [
            (IFACE_MEDIA, &self.inner.media),
            (IFACE_POMODORO, &self.inner.pomodoro),
            (IFACE_TODO, &self.inner.todo),
            (IFACE_CALENDAR, &self.inner.calendar),
            (IFACE_CLIPBOARD, &self.inner.clipboard),
            (IFACE_SHELF, &self.inner.shelf),
            (IFACE_SYSTEM, &self.inner.system),
            (IFACE_USAGE, &self.inner.usage),
            (IFACE_AGENTS, &self.inner.agents),
            (IFACE_ASSISTANT, &self.inner.assistant),
            (IFACE_APP_USAGE, &self.inner.app_usage),
        ];

        let mut ok_count = 0;
        for (iface, slot) in specs {
            match gio::DBusProxy::new_sync(
                &self.inner.connection,
                gio::DBusProxyFlags::NONE,
                None::<&gio::DBusInterfaceInfo>,
                Some(BUS_NAME),
                OBJECT_PATH,
                iface,
                None::<&gio::Cancellable>,
            ) {
                Ok(proxy) => {
                    for name in proxy.cached_property_names() {
                        if let Some(val) = proxy.cached_property(&name)
                            && let Some(s) = val.str()
                        {
                            on_prop(iface, &name, s);
                        }
                    }

                    let op = on_prop.clone();
                    let iface_name = iface.to_owned();
                    proxy.connect_local("g-properties-changed", false, move |values| {
                        if let Some(changed) = values.get(1).and_then(|v| v.get::<glib::Variant>().ok())
                        {
                            let n = changed.n_children();
                            for i in 0..n {
                                let entry = changed.child_value(i);
                                let key = entry.child_value(0);
                                let val = entry.child_value(1).child_value(0);
                                if let (Some(k), Some(v)) = (key.str(), val.str()) {
                                    op(&iface_name, k, v);
                                }
                            }
                        }
                        None
                    });

                    let os = on_signal.clone();
                    let iface_sig = iface.to_owned();
                    proxy.connect_local("g-signal", false, move |values| {
                        let sig = values
                            .get(2)
                            .and_then(|v| v.get::<String>().ok())
                            .unwrap_or_default();
                        let params = values
                            .get(3)
                            .and_then(|v| v.get::<glib::Variant>().ok())
                            .unwrap_or_else(|| ().to_variant());
                        os(&iface_sig, &sig, &params);
                        None
                    });

                    *slot.borrow_mut() = Some(proxy);
                    ok_count += 1;
                }
                Err(err) => {
                    warn!("could not bind {iface}: {err}");
                }
            }
        }
        on_ready(ok_count > 0);
    }

    fn call_async(&self, slot: &RefCell<Option<gio::DBusProxy>>, method: &str, params: Option<&glib::Variant>) {
        let proxy = slot.borrow().clone();
        let Some(proxy) = proxy else {
            return;
        };
        let method_name = method.to_owned();
        proxy.call(
            method,
            params,
            gio::DBusCallFlags::NONE,
            5000,
            None::<&gio::Cancellable>,
            move |res| {
                if let Err(err) = res {
                    debug!("D-Bus {method_name} failed: {err}");
                }
            },
        );
    }

    // --- Media1 ---
    pub fn media_play_pause(&self) {
        self.call_async(&self.inner.media, "PlayPause", None);
    }
    pub fn media_next(&self) {
        self.call_async(&self.inner.media, "Next", None);
    }
    pub fn media_previous(&self) {
        self.call_async(&self.inner.media, "Previous", None);
    }
    pub fn media_raise(&self) {
        self.call_async(&self.inner.media, "Raise", None);
    }
    pub fn media_set_position(&self, pos_us: i64) {
        self.call_async(&self.inner.media, "SetPosition", Some(&(pos_us,).to_variant()));
    }
    pub fn media_set_lyrics(&self, enabled: bool) {
        self.call_async(&self.inner.media, "SetLyrics", Some(&(enabled,).to_variant()));
    }
    pub fn media_set_watching(&self, watching: bool) {
        self.call_async(&self.inner.media, "SetWatching", Some(&(watching,).to_variant()));
    }

    // --- Pomodoro1 ---
    pub fn pomodoro_start(&self) {
        self.call_async(&self.inner.pomodoro, "Start", None);
    }
    pub fn pomodoro_pause(&self) {
        self.call_async(&self.inner.pomodoro, "Pause", None);
    }
    pub fn pomodoro_stop(&self) {
        self.call_async(&self.inner.pomodoro, "Stop", None);
    }
    pub fn pomodoro_skip(&self) {
        self.call_async(&self.inner.pomodoro, "Skip", None);
    }

    // --- Todo1 ---
    pub fn todo_add(&self, text: &str) {
        self.call_async(&self.inner.todo, "Add", Some(&(text,).to_variant()));
    }
    pub fn todo_set_done(&self, id: u64, done: bool) {
        self.call_async(&self.inner.todo, "SetDone", Some(&(id, done).to_variant()));
    }
    pub fn todo_remove(&self, id: u64) {
        self.call_async(&self.inner.todo, "Remove", Some(&(id,).to_variant()));
    }
    pub fn todo_clear_done(&self) {
        self.call_async(&self.inner.todo, "ClearDone", None);
    }

    // --- Calendar1 ---
    pub fn calendar_add(&self, date: &str, text: &str) {
        self.call_async(&self.inner.calendar, "Add", Some(&(date, text).to_variant()));
    }
    pub fn calendar_remove(&self, id: u64) {
        self.call_async(&self.inner.calendar, "Remove", Some(&(id,).to_variant()));
    }

    // --- Clipboard1 ---
    pub fn clipboard_add_text(&self, text: &str) {
        self.call_async(&self.inner.clipboard, "AddText", Some(&(text,).to_variant()));
    }
    pub fn clipboard_get_text(&self, id: u64, on_text: impl FnOnce(String) + 'static) {
        let proxy = self.inner.clipboard.borrow().clone();
        let Some(proxy) = proxy else {
            return;
        };
        proxy.call(
            "GetText",
            Some(&(id,).to_variant()),
            gio::DBusCallFlags::NONE,
            3000,
            None::<&gio::Cancellable>,
            move |res| {
                if let Ok(variant) = res
                    && let Some(text) = variant.child_value(0).str()
                {
                    on_text(text.to_owned());
                }
            },
        );
    }
    pub fn clipboard_pin(&self, id: u64, pinned: bool) {
        self.call_async(&self.inner.clipboard, "Pin", Some(&(id, pinned).to_variant()));
    }
    pub fn clipboard_remove(&self, id: u64) {
        self.call_async(&self.inner.clipboard, "Remove", Some(&(id,).to_variant()));
    }
    pub fn clipboard_clear(&self) {
        self.call_async(&self.inner.clipboard, "Clear", None);
    }

    // --- Shelf1 ---
    pub fn shelf_add_files(&self, uris: &[String]) {
        self.call_async(&self.inner.shelf, "AddFiles", Some(&(uris,).to_variant()));
    }
    pub fn shelf_remove(&self, uri: &str) {
        self.call_async(&self.inner.shelf, "Remove", Some(&(uri,).to_variant()));
    }
    pub fn shelf_clear(&self) {
        self.call_async(&self.inner.shelf, "Clear", None);
    }

    // --- Assistant1 ---
    pub fn assistant_send_text(&self, text: &str) {
        self.call_async(
            &self.inner.assistant,
            "SendText",
            Some(&(text,).to_variant()),
        );
    }
    pub fn assistant_clear_chat(&self) {
        self.call_async(&self.inner.assistant, "ClearChat", None);
    }
    pub fn assistant_run_action(&self, id: &str) {
        self.call_async(
            &self.inner.assistant,
            "RunAction",
            Some(&(id,).to_variant()),
        );
    }
    pub fn assistant_deny_action(&self, id: &str) {
        self.call_async(
            &self.inner.assistant,
            "DenyAction",
            Some(&(id,).to_variant()),
        );
    }

    // --- Agents1 ---
    pub fn agents_set_present(&self, present: bool) {
        self.call_async(
            &self.inner.agents,
            "SetPresent",
            Some(&(present,).to_variant()),
        );
    }

    // --- Usage1 ---
    pub fn usage_set_watching(&self, watching: bool) {
        self.call_async(
            &self.inner.usage,
            "SetWatching",
            Some(&(watching,).to_variant()),
        );
    }

    // --- AppUsage1 ---
    pub fn app_usage_report(&self, id: &str, name: &str, start_ms: i64, ms: i64) {
        let stretches = vec![(id, name, start_ms, ms)];
        self.call_async(
            &self.inner.app_usage,
            "Report",
            Some(&(stretches,).to_variant()),
        );
    }
}
