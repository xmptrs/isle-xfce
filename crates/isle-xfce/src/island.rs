// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::{Cell, RefCell};
use std::fs;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use jiff::ZonedDateTime as Zoned;
use log::warn;

use crate::dbus::{
    DaemonClient, IFACE_ASSISTANT, IFACE_CALENDAR, IFACE_CLIPBOARD, IFACE_MEDIA, IFACE_POMODORO,
    IFACE_SHELF, IFACE_SYSTEM, IFACE_TODO, IFACE_USAGE,
};
use crate::settings::{Look, Settings, Shape};
use crate::shape::Outline;
use crate::spring::{self, Spring};
use crate::state::{
    Alert, AssistantState, CalendarEvent, ClipboardItem, IslandData, IslandMode, Lyrics,
    NowPlaying, Page, PomodoroState, ShelfItem, SystemEvent, SystemState, TodoItem,
};
use crate::x11;

const WINDOW_W: i32 = 660;
const WINDOW_H: i32 = 340;

const CLOSED_NOTCH_W: f64 = 164.0;
const CLOSED_NOTCH_H: f64 = 30.0;
const CLOSED_PILL_W: f64 = 152.0;
const CLOSED_PILL_H: f64 = 28.0;
const PILL_CLOSED_GAP: f64 = 4.0;
const PILL_OPEN_GAP: f64 = 8.0;

const ALERT_W: f64 = 360.0;
const ALERT_H: f64 = 54.0;

const OPEN_W: f64 = 600.0;
const OPEN_H: f64 = 236.0;

pub struct IslandApp {
    window: gtk::Window,
    drawing: gtk::DrawingArea,
    panel: gtk::Box,
    stack: gtk::Stack,
    tab_buttons: RefCell<Vec<(Page, gtk::Button)>>,
    settings: RefCell<Settings>,
    data: RefCell<IslandData>,
    dbus: DaemonClient,

    mode: Cell<IslandMode>,
    page: Cell<Page>,
    hovered: Cell<bool>,
    hover_timer: RefCell<Option<glib::SourceId>>,
    leave_timer: RefCell<Option<glib::SourceId>>,

    // Animated springs
    width: Cell<Spring>,
    height: Cell<Spring>,
    radius: Cell<Spring>,
    shoulder: Cell<Spring>,
    gap: Cell<Spring>,
    last_frame_us: Cell<Option<i64>>,
    last_input_rect: Cell<(i32, i32, i32, i32)>,

    // UI refresh hooks
    home_widgets: RefCell<Option<HomeWidgets>>,
    music_widgets: RefCell<Option<MusicWidgets>>,
    timer_widgets: RefCell<Option<TimerWidgets>>,
    calendar_widgets: RefCell<Option<CalendarWidgets>>,
    shelf_widgets: RefCell<Option<ShelfWidgets>>,
    system_widgets: RefCell<Option<SystemWidgets>>,
    assistant_widgets: RefCell<Option<AssistantWidgets>>,

    last_clipboard: RefCell<String>,
}

struct HomeWidgets {
    clock: gtk::Label,
    date: gtk::Label,
    media_label: gtk::Label,
    media_btn: gtk::Button,
    timer_label: gtk::Label,
    sys_label: gtk::Label,
}

struct MusicWidgets {
    art: gtk::Picture,
    title: gtk::Label,
    artist: gtk::Label,
    play_btn: gtk::Button,
    seek: gtk::Scale,
    time_label: gtk::Label,
    lyrics_label: gtk::Label,
    seeking: Cell<bool>,
}

struct TimerWidgets {
    phase: gtk::Label,
    remaining: gtk::Label,
    progress: gtk::ProgressBar,
    start_btn: gtk::Button,
    sessions: gtk::Label,
}

struct CalendarWidgets {
    events_box: gtk::Box,
    todos_box: gtk::Box,
}

struct ShelfWidgets {
    shelf_box: gtk::Box,
    clips_box: gtk::Box,
}

struct SystemWidgets {
    cpu_bar: gtk::ProgressBar,
    cpu_label: gtk::Label,
    mem_bar: gtk::ProgressBar,
    mem_label: gtk::Label,
    net_label: gtk::Label,
    bat_label: gtk::Label,
    bt_label: gtk::Label,
    usage_label: gtk::Label,
}

struct AssistantWidgets {
    stage_label: gtk::Label,
    reply_label: gtk::Label,
    cmd_box: gtk::Box,
    cmd_title: gtk::Label,
    cmd_text: gtk::Label,
    run_btn: gtk::Button,
    deny_btn: gtk::Button,
    pending_id: Rc<RefCell<Option<String>>>,
}

impl IslandApp {
    pub fn start(app: &gtk::Application, connection: gio::DBusConnection) -> Rc<Self> {
        let settings = Settings::load();
        let cfg = spring::gentle(settings.pace);
        let (w, h, rad, sh, g) = closed_targets(&settings, &IslandData::default());

        let window = gtk::Window::builder()
            .application(app)
            .title("Isle")
            .decorated(false)
            .resizable(false)
            .default_width(WINDOW_W)
            .default_height(WINDOW_H)
            .css_classes(["isle-xfce"])
            .build();

        let drawing = gtk::DrawingArea::builder()
            .content_width(WINDOW_W)
            .content_height(WINDOW_H)
            .build();

        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["isle-panel"])
            .visible(false)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Start)
            .width_request(OPEN_W as i32 - 20)
            .height_request(OPEN_H as i32 - 12)
            .build();

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(140)
            .vexpand(true)
            .hexpand(true)
            .build();

        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&drawing));
        overlay.add_overlay(&panel);
        window.set_child(Some(&overlay));

        let data_holder: Rc<RefCell<Option<Rc<Self>>>> = Rc::new(RefCell::new(None));

        let dh1 = data_holder.clone();
        let on_prop: Rc<dyn Fn(&str, &str, &str)> = Rc::new(move |iface, prop, val| {
            if let Some(this) = dh1.borrow().as_ref() {
                this.on_dbus_property(iface, prop, val);
            }
        });

        let dh2 = data_holder.clone();
        let on_signal: Rc<dyn Fn(&str, &str, &glib::Variant)> = Rc::new(move |iface, sig, params| {
            if let Some(this) = dh2.borrow().as_ref() {
                this.on_dbus_signal(iface, sig, params);
            }
        });

        let dh3 = data_holder.clone();
        let on_ready: Rc<dyn Fn(bool)> = Rc::new(move |ready| {
            if let Some(this) = dh3.borrow().as_ref() {
                this.data.borrow_mut().daemon_connected = ready;
                if ready {
                    let lyrics = this.settings.borrow().lyrics_enabled;
                    this.dbus.media_set_lyrics(lyrics);
                    this.dbus.agents_set_present(true);
                }
                this.refresh_all();
            }
        });

        let dbus = DaemonClient::connect(connection, on_prop, on_signal, on_ready);

        let this = Rc::new(Self {
            window: window.clone(),
            drawing: drawing.clone(),
            panel,
            stack,
            tab_buttons: RefCell::new(Vec::new()),
            settings: RefCell::new(settings),
            data: RefCell::new(IslandData::default()),
            dbus,
            mode: Cell::new(IslandMode::Closed),
            page: Cell::new(Page::Home),
            hovered: Cell::new(false),
            hover_timer: RefCell::new(None),
            leave_timer: RefCell::new(None),
            width: Cell::new(Spring::new(w, cfg)),
            height: Cell::new(Spring::new(h, cfg)),
            radius: Cell::new(Spring::new(rad, cfg)),
            shoulder: Cell::new(Spring::new(sh, cfg)),
            gap: Cell::new(Spring::new(g, cfg)),
            last_frame_us: Cell::new(None),
            last_input_rect: Cell::new((0, 0, 0, 0)),
            home_widgets: RefCell::new(None),
            music_widgets: RefCell::new(None),
            timer_widgets: RefCell::new(None),
            calendar_widgets: RefCell::new(None),
            shelf_widgets: RefCell::new(None),
            system_widgets: RefCell::new(None),
            assistant_widgets: RefCell::new(None),
            last_clipboard: RefCell::new(String::new()),
        });

        *data_holder.borrow_mut() = Some(this.clone());

        this.build_panel();
        this.setup_window_events();
        this.setup_drawing();
        this.setup_watchers();

        window.present();
        this.position_on_monitor();
        this.update_input_shape();
        this
    }

    fn build_panel(self: &Rc<Self>) {
        // Tab bar
        let tabs = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .halign(gtk::Align::Center)
            .css_classes(["isle-tabs"])
            .build();

        let mut btns = Vec::new();
        for p in Page::ALL {
            let btn = gtk::Button::builder()
                .label(p.label())
                .css_classes(if p == Page::Home {
                    vec!["isle-tab", "active"]
                } else {
                    vec!["isle-tab"]
                })
                .build();
            let this = self.clone();
            btn.connect_clicked(move |_| this.set_page(p));
            tabs.append(&btn);
            btns.push((p, btn));
        }
        *self.tab_buttons.borrow_mut() = btns;

        // Scroll wheel on tab bar cycles pages
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let this = self.clone();
        scroll.connect_scroll(move |_, _, dy| {
            let idx = Page::ALL
                .iter()
                .position(|&p| p == this.page.get())
                .unwrap_or(0);
            let next = if dy > 0.0 {
                (idx + 1) % Page::ALL.len()
            } else {
                (idx + Page::ALL.len() - 1) % Page::ALL.len()
            };
            this.set_page(Page::ALL[next]);
            glib::Propagation::Stop
        });
        tabs.add_controller(scroll);

        self.panel.append(&tabs);
        self.panel.append(&self.stack);

        self.stack.add_named(&self.build_home_page(), Some("home"));
        self.stack.add_named(&self.build_music_page(), Some("music"));
        self.stack.add_named(&self.build_timer_page(), Some("timer"));
        self.stack
            .add_named(&self.build_calendar_page(), Some("calendar"));
        self.stack.add_named(&self.build_shelf_page(), Some("shelf"));
        self.stack
            .add_named(&self.build_system_page(), Some("system"));
        self.stack
            .add_named(&self.build_assistant_page(), Some("assistant"));
        self.stack
            .add_named(&self.build_settings_page(), Some("settings"));
        self.stack.set_visible_child_name("home");
    }

    fn build_home_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(8)
            .build();

        // Left: Clock & Date
        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .spacing(4)
            .build();
        let clock = gtk::Label::builder()
            .label("00:00")
            .halign(gtk::Align::Start)
            .css_classes(["isle-clock-big"])
            .build();
        let date = gtk::Label::builder()
            .label("")
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let sys_label = gtk::Label::builder()
            .label("Connecting to isled...")
            .halign(gtk::Align::Start)
            .css_classes(["isle-dim"])
            .build();
        left.append(&clock);
        left.append(&date);
        left.append(&sys_label);

        // Right: Quick cards
        let right = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .width_request(310)
            .valign(gtk::Align::Center)
            .build();

        let media_card = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["isle-card"])
            .build();
        let media_label = gtk::Label::builder()
            .label("Nothing playing")
            .hexpand(true)
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["isle-subtitle"])
            .build();
        let media_btn = gtk::Button::builder()
            .label("Play")
            .css_classes(["isle-btn"])
            .build();
        let this = self.clone();
        media_btn.connect_clicked(move |_| this.dbus.media_play_pause());
        media_card.append(&media_label);
        media_card.append(&media_btn);

        let timer_card = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["isle-card"])
            .build();
        let timer_label = gtk::Label::builder()
            .label("Focus timer idle")
            .hexpand(true)
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let timer_open = gtk::Button::builder()
            .label("Open")
            .css_classes(["isle-btn"])
            .build();
        let this = self.clone();
        timer_open.connect_clicked(move |_| this.set_page(Page::Timer));
        timer_card.append(&timer_label);
        timer_card.append(&timer_open);

        right.append(&media_card);
        right.append(&timer_card);

        root.append(&left);
        root.append(&right);

        *self.home_widgets.borrow_mut() = Some(HomeWidgets {
            clock,
            date,
            media_label,
            media_btn,
            timer_label,
            sys_label,
        });
        root.upcast()
    }

    fn build_music_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(8)
            .build();

        let art = gtk::Picture::builder()
            .width_request(96)
            .height_request(96)
            .can_shrink(true)
            .content_fit(gtk::ContentFit::Cover)
            .css_classes(["isle-card"])
            .build();

        let info = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();

        let title = gtk::Label::builder()
            .label("No active player")
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["isle-title"])
            .build();
        let artist = gtk::Label::builder()
            .label("Play music in any MPRIS app")
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["isle-subtitle"])
            .build();
        let lyrics_label = gtk::Label::builder()
            .label("")
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["isle-dim"])
            .build();

        let seek = gtk::Scale::builder()
            .orientation(gtk::Orientation::Horizontal)
            .adjustment(&gtk::Adjustment::new(0.0, 0.0, 100.0, 1.0, 5.0, 0.0))
            .draw_value(false)
            .css_classes(["isle-seek"])
            .build();

        let controls = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .build();
        let prev_btn = gtk::Button::builder()
            .label("⏮")
            .css_classes(["isle-icon-btn"])
            .build();
        let play_btn = gtk::Button::builder()
            .label("▶")
            .css_classes(["isle-icon-btn"])
            .build();
        let next_btn = gtk::Button::builder()
            .label("⏭")
            .css_classes(["isle-icon-btn"])
            .build();
        let time_label = gtk::Label::builder()
            .label("0:00 / 0:00")
            .hexpand(true)
            .halign(gtk::Align::End)
            .css_classes(["isle-dim"])
            .build();

        let this = self.clone();
        prev_btn.connect_clicked(move |_| this.dbus.media_previous());
        let this = self.clone();
        play_btn.connect_clicked(move |_| this.dbus.media_play_pause());
        let this = self.clone();
        next_btn.connect_clicked(move |_| this.dbus.media_next());

        let this = self.clone();
        seek.connect_change_value(move |_, _, val| {
            let length_us = this.data.borrow().media.length_us;
            if length_us > 0 {
                let target = ((val / 100.0).clamp(0.0, 1.0) * length_us as f64) as i64;
                this.dbus.media_set_position(target);
            }
            glib::Propagation::Proceed
        });

        controls.append(&prev_btn);
        controls.append(&play_btn);
        controls.append(&next_btn);
        controls.append(&time_label);

        info.append(&title);
        info.append(&artist);
        info.append(&lyrics_label);
        info.append(&seek);
        info.append(&controls);

        root.append(&art);
        root.append(&info);

        *self.music_widgets.borrow_mut() = Some(MusicWidgets {
            art,
            title,
            artist,
            play_btn,
            seek,
            time_label,
            lyrics_label,
            seeking: Cell::new(false),
        });
        root.upcast()
    }

    fn build_timer_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_start(12)
            .margin_end(12)
            .margin_top(10)
            .margin_bottom(10)
            .valign(gtk::Align::Center)
            .build();

        let top = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .build();
        let phase = gtk::Label::builder()
            .label("Focus")
            .halign(gtk::Align::Start)
            .hexpand(true)
            .css_classes(["isle-title"])
            .build();
        let sessions = gtk::Label::builder()
            .label("0 sessions today")
            .halign(gtk::Align::End)
            .css_classes(["isle-dim"])
            .build();
        top.append(&phase);
        top.append(&sessions);

        let remaining = gtk::Label::builder()
            .label("25:00")
            .halign(gtk::Align::Center)
            .css_classes(["isle-clock-big"])
            .build();

        let progress = gtk::ProgressBar::builder()
            .fraction(0.0)
            .css_classes(["isle-bar"])
            .build();

        let btns = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk::Align::Center)
            .build();
        let start_btn = gtk::Button::builder()
            .label("Start")
            .css_classes(["isle-btn", "accent"])
            .build();
        let skip_btn = gtk::Button::builder()
            .label("Skip")
            .css_classes(["isle-btn"])
            .build();
        let stop_btn = gtk::Button::builder()
            .label("Stop")
            .css_classes(["isle-btn", "danger"])
            .build();

        let this = self.clone();
        start_btn.connect_clicked(move |_| {
            if this.data.borrow().pomodoro.running {
                this.dbus.pomodoro_pause();
            } else {
                this.dbus.pomodoro_start();
            }
        });
        let this = self.clone();
        skip_btn.connect_clicked(move |_| this.dbus.pomodoro_skip());
        let this = self.clone();
        stop_btn.connect_clicked(move |_| this.dbus.pomodoro_stop());

        btns.append(&start_btn);
        btns.append(&skip_btn);
        btns.append(&stop_btn);

        root.append(&top);
        root.append(&remaining);
        root.append(&progress);
        root.append(&btns);

        *self.timer_widgets.borrow_mut() = Some(TimerWidgets {
            phase,
            remaining,
            progress,
            start_btn,
            sessions,
        });
        root.upcast()
    }

    fn build_calendar_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(8)
            .build();

        // Left: Events
        let ev_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .build();
        let ev_entry = gtk::Entry::builder()
            .placeholder_text("Add event (e.g. Standup 9:30)")
            .css_classes(["isle-entry"])
            .build();
        let this = self.clone();
        ev_entry.connect_activate(move |entry| {
            let text = entry.text().trim().to_owned();
            if !text.is_empty() {
                let today = Zoned::now().date().to_string();
                this.dbus.calendar_add(&today, &text);
                entry.set_text("");
            }
        });
        let ev_scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
        let events_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        ev_scroll.set_child(Some(&events_box));
        ev_col.append(&ev_entry);
        ev_col.append(&ev_scroll);

        // Right: To-Dos
        let td_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .build();
        let td_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .build();
        let td_entry = gtk::Entry::builder()
            .placeholder_text("Add task...")
            .hexpand(true)
            .css_classes(["isle-entry"])
            .build();
        let clear_done = gtk::Button::builder()
            .label("Clear")
            .css_classes(["isle-btn"])
            .build();
        let this = self.clone();
        td_entry.connect_activate(move |entry| {
            let text = entry.text().trim().to_owned();
            if !text.is_empty() {
                this.dbus.todo_add(&text);
                entry.set_text("");
            }
        });
        let this = self.clone();
        clear_done.connect_clicked(move |_| this.dbus.todo_clear_done());
        td_row.append(&td_entry);
        td_row.append(&clear_done);

        let td_scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
        let todos_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        td_scroll.set_child(Some(&todos_box));
        td_col.append(&td_row);
        td_col.append(&td_scroll);

        root.append(&ev_col);
        root.append(&td_col);

        *self.calendar_widgets.borrow_mut() = Some(CalendarWidgets {
            events_box,
            todos_box,
        });
        root.upcast()
    }

    fn build_shelf_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(8)
            .build();

        // Left: File Shelf with native GTK4 Drag-and-Drop
        let shelf_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .css_classes(["isle-card"])
            .build();
        let shelf_hdr = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .build();
        let shelf_lbl = gtk::Label::builder()
            .label("File Shelf (Drop files here)")
            .hexpand(true)
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let shelf_clear = gtk::Button::builder()
            .label("Clear")
            .css_classes(["isle-btn"])
            .build();
        let this = self.clone();
        shelf_clear.connect_clicked(move |_| this.dbus.shelf_clear());
        shelf_hdr.append(&shelf_lbl);
        shelf_hdr.append(&shelf_clear);

        let shelf_scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
        let shelf_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        shelf_scroll.set_child(Some(&shelf_box));
        shelf_col.append(&shelf_hdr);
        shelf_col.append(&shelf_scroll);

        // DropTarget for files
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let this = self.clone();
        drop.connect_drop(move |_, value, _, _| {
            if let Ok(list) = value.get::<gdk::FileList>() {
                let uris: Vec<String> = list
                    .files()
                    .into_iter()
                    .map(|f| f.uri().to_string())
                    .collect();
                if !uris.is_empty() {
                    this.dbus.shelf_add_files(&uris);
                    return true;
                }
            }
            false
        });
        shelf_col.add_controller(drop);

        // Right: Clipboard History
        let clip_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .css_classes(["isle-card"])
            .build();
        let clip_hdr = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .build();
        let clip_lbl = gtk::Label::builder()
            .label("Clipboard")
            .hexpand(true)
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let clip_clear = gtk::Button::builder()
            .label("Clear")
            .css_classes(["isle-btn"])
            .build();
        let this = self.clone();
        clip_clear.connect_clicked(move |_| this.dbus.clipboard_clear());
        clip_hdr.append(&clip_lbl);
        clip_hdr.append(&clip_clear);

        let clip_scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
        let clips_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        clip_scroll.set_child(Some(&clips_box));
        clip_col.append(&clip_hdr);
        clip_col.append(&clip_scroll);

        root.append(&shelf_col);
        root.append(&clip_col);

        *self.shelf_widgets.borrow_mut() = Some(ShelfWidgets {
            shelf_box,
            clips_box,
        });
        root.upcast()
    }

    fn build_system_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(8)
            .build();

        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .css_classes(["isle-card"])
            .build();

        let cpu_label = gtk::Label::builder()
            .label("CPU: --%")
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let cpu_bar = gtk::ProgressBar::builder().css_classes(["isle-bar"]).build();
        let mem_label = gtk::Label::builder()
            .label("Memory: --")
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let mem_bar = gtk::ProgressBar::builder().css_classes(["isle-bar"]).build();
        let bat_label = gtk::Label::builder()
            .label("Battery: AC")
            .halign(gtk::Align::Start)
            .css_classes(["isle-dim"])
            .build();
        left.append(&cpu_label);
        left.append(&cpu_bar);
        left.append(&mem_label);
        left.append(&mem_bar);
        left.append(&bat_label);

        let right = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .css_classes(["isle-card"])
            .build();
        let net_label = gtk::Label::builder()
            .label("Network: --")
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let bt_label = gtk::Label::builder()
            .label("Bluetooth: --")
            .halign(gtk::Align::Start)
            .wrap(true)
            .css_classes(["isle-dim"])
            .build();
        let usage_label = gtk::Label::builder()
            .label("AI Usage: --")
            .halign(gtk::Align::Start)
            .wrap(true)
            .css_classes(["isle-dim"])
            .build();
        right.append(&net_label);
        right.append(&bt_label);
        right.append(&usage_label);

        root.append(&left);
        root.append(&right);

        *self.system_widgets.borrow_mut() = Some(SystemWidgets {
            cpu_bar,
            cpu_label,
            mem_bar,
            mem_label,
            net_label,
            bat_label,
            bt_label,
            usage_label,
        });
        root.upcast()
    }

    fn build_assistant_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(8)
            .build();

        let top = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .build();
        let entry = gtk::Entry::builder()
            .placeholder_text("Ask Isle assistant (Super+I)...")
            .hexpand(true)
            .css_classes(["isle-entry"])
            .build();
        let clear_btn = gtk::Button::builder()
            .label("New")
            .css_classes(["isle-btn"])
            .build();
        let this = self.clone();
        entry.connect_activate(move |e| {
            let text = e.text().trim().to_owned();
            if !text.is_empty() {
                this.dbus.assistant_send_text(&text);
                e.set_text("");
            }
        });
        let this = self.clone();
        clear_btn.connect_clicked(move |_| this.dbus.assistant_clear_chat());
        top.append(&entry);
        top.append(&clear_btn);

        let stage_label = gtk::Label::builder()
            .label("Ready")
            .halign(gtk::Align::Start)
            .css_classes(["isle-dim"])
            .build();

        let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
        let reply_label = gtk::Label::builder()
            .label("Type a request or question above.")
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .wrap(true)
            .selectable(true)
            .css_classes(["isle-subtitle"])
            .build();
        scroll.set_child(Some(&reply_label));

        let cmd_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["isle-card"])
            .visible(false)
            .build();
        let cmd_info = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        let cmd_title = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .css_classes(["isle-subtitle"])
            .build();
        let cmd_text = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["isle-dim"])
            .build();
        cmd_info.append(&cmd_title);
        cmd_info.append(&cmd_text);
        let run_btn = gtk::Button::builder()
            .label("Run")
            .css_classes(["isle-btn", "accent"])
            .build();
        let deny_btn = gtk::Button::builder()
            .label("Deny")
            .css_classes(["isle-btn", "danger"])
            .build();
        cmd_box.append(&cmd_info);
        cmd_box.append(&run_btn);
        cmd_box.append(&deny_btn);

        let pending_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let pid1 = pending_id.clone();
        let this = self.clone();
        run_btn.connect_clicked(move |_| {
            if let Some(id) = pid1.borrow().as_ref() {
                this.dbus.assistant_run_action(id);
            }
        });
        let pid2 = pending_id.clone();
        let this = self.clone();
        deny_btn.connect_clicked(move |_| {
            if let Some(id) = pid2.borrow().as_ref() {
                this.dbus.assistant_deny_action(id);
            }
        });

        root.append(&top);
        root.append(&stage_label);
        root.append(&scroll);
        root.append(&cmd_box);

        *self.assistant_widgets.borrow_mut() = Some(AssistantWidgets {
            stage_label,
            reply_label,
            cmd_box,
            cmd_title,
            cmd_text,
            run_btn,
            deny_btn,
            pending_id,
        });
        root.upcast()
    }

    fn build_settings_page(self: &Rc<Self>) -> gtk::Widget {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_start(10)
            .margin_end(10)
            .margin_top(8)
            .margin_bottom(8)
            .build();

        let row1 = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .build();
        let shape_btn = gtk::Button::builder()
            .label(match self.settings.borrow().shape {
                Shape::Notch => "Shape: Notch",
                Shape::Pill => "Shape: Pill",
            })
            .css_classes(["isle-btn"])
            .build();
        let look_btn = gtk::Button::builder()
            .label(match self.settings.borrow().look {
                Look::Black => "Look: Black",
                Look::Glass => "Look: Glass",
            })
            .css_classes(["isle-btn"])
            .build();
        let hover_btn = gtk::Button::builder()
            .label(if self.settings.borrow().hover_open {
                "Hover Open: On"
            } else {
                "Hover Open: Off"
            })
            .css_classes(["isle-btn"])
            .build();

        let this = self.clone();
        shape_btn.connect_clicked(move |btn| {
            let mut s = this.settings.borrow_mut();
            s.shape = match s.shape {
                Shape::Notch => Shape::Pill,
                Shape::Pill => Shape::Notch,
            };
            btn.set_label(match s.shape {
                Shape::Notch => "Shape: Notch",
                Shape::Pill => "Shape: Pill",
            });
            s.save();
            drop(s);
            this.sync_targets();
        });

        let this = self.clone();
        look_btn.connect_clicked(move |btn| {
            let mut s = this.settings.borrow_mut();
            s.look = match s.look {
                Look::Black => Look::Glass,
                Look::Glass => Look::Black,
            };
            btn.set_label(match s.look {
                Look::Black => "Look: Black",
                Look::Glass => "Look: Glass",
            });
            s.save();
            drop(s);
            this.drawing.queue_draw();
        });

        let this = self.clone();
        hover_btn.connect_clicked(move |btn| {
            let mut s = this.settings.borrow_mut();
            s.hover_open = !s.hover_open;
            btn.set_label(if s.hover_open {
                "Hover Open: On"
            } else {
                "Hover Open: Off"
            });
            s.save();
        });

        row1.append(&shape_btn);
        row1.append(&look_btn);
        row1.append(&hover_btn);

        let row2 = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .build();
        let clock_btn = gtk::Button::builder()
            .label(if self.settings.borrow().show_clock {
                "Closed Clock: On"
            } else {
                "Closed Clock: Off"
            })
            .css_classes(["isle-btn"])
            .build();
        let quit_btn = gtk::Button::builder()
            .label("Quit Isle")
            .css_classes(["isle-btn", "danger"])
            .build();

        let this = self.clone();
        clock_btn.connect_clicked(move |btn| {
            let mut s = this.settings.borrow_mut();
            s.show_clock = !s.show_clock;
            btn.set_label(if s.show_clock {
                "Closed Clock: On"
            } else {
                "Closed Clock: Off"
            });
            s.save();
            drop(s);
            this.drawing.queue_draw();
        });

        let app_window = self.window.clone();
        quit_btn.connect_clicked(move |_| {
            if let Some(app) = app_window.application() {
                app.quit();
            }
        });

        row2.append(&clock_btn);
        row2.append(&quit_btn);

        let info = gtk::Label::builder()
            .label("XFCE Dynamic Island (Debian 13) • Super+I: Assistant • Super+Shift+I: Toggle")
            .halign(gtk::Align::Start)
            .css_classes(["isle-dim"])
            .build();

        root.append(&row1);
        root.append(&row2);
        root.append(&info);
        root.upcast()
    }

    fn setup_window_events(self: &Rc<Self>) {
        self.window.connect_realize(move |win| {
            if let Err(err) = x11::configure_island_window(win) {
                warn!("could not configure X11 island window: {err}");
            }
        });

        // Hover to open / leave to close
        let motion = gtk::EventControllerMotion::new();
        let this = self.clone();
        motion.connect_enter(move |_, _, _| {
            this.hovered.set(true);
            if let Some(id) = this.leave_timer.borrow_mut().take() {
                id.remove();
            }
            if this.mode.get() != IslandMode::Open && this.settings.borrow().hover_open {
                let delay = u64::from(this.settings.borrow().hover_delay_ms);
                let this2 = this.clone();
                let src = glib::timeout_add_local_once(
                    std::time::Duration::from_millis(delay),
                    move || {
                        this2.hover_timer.borrow_mut().take();
                        if this2.hovered.get() {
                            this2.set_mode(IslandMode::Open);
                        }
                    },
                );
                if let Some(old) = this.hover_timer.borrow_mut().replace(src) {
                    old.remove();
                }
            }
        });

        let this = self.clone();
        motion.connect_leave(move |_| {
            this.hovered.set(false);
            if let Some(id) = this.hover_timer.borrow_mut().take() {
                id.remove();
            }
            if this.mode.get() == IslandMode::Open {
                let this2 = this.clone();
                let src = glib::timeout_add_local_once(
                    std::time::Duration::from_millis(320),
                    move || {
                        this2.leave_timer.borrow_mut().take();
                        if !this2.hovered.get() && !this2.entry_has_focus() {
                            this2.set_mode(IslandMode::Closed);
                        }
                    },
                );
                if let Some(old) = this.leave_timer.borrow_mut().replace(src) {
                    old.remove();
                }
            }
        });
        self.window.add_controller(motion);

        // Clicks on closed island
        let click = gtk::GestureClick::builder().button(0).build();
        let this = self.clone();
        click.connect_pressed(move |gesture, _, _, _| {
            let btn = gesture.current_button();
            match this.mode.get() {
                IslandMode::Closed | IslandMode::Alert => match btn {
                    1 => this.set_mode(IslandMode::Open),
                    2 => this.dbus.media_play_pause(),
                    3 => {
                        if this.mode.get() == IslandMode::Alert {
                            this.data.borrow_mut().alert = None;
                            this.set_mode(IslandMode::Closed);
                        } else {
                            this.dbus.media_raise();
                        }
                    }
                    _ => {}
                },
                IslandMode::Open => {}
            }
        });
        self.drawing.add_controller(click);

        // Escape closes open island
        let key = gtk::EventControllerKey::new();
        let this = self.clone();
        key.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape && this.mode.get() == IslandMode::Open {
                this.set_mode(IslandMode::Closed);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(key);
    }

    fn entry_has_focus(&self) -> bool {
        GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.is::<gtk::Entry>() || w.is::<gtk::Text>())
    }

    fn setup_drawing(self: &Rc<Self>) {
        let this = self.clone();
        self.drawing.set_draw_func(move |_, cr, width, _| {
            this.draw(cr, f64::from(width));
        });

        let this = self.clone();
        self.drawing.add_tick_callback(move |area, clock| {
            let now_us = clock.frame_time();
            let dt = this
                .last_frame_us
                .get()
                .map(|prev| (now_us - prev).max(0) as f64 / 1_000_000.0)
                .unwrap_or(1.0 / 60.0);
            this.last_frame_us.set(Some(now_us));

            let mut w = this.width.get();
            let mut h = this.height.get();
            let mut r = this.radius.get();
            let mut s = this.shoulder.get();
            let mut g = this.gap.get();

            let settled = w.step(dt) & h.step(dt) & r.step(dt) & s.step(dt) & g.step(dt);

            this.width.set(w);
            this.height.set(h);
            this.radius.set(r);
            this.shoulder.set(s);
            this.gap.set(g);

            if !settled {
                area.queue_draw();
                this.update_input_shape();
            } else {
                this.last_frame_us.set(None);
                this.update_input_shape();
            }
            glib::ControlFlow::Continue
        });
    }

    fn draw(&self, cr: &gtk::cairo::Context, canvas_w: f64) {
        let w = self.width.get().value;
        let h = self.height.get().value;
        let r = self.radius.get().value;
        let s = self.shoulder.get().value;
        let g = self.gap.get().value;

        let cx = canvas_w / 2.0;
        let left = cx - w / 2.0;
        let right = cx + w / 2.0;

        let is_pill = self.settings.borrow().shape == Shape::Pill;
        let outline = Outline {
            left,
            right,
            bottom: if is_pill { g + h } else { h },
            radius: r,
            shoulder: if is_pill { 0.0 } else { s },
            pill: is_pill.then_some((g, r)),
        };

        outline.trace(cr);

        let look = self.settings.borrow().look;
        match look {
            Look::Black => {
                cr.set_source_rgba(0.02, 0.02, 0.03, 0.98);
                let _ = cr.fill_preserve();
                if is_pill {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.12);
                    cr.set_line_width(1.0);
                    let _ = cr.stroke();
                } else {
                    cr.new_path();
                }
            }
            Look::Glass => {
                cr.set_source_rgba(0.08, 0.09, 0.11, 0.80);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            }
        }

        let top_y = if is_pill { g } else { 0.0 };
        match self.mode.get() {
            IslandMode::Closed => self.draw_closed_content(cr, left, top_y, w, h),
            IslandMode::Alert => self.draw_alert_content(cr, left, top_y, w, h),
            IslandMode::Open => {}
        }
    }

    fn draw_closed_content(&self, cr: &gtk::cairo::Context, left: f64, top: f64, w: f64, h: f64) {
        let data = self.data.borrow();
        let show_clock = self.settings.borrow().show_clock;
        let cy = top + h / 2.0;

        cr.select_font_face(
            "Inter",
            gtk::cairo::FontSlant::Normal,
            gtk::cairo::FontWeight::Bold,
        );
        cr.set_font_size(12.5);

        if show_clock {
            let time = Zoned::now().strftime("%H:%M").to_string();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
            cr.move_to(left + 16.0, cy + 4.5);
            let _ = cr.show_text(&time);
        }

        if data.media.is_active() {
            let bar_x = left + w - 28.0;
            let active = data.media.is_playing();
            for i in 0..3 {
                let bh = if active {
                    [7.0, 11.0, 8.0][i]
                } else {
                    4.0
                };
                cr.set_source_rgba(0.20, 0.78, 0.35, 0.95);
                cr.rectangle(bar_x + i as f64 * 5.0, cy - bh / 2.0, 3.0, bh);
                let _ = cr.fill();
            }
        } else if data.pomodoro.running {
            let mins = (data.pomodoro.remaining_ms / 60_000).max(0);
            let secs = ((data.pomodoro.remaining_ms % 60_000) / 1000).max(0);
            let txt = format!("{mins:02}:{secs:02}");
            cr.set_source_rgba(1.0, 0.62, 0.14, 0.95);
            cr.move_to(left + w - 48.0, cy + 4.5);
            let _ = cr.show_text(&txt);
        } else if let Some(bat) = &data.system.battery {
            let txt = format!("{:.0}%", bat.percent);
            if bat.charging {
                cr.set_source_rgba(0.20, 0.78, 0.35, 0.95);
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
            }
            cr.move_to(left + w - 42.0, cy + 4.5);
            let _ = cr.show_text(&txt);
        }
    }

    fn draw_alert_content(&self, cr: &gtk::cairo::Context, left: f64, top: f64, _w: f64, h: f64) {
        let data = self.data.borrow();
        let Some(alert) = &data.alert else {
            return;
        };
        let [r, g, b] = alert.accent;
        cr.set_source_rgba(r, g, b, 0.95);
        cr.arc(left + 24.0, top + h / 2.0, 6.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();

        cr.select_font_face(
            "Inter",
            gtk::cairo::FontSlant::Normal,
            gtk::cairo::FontWeight::Bold,
        );
        cr.set_font_size(13.0);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
        cr.move_to(left + 40.0, top + h / 2.0 - 3.0);
        let _ = cr.show_text(&truncate(&alert.title, 36));

        cr.select_font_face(
            "Inter",
            gtk::cairo::FontSlant::Normal,
            gtk::cairo::FontWeight::Normal,
        );
        cr.set_font_size(11.5);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.68);
        cr.move_to(left + 40.0, top + h / 2.0 + 13.0);
        let _ = cr.show_text(&truncate(&alert.subtitle, 42));
    }

    fn update_input_shape(&self) {
        let w = self.width.get().value.ceil() as i32;
        let h = self.height.get().value.ceil() as i32;
        let g = if self.settings.borrow().shape == Shape::Pill {
            self.gap.get().value.floor() as i32
        } else {
            0
        };
        let sh = if self.settings.borrow().shape == Shape::Notch {
            self.shoulder.get().value.ceil() as i32
        } else {
            0
        };
        let x = ((WINDOW_W - w) / 2 - sh).max(0);
        let rect = (x, g, (w + sh * 2).min(WINDOW_W), h);
        if rect != self.last_input_rect.get() {
            self.last_input_rect.set(rect);
            let _ = x11::set_input_rect(&self.window, rect.0, rect.1, rect.2, rect.3);
        }
    }

    fn position_on_monitor(&self) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let monitors = display.monitors();
        let idx = self
            .settings
            .borrow()
            .monitor_index
            .min(monitors.n_items().saturating_sub(1) as usize);
        if let Some(obj) = monitors.item(idx as u32)
            && let Ok(mon) = obj.downcast::<gdk::Monitor>()
        {
            let geom = mon.geometry();
            let x = geom.x() + (geom.width() - WINDOW_W) / 2;
            let y = geom.y();
            let _ = x11::place(&self.window, x, y, WINDOW_W, WINDOW_H);
        }
    }

    pub fn set_mode(&self, mode: IslandMode) {
        if self.mode.get() == mode {
            return;
        }
        self.mode.set(mode);
        let is_open = mode == IslandMode::Open;
        self.panel.set_visible(is_open);
        self.dbus.media_set_watching(is_open && self.page.get() == Page::Music);
        self.dbus.usage_set_watching(is_open && self.page.get() == Page::System);
        self.sync_targets();
        if is_open {
            self.refresh_all();
        }
    }

    pub fn set_page(&self, page: Page) {
        self.page.set(page);
        let name = match page {
            Page::Home => "home",
            Page::Music => "music",
            Page::Timer => "timer",
            Page::Calendar => "calendar",
            Page::Shelf => "shelf",
            Page::System => "system",
            Page::Assistant => "assistant",
            Page::Settings => "settings",
        };
        self.stack.set_visible_child_name(name);
        for (p, btn) in self.tab_buttons.borrow().iter() {
            if *p == page {
                btn.add_css_class("active");
            } else {
                btn.remove_css_class("active");
            }
        }
        let is_open = self.mode.get() == IslandMode::Open;
        self.dbus.media_set_watching(is_open && page == Page::Music);
        self.dbus.usage_set_watching(is_open && page == Page::System);
        self.refresh_all();
    }

    fn sync_targets(&self) {
        let settings = self.settings.borrow();
        let data = self.data.borrow();
        let cfg = spring::gentle(settings.pace);
        let (tw, th, trad, tsh, tgap) = match self.mode.get() {
            IslandMode::Closed => closed_targets(&settings, &data),
            IslandMode::Alert => (
                ALERT_W,
                ALERT_H,
                22.0,
                13.0,
                if settings.shape == Shape::Pill {
                    PILL_OPEN_GAP
                } else {
                    0.0
                },
            ),
            IslandMode::Open => (
                OPEN_W,
                OPEN_H,
                26.0,
                18.0,
                if settings.shape == Shape::Pill {
                    PILL_OPEN_GAP
                } else {
                    0.0
                },
            ),
        };

        let mut w = self.width.get();
        let mut h = self.height.get();
        let mut r = self.radius.get();
        let mut s = self.shoulder.get();
        let mut g = self.gap.get();

        for (spring, target) in [
            (&mut w, tw),
            (&mut h, th),
            (&mut r, trad),
            (&mut s, tsh),
            (&mut g, tgap),
        ] {
            spring.set_pace(cfg);
            spring.set_target(target);
        }

        self.width.set(w);
        self.height.set(h);
        self.radius.set(r);
        self.shoulder.set(s);
        self.gap.set(g);

        self.panel.set_margin_top(if settings.shape == Shape::Pill {
            PILL_OPEN_GAP as i32 + 4
        } else {
            4
        });
        self.drawing.queue_draw();
    }

    fn show_alert(&self, title: String, subtitle: String, accent: [f64; 3], duration_ms: i64) {
        let expires = glib::monotonic_time() / 1000 + duration_ms;
        self.data.borrow_mut().alert = Some(Alert {
            title,
            subtitle,
            accent,
            expires_at_ms: expires,
        });
        if self.mode.get() == IslandMode::Closed {
            self.set_mode(IslandMode::Alert);
        } else {
            self.drawing.queue_draw();
        }
    }

    fn on_dbus_property(&self, iface: &str, prop: &str, val: &str) {
        let mut data = self.data.borrow_mut();
        match (iface, prop) {
            (IFACE_MEDIA, "NowPlaying") => {
                if let Ok(np) = serde_json::from_str::<NowPlaying>(val) {
                    let prev_key = data.last_track_key.clone();
                    data.media = np;
                    let new_key = data.track_key();
                    let should_alert = data.media.is_playing()
                        && !data.media.title.is_empty()
                        && new_key != prev_key
                        && self.settings.borrow().alerts_media;
                    if !data.media.title.is_empty() {
                        data.last_track_key = new_key;
                    }
                    let title = data.media.title.clone();
                    let artist = data.media.artist.clone();
                    drop(data);
                    if should_alert {
                        self.show_alert(title, artist, [0.20, 0.78, 0.35], 3200);
                    }
                    self.sync_targets();
                    self.refresh_all();
                    return;
                }
            }
            (IFACE_MEDIA, "Lyrics") => {
                if let Ok(lrc) = serde_json::from_str::<Lyrics>(val) {
                    data.lyrics = lrc;
                }
            }
            (IFACE_POMODORO, "State") => {
                if let Ok(p) = serde_json::from_str::<PomodoroState>(val) {
                    data.pomodoro = p;
                }
            }
            (IFACE_TODO, "Items") => {
                if let Ok(items) = serde_json::from_str::<Vec<TodoItem>>(val) {
                    data.todos = items;
                }
            }
            (IFACE_CALENDAR, "Events") => {
                if let Ok(evs) = serde_json::from_str::<Vec<CalendarEvent>>(val) {
                    data.events = evs;
                }
            }
            (IFACE_CLIPBOARD, "Items") => {
                if let Ok(items) = serde_json::from_str::<Vec<ClipboardItem>>(val) {
                    data.clips = items;
                }
            }
            (IFACE_SHELF, "Items") => {
                if let Ok(items) = serde_json::from_str::<Vec<ShelfItem>>(val) {
                    data.shelf = items;
                }
            }
            (IFACE_SYSTEM, "State") => {
                if let Ok(sys) = serde_json::from_str::<SystemState>(val) {
                    data.system = sys;
                }
            }
            (IFACE_ASSISTANT, "State") => {
                if let Ok(ast) = serde_json::from_str::<AssistantState>(val) {
                    data.assistant = ast;
                }
            }
            (IFACE_USAGE, "State") => {
                data.usage_json = val.to_owned();
            }
            _ => {}
        }
        drop(data);
        self.sync_targets();
        self.refresh_all();
    }

    fn on_dbus_signal(&self, iface: &str, sig: &str, params: &glib::Variant) {
        if iface == IFACE_SYSTEM && sig == "Event" && self.settings.borrow().alerts_system {
            if let Some(json) = params.child_value(0).str()
                && let Ok(ev) = serde_json::from_str::<SystemEvent>(json)
            {
                match ev {
                    SystemEvent::Power { plugged, percent } => {
                        let title = if plugged { "Charging" } else { "On Battery" };
                        self.show_alert(
                            title.into(),
                            format!("{percent:.0}%"),
                            if plugged {
                                [0.20, 0.78, 0.35]
                            } else {
                                [1.0, 0.62, 0.14]
                            },
                            2800,
                        );
                    }
                    SystemEvent::BatteryLow { percent } => {
                        self.show_alert(
                            "Battery Low".into(),
                            format!("{percent:.0}% remaining"),
                            [1.0, 0.27, 0.23],
                            4000,
                        );
                    }
                    SystemEvent::BatteryFull => {
                        self.show_alert(
                            "Battery Full".into(),
                            "100% charged".into(),
                            [0.20, 0.78, 0.35],
                            3000,
                        );
                    }
                    SystemEvent::Network(net) => {
                        let title = if net.connected {
                            "Network Connected"
                        } else {
                            "Network Disconnected"
                        };
                        self.show_alert(title.into(), net.name, [0.04, 0.52, 1.0], 2800);
                    }
                    SystemEvent::Bluetooth { connected, device } => {
                        let title = if connected {
                            "Bluetooth Connected"
                        } else {
                            "Bluetooth Disconnected"
                        };
                        self.show_alert(title.into(), device.name, [0.04, 0.52, 1.0], 2800);
                    }
                    SystemEvent::BluetoothLow { device } => {
                        self.show_alert(
                            format!("{} Battery Low", device.name),
                            format!("{}%", device.battery.unwrap_or(0)),
                            [1.0, 0.62, 0.14],
                            3500,
                        );
                    }
                }
            }
        } else if iface == IFACE_POMODORO
            && sig == "PhaseFinished"
            && self.settings.borrow().alerts_timer
            && let Some(finished) = params.child_value(0).str()
        {
            self.show_alert(
                "Timer Finished".into(),
                format!("{finished} phase complete"),
                [1.0, 0.62, 0.14],
                4000,
            );
        }
    }

    fn setup_watchers(self: &Rc<Self>) {
        // 1s tick for clock, timer countdown, alert expiry, and seekbar progress
        let this = self.clone();
        glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            let now_ms = glib::monotonic_time() / 1000;
            let expired = {
                let mut d = this.data.borrow_mut();
                if let Some(alert) = &d.alert
                    && now_ms >= alert.expires_at_ms
                {
                    d.alert = None;
                    true
                } else {
                    false
                }
            };
            if expired && this.mode.get() == IslandMode::Alert {
                this.set_mode(IslandMode::Closed);
            }
            this.drawing.queue_draw();
            if this.mode.get() == IslandMode::Open {
                this.refresh_all();
            }
            glib::ControlFlow::Continue
        });

        // 3s tick for CPU & Memory stats
        let prev_cpu = Rc::new(Cell::new((0u64, 0u64)));
        let this = self.clone();
        glib::timeout_add_local(std::time::Duration::from_secs(3), move || {
            if let Some((idle, total)) = read_cpu_stat() {
                let (pi, pt) = prev_cpu.get();
                if pt > 0 && total > pt {
                    let dt = (total - pt) as f64;
                    let di = (idle.saturating_sub(pi)) as f64;
                    this.data.borrow_mut().cpu_percent = ((dt - di) / dt * 100.0).clamp(0.0, 100.0);
                }
                prev_cpu.set((idle, total));
            }
            if let Some((used, total)) = read_mem_info() {
                let mut d = this.data.borrow_mut();
                d.mem_used_gb = used;
                d.mem_total_gb = total;
            }
            if this.mode.get() == IslandMode::Open && this.page.get() == Page::System {
                this.refresh_system();
            }
            glib::ControlFlow::Continue
        });

        // Clipboard watcher via GDK4 X11 clipboard
        if let Some(display) = gdk::Display::default() {
            let cb = display.clipboard();
            let this = self.clone();
            cb.connect_changed(move |clipboard| {
                let this2 = this.clone();
                clipboard.read_text_async(None::<&gio::Cancellable>, move |res| {
                    if let Ok(Some(text)) = res {
                        let s = text.to_string();
                        if !s.is_empty() && *this2.last_clipboard.borrow() != s {
                            *this2.last_clipboard.borrow_mut() = s.clone();
                            this2.dbus.clipboard_add_text(&s);
                        }
                    }
                });
            });
        }

        // Active window tracker for AppUsage1 (2s poll)
        let current_app: Rc<RefCell<Option<(String, String, i64)>>> = Rc::new(RefCell::new(None));
        let this = self.clone();
        glib::timeout_add_local(std::time::Duration::from_secs(2), move || {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            if let Some((id, name)) = x11::active_window_info() {
                let mut cur = current_app.borrow_mut();
                match cur.as_ref() {
                    Some((prev_id, prev_name, start)) if prev_id != &id => {
                        let dur = (now_ms - start).clamp(1, 86_400_000);
                        this.dbus.app_usage_report(prev_id, prev_name, *start, dur);
                        *cur = Some((id, name, now_ms));
                    }
                    Some((prev_id, prev_name, start)) if now_ms - start >= 30_000 => {
                        let dur = (now_ms - start).clamp(1, 86_400_000);
                        this.dbus.app_usage_report(prev_id, prev_name, *start, dur);
                        *cur = Some((id, name, now_ms));
                    }
                    None => *cur = Some((id, name, now_ms)),
                    _ => {}
                }
            }
            glib::ControlFlow::Continue
        });

        // Global X11 hotkeys (Super+I / Super+Shift+I)
        let hotkey_rx = x11::spawn_hotkey_listener();
        let this = self.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
            while let Ok(hk) = hotkey_rx.try_recv() {
                match hk {
                    x11::Hotkey::Assistant => {
                        this.set_page(Page::Assistant);
                        this.set_mode(IslandMode::Open);
                    }
                    x11::Hotkey::Toggle => {
                        if this.mode.get() == IslandMode::Open {
                            this.set_mode(IslandMode::Closed);
                        } else {
                            this.set_mode(IslandMode::Open);
                        }
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    fn refresh_all(&self) {
        self.refresh_home();
        self.refresh_music();
        self.refresh_timer();
        self.refresh_calendar();
        self.refresh_shelf();
        self.refresh_system();
        self.refresh_assistant();
    }

    fn refresh_home(&self) {
        let Some(w) = self.home_widgets.borrow().as_ref().map(|_| ()) else {
            return;
        };
        let _ = w;
        let hw = self.home_widgets.borrow();
        let Some(hw) = hw.as_ref() else { return };
        let data = self.data.borrow();
        let now = Zoned::now();
        hw.clock.set_label(&now.strftime("%H:%M").to_string());
        hw.date.set_label(&now.strftime("%A, %b %d").to_string());

        if data.media.is_active() {
            hw.media_label
                .set_label(&format!("{} — {}", data.media.title, data.media.artist));
            hw.media_btn
                .set_label(if data.media.is_playing() { "Pause" } else { "Play" });
        } else {
            hw.media_label.set_label("Nothing playing");
            hw.media_btn.set_label("Play");
        }

        if data.pomodoro.phase != "idle" && !data.pomodoro.phase.is_empty() {
            let mins = (data.pomodoro.remaining_ms / 60_000).max(0);
            let secs = ((data.pomodoro.remaining_ms % 60_000) / 1000).max(0);
            hw.timer_label
                .set_label(&format!("{} • {mins:02}:{secs:02}", data.pomodoro.phase));
        } else {
            hw.timer_label.set_label("Focus timer idle");
        }

        if data.daemon_connected {
            let bat = data
                .system
                .battery
                .as_ref()
                .map(|b| format!(" • Bat {:.0}%", b.percent))
                .unwrap_or_default();
            hw.sys_label
                .set_label(&format!("CPU {:.0}%{bat}", data.cpu_percent));
        } else {
            hw.sys_label.set_label("isled not running");
        }
    }

    fn refresh_music(&self) {
        let mw = self.music_widgets.borrow();
        let Some(mw) = mw.as_ref() else { return };
        let data = self.data.borrow();
        if data.media.available && !data.media.title.is_empty() {
            mw.title.set_label(&data.media.title);
            mw.artist.set_label(&data.media.artist);
            mw.play_btn
                .set_label(if data.media.is_playing() { "⏸" } else { "▶" });
            if !data.media.art_path.is_empty() {
                mw.art.set_filename(Some(&data.media.art_path));
            } else {
                mw.art.set_paintable(None::<&gdk::Paintable>);
            }
            if data.media.length_us > 0 && !mw.seeking.get() {
                let pct = (data.media.position_us as f64 / data.media.length_us as f64 * 100.0)
                    .clamp(0.0, 100.0);
                mw.seek.set_value(pct);
                mw.time_label.set_label(&format!(
                    "{} / {}",
                    fmt_us(data.media.position_us),
                    fmt_us(data.media.length_us)
                ));
            }
            if let Some(line) = data.lyrics.lines.first() {
                mw.lyrics_label.set_label(&line.text);
            } else {
                mw.lyrics_label.set_label("");
            }
        } else {
            mw.title.set_label("No active player");
            mw.artist.set_label("Play music in any MPRIS app");
            mw.play_btn.set_label("▶");
            mw.lyrics_label.set_label("");
            mw.time_label.set_label("0:00 / 0:00");
        }
    }

    fn refresh_timer(&self) {
        let tw = self.timer_widgets.borrow();
        let Some(tw) = tw.as_ref() else { return };
        let data = self.data.borrow();
        let p = &data.pomodoro;
        let phase = if p.phase.is_empty() || p.phase == "idle" {
            "Focus (Idle)"
        } else {
            p.phase.as_str()
        };
        tw.phase.set_label(phase);
        let rem = if p.remaining_ms > 0 {
            p.remaining_ms
        } else {
            25 * 60 * 1000
        };
        let mins = rem / 60_000;
        let secs = (rem % 60_000) / 1000;
        tw.remaining.set_label(&format!("{mins:02}:{secs:02}"));
        let frac = if p.duration_ms > 0 {
            (1.0 - (p.remaining_ms as f64 / p.duration_ms as f64)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        tw.progress.set_fraction(frac);
        tw.start_btn
            .set_label(if p.running { "Pause" } else { "Start" });
        tw.sessions
            .set_label(&format!("{} sessions today", p.today_sessions));
    }

    fn refresh_calendar(&self) {
        let cw = self.calendar_widgets.borrow();
        let Some(cw) = cw.as_ref() else { return };
        clear_box(&cw.events_box);
        clear_box(&cw.todos_box);

        let data = self.data.borrow();
        for ev in data.events.iter().take(12) {
            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(6)
                .css_classes(["isle-card"])
                .build();
            let time = if ev.start.is_empty() {
                "All day".to_owned()
            } else {
                ev.start.clone()
            };
            let lbl = gtk::Label::builder()
                .label(&format!("{time} • {}", ev.title))
                .hexpand(true)
                .halign(gtk::Align::Start)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["isle-subtitle"])
                .build();
            let del = gtk::Button::builder()
                .label("×")
                .css_classes(["isle-btn"])
                .build();
            let dbus = self.dbus.clone();
            let id = ev.id;
            del.connect_clicked(move |_| dbus.calendar_remove(id));
            row.append(&lbl);
            row.append(&del);
            cw.events_box.append(&row);
        }

        for td in data.todos.iter().take(16) {
            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(6)
                .css_classes(["isle-card"])
                .build();
            let chk = gtk::CheckButton::builder()
                .active(td.done)
                .label(&td.title)
                .hexpand(true)
                .build();
            let dbus = self.dbus.clone();
            let id = td.id;
            chk.connect_toggled(move |c| dbus.todo_set_done(id, c.is_active()));
            let del = gtk::Button::builder()
                .label("×")
                .css_classes(["isle-btn"])
                .build();
            let dbus = self.dbus.clone();
            del.connect_clicked(move |_| dbus.todo_remove(id));
            row.append(&chk);
            row.append(&del);
            cw.todos_box.append(&row);
        }
    }

    fn refresh_shelf(&self) {
        let sw = self.shelf_widgets.borrow();
        let Some(sw) = sw.as_ref() else { return };
        clear_box(&sw.shelf_box);
        clear_box(&sw.clips_box);

        let data = self.data.borrow();
        for item in &data.shelf {
            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(6)
                .build();
            let btn = gtk::Button::builder()
                .label(&item.name)
                .hexpand(true)
                .css_classes(["isle-btn"])
                .build();
            let uri = item.uri.clone();
            btn.connect_clicked(move |_| {
                let _ = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>);
            });
            let del = gtk::Button::builder()
                .label("×")
                .css_classes(["isle-btn"])
                .build();
            let dbus = self.dbus.clone();
            let uri2 = item.uri.clone();
            del.connect_clicked(move |_| dbus.shelf_remove(&uri2));
            row.append(&btn);
            row.append(&del);
            sw.shelf_box.append(&row);
        }

        for clip in data.clips.iter().take(12) {
            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(4)
                .build();
            let btn = gtk::Button::builder()
                .label(&truncate(&clip.preview, 28))
                .hexpand(true)
                .css_classes(["isle-btn"])
                .build();
            let dbus = self.dbus.clone();
            let id = clip.id;
            btn.connect_clicked(move |_| {
                dbus.clipboard_get_text(id, move |text| {
                    if let Some(display) = gdk::Display::default() {
                        display.clipboard().set_text(&text);
                    }
                });
            });
            let pin = gtk::Button::builder()
                .label(if clip.pinned { "★" } else { "☆" })
                .css_classes(["isle-btn"])
                .build();
            let dbus = self.dbus.clone();
            let pinned = !clip.pinned;
            pin.connect_clicked(move |_| dbus.clipboard_pin(id, pinned));
            let del = gtk::Button::builder()
                .label("×")
                .css_classes(["isle-btn"])
                .build();
            let dbus = self.dbus.clone();
            del.connect_clicked(move |_| dbus.clipboard_remove(id));
            row.append(&btn);
            row.append(&pin);
            row.append(&del);
            sw.clips_box.append(&row);
        }
    }

    fn refresh_system(&self) {
        let sw = self.system_widgets.borrow();
        let Some(sw) = sw.as_ref() else { return };
        let data = self.data.borrow();
        sw.cpu_label.set_label(&format!("CPU: {:.1}%", data.cpu_percent));
        sw.cpu_bar.set_fraction((data.cpu_percent / 100.0).clamp(0.0, 1.0));
        sw.mem_label.set_label(&format!(
            "Memory: {:.1} / {:.1} GB",
            data.mem_used_gb, data.mem_total_gb
        ));
        let mem_frac = if data.mem_total_gb > 0.0 {
            (data.mem_used_gb / data.mem_total_gb).clamp(0.0, 1.0)
        } else {
            0.0
        };
        sw.mem_bar.set_fraction(mem_frac);

        if let Some(bat) = &data.system.battery {
            sw.bat_label.set_label(&format!(
                "Battery: {:.0}% ({})",
                bat.percent,
                if bat.charging { "Charging" } else { "Discharging" }
            ));
        } else {
            sw.bat_label.set_label("Power: AC");
        }

        if data.system.network.connected {
            sw.net_label.set_label(&format!(
                "Network: {} ({})",
                data.system.network.name, data.system.network.connection
            ));
        } else {
            sw.net_label.set_label("Network: Disconnected");
        }

        if data.system.bluetooth.is_empty() {
            sw.bt_label.set_label("Bluetooth: No connected devices");
        } else {
            let names: Vec<String> = data
                .system
                .bluetooth
                .iter()
                .map(|b| match b.battery {
                    Some(pct) => format!("{} ({pct}%)", b.name),
                    None => b.name.clone(),
                })
                .collect();
            sw.bt_label
                .set_label(&format!("Bluetooth: {}", names.join(", ")));
        }

        if data.usage_json.is_empty() {
            sw.usage_label.set_label("AI Usage: Open tab to check");
        } else {
            sw.usage_label
                .set_label(&format!("AI Usage: {}", truncate(&data.usage_json, 80)));
        }
    }

    fn refresh_assistant(&self) {
        let aw = self.assistant_widgets.borrow();
        let Some(aw) = aw.as_ref() else { return };
        let data = self.data.borrow();
        let a = &data.assistant;
        if !a.error.is_empty() {
            aw.stage_label.set_label(&format!("Error: {}", a.error));
        } else if !a.stage.is_empty() {
            aw.stage_label.set_label(&a.stage);
        } else {
            aw.stage_label.set_label("Ready");
        }

        if !a.reply.is_empty() {
            aw.reply_label.set_label(&a.reply);
        } else if !a.transcript.is_empty() {
            aw.reply_label.set_label(&a.transcript);
        } else {
            aw.reply_label
                .set_label("Type a request or question above.");
        }

        if let Some(cmd) = &a.pending_command {
            aw.cmd_title.set_label(&cmd.why);
            aw.cmd_text.set_label(&cmd.command);
            *aw.pending_id.borrow_mut() = Some(cmd.id.clone());
            aw.cmd_box.set_visible(true);
            let _ = (&aw.run_btn, &aw.deny_btn);
        } else {
            *aw.pending_id.borrow_mut() = None;
            aw.cmd_box.set_visible(false);
        }
    }
}

fn closed_targets(settings: &Settings, data: &IslandData) -> (f64, f64, f64, f64, f64) {
    let extra = if data.media.is_active() || data.pomodoro.running || data.system.battery.is_some()
    {
        36.0
    } else {
        0.0
    };
    match settings.shape {
        Shape::Notch => (CLOSED_NOTCH_W + extra, CLOSED_NOTCH_H, 10.0, 7.0, 0.0),
        Shape::Pill => (
            CLOSED_PILL_W + extra,
            CLOSED_PILL_H,
            CLOSED_PILL_H / 2.0,
            0.0,
            PILL_CLOSED_GAP,
        ),
    }
}

fn clear_box(b: &gtk::Box) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn fmt_us(us: i64) -> String {
    let secs = (us / 1_000_000).max(0);
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn read_cpu_stat() -> Option<(u64, u64)> {
    let text = fs::read_to_string("/proc/stat").ok()?;
    let line = text.lines().next()?;
    let nums: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    if nums.len() < 4 {
        return None;
    }
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    let total: u64 = nums.iter().sum();
    Some((idle, total))
}

fn read_mem_info() -> Option<(f64, f64)> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next()?.parse().ok()?;
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next()?.parse().ok()?;
        }
    }
    if total_kb == 0 {
        return None;
    }
    let gb = 1024.0 * 1024.0;
    Some((
        (total_kb.saturating_sub(avail_kb)) as f64 / gb,
        total_kb as f64 / gb,
    ))
}
