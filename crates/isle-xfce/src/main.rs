// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

mod dbus;
mod island;
mod settings;
mod shape;
mod spring;
mod state;
mod x11;

use std::cell::RefCell;
use std::env;
use std::rc::Rc;

use gtk::{gdk, gio, glib, prelude::*};
use gtk4 as gtk;
use log::{error, info};

use crate::island::IslandApp;

const APP_ID: &str = "io.github.zickrian.isle.Island";

fn main() -> glib::ExitCode {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--version" | "-V") => {
            println!("isle-xfce {}", env!("CARGO_PKG_VERSION"));
            return glib::ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            println!(
                "isle-xfce: Dynamic Island for XFCE (Debian 13 / X11)\n\n\
                 Usage: isle-xfce [--version | --help]"
            );
            return glib::ExitCode::SUCCESS;
        }
        _ => {}
    }

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // Force X11 backend and Cairo renderer for crisp, low-memory transparency on xfwm4.
    // SAFETY: called before GTK initializes and before any other thread exists.
    unsafe { env::set_var("GDK_BACKEND", "x11") };
    if env::var_os("GSK_RENDERER").is_none() {
        // SAFETY: as above.
        unsafe { env::set_var("GSK_RENDERER", "cairo") };
    }

    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let instance: Rc<RefCell<Option<Rc<IslandApp>>>> = Rc::new(RefCell::new(None));
    let inst_startup = instance.clone();

    app.connect_startup(move |app| {
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_xft_dpi(96 * 1024);
        }
        load_css();

        let connection = match gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>) {
            Ok(c) => c,
            Err(err) => {
                error!("could not connect to D-Bus session bus: {err}");
                app.quit();
                return;
            }
        };

        // Own io.github.zickrian.isle.Island so isled's caller check authenticates us
        // and only one island runs per session.
        let app_for_lost = app.clone();
        gio::bus_own_name_on_connection(
            &connection,
            APP_ID,
            gio::BusNameOwnerFlags::DO_NOT_QUEUE,
            |_, name| {
                info!("isle-xfce owns {name}");
            },
            move |_, name| {
                info!("{name} is already owned; another Isle instance is running");
                app_for_lost.quit();
            },
        );

        let island = IslandApp::start(app, connection);
        *inst_startup.borrow_mut() = Some(island);
        std::mem::forget(app.hold());
    });

    app.connect_activate(|_| {});
    app.run_with_args::<String>(&[])
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
    }
}
