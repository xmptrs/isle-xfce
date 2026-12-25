// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::fs;
use std::path::PathBuf;

use log::warn;
use serde::{Deserialize, Serialize};

/// The island's shape at the top of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Attached to the top edge of the monitor with smooth concave shoulders.
    #[default]
    Notch,
    /// A floating capsule slightly below the top edge.
    Pill,
}

/// The island's surface appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// Pure black OLED-style notch.
    #[default]
    Black,
    /// Translucent dark smoked glass with a subtle specular rim.
    Glass,
}

/// User-configurable settings for the XFCE island, stored in `~/.config/isle/xfce.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub shape: Shape,
    pub look: Look,
    pub show_clock: bool,
    pub hover_open: bool,
    pub hover_delay_ms: u32,
    pub pace: f64,
    pub monitor_index: usize,
    pub alerts_media: bool,
    pub alerts_system: bool,
    pub alerts_timer: bool,
    pub lyrics_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shape: Shape::Notch,
            look: Look::Black,
            show_clock: true,
            hover_open: true,
            hover_delay_ms: 220,
            pace: 1.0,
            monitor_index: 0,
            alerts_media: true,
            alerts_system: true,
            alerts_timer: true,
            lyrics_enabled: true,
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("isle")
            .join("xfce.json")
    }

    pub fn load() -> Self {
        let path = Self::path();
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                warn!("could not parse {}: {err}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent()
            && let Err(err) = fs::create_dir_all(parent)
        {
            warn!("could not create {}: {err}", parent.display());
            return;
        }
        match serde_json::to_string_pretty(self) {
            Ok(json) => {
                if let Err(err) = fs::write(&path, json) {
                    warn!("could not save {}: {err}", path.display());
                }
            }
            Err(err) => warn!("could not serialize settings: {err}"),
        }
    }
}
