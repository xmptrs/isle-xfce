// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandMode {
    Closed,
    Alert,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Music,
    Timer,
    Calendar,
    Shelf,
    System,
    Assistant,
    Settings,
}

impl Page {
    pub const ALL: [Page; 8] = [
        Page::Home,
        Page::Music,
        Page::Timer,
        Page::Calendar,
        Page::Shelf,
        Page::System,
        Page::Assistant,
        Page::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Music => "Music",
            Page::Timer => "Timer",
            Page::Calendar => "Calendar",
            Page::Shelf => "Shelf",
            Page::System => "System",
            Page::Assistant => "AI",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NowPlaying {
    pub available: bool,
    pub identity: String,
    pub desktop_entry: String,
    pub status: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_path: String,
    pub length_us: i64,
    pub position_us: i64,
    pub sampled_at_ms: i64,
    pub rate: f64,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_play_pause: bool,
    pub can_seek: bool,
    pub resting: bool,
}

impl NowPlaying {
    pub fn is_playing(&self) -> bool {
        self.available && self.status == "Playing"
    }

    pub fn is_active(&self) -> bool {
        self.available && !self.resting && !self.title.is_empty()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LyricLine {
    pub time_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Lyrics {
    pub track: String,
    pub status: String,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PomodoroState {
    pub phase: String,
    pub running: bool,
    pub ends_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub remaining_ms: i64,
    pub duration_ms: i64,
    pub completed_sessions: u32,
    pub sessions_before_long_break: u32,
    pub today_sessions: u32,
    pub today_focus_ms: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TodoItem {
    pub id: u64,
    pub title: String,
    pub done: bool,
    pub done_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CalendarEvent {
    pub id: u64,
    pub uid: String,
    pub date: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub calendar: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ClipboardItem {
    pub id: u64,
    pub kind: String,
    pub preview: String,
    pub pinned: bool,
    pub copied_at_ms: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ShelfItem {
    pub uri: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Battery {
    pub percent: f64,
    pub plugged: bool,
    pub charging: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Network {
    pub connected: bool,
    pub connection: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BluetoothDevice {
    pub path: String,
    pub name: String,
    pub icon: String,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SystemState {
    pub battery: Option<Battery>,
    pub network: Network,
    pub bluetooth: Vec<BluetoothDevice>,
    pub camera_in_use: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SystemEvent {
    Power {
        plugged: bool,
        percent: f64,
    },
    BatteryLow {
        percent: f64,
    },
    BatteryFull,
    Network(Network),
    Bluetooth {
        connected: bool,
        device: BluetoothDevice,
    },
    BluetoothLow {
        device: BluetoothDevice,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AssistantState {
    pub stage: String,
    pub transcript: String,
    pub reply: String,
    pub error: String,
    pub pending_command: Option<AssistantCommand>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AssistantCommand {
    pub id: String,
    pub why: String,
    pub detail: String,
    pub command: String,
    pub root: bool,
}

#[derive(Debug, Clone)]
pub struct Alert {
    pub title: String,
    pub subtitle: String,
    pub accent: [f64; 3],
    pub expires_at_ms: i64,
}

#[derive(Debug, Default)]
pub struct IslandData {
    pub daemon_connected: bool,
    pub media: NowPlaying,
    pub lyrics: Lyrics,
    pub pomodoro: PomodoroState,
    pub todos: Vec<TodoItem>,
    pub events: Vec<CalendarEvent>,
    pub clips: Vec<ClipboardItem>,
    pub shelf: Vec<ShelfItem>,
    pub system: SystemState,
    pub assistant: AssistantState,
    pub usage_json: String,
    pub alert: Option<Alert>,
    pub last_track_key: String,
    pub cpu_percent: f64,
    pub mem_used_gb: f64,
    pub mem_total_gb: f64,
}

impl IslandData {
    pub fn track_key(&self) -> String {
        format!("{} - {}", self.media.title, self.media.artist)
    }
}
