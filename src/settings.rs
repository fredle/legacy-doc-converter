//! Small persisted preferences in %LOCALAPPDATA%\LegacyDocConverter\settings.json.
//! Add app-specific fields here, always with `#[serde(default)]` so older
//! settings files keep loading.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    /// Check for updates in the background and install them silently.
    #[serde(default = "default_true")]
    pub auto_update: bool,
    /// Unix seconds of the last background update check, to throttle to once
    /// a day.
    #[serde(default)]
    pub last_update_check: u64,
    /// What documents and spreadsheets become.
    #[serde(default)]
    pub text_format: crate::write::TextFormat,
    #[serde(default)]
    pub sheet_format: crate::write::SheetFormat,
    /// Save into `out_dir` instead of beside each original.
    #[serde(default)]
    pub use_out_dir: bool,
    #[serde(default)]
    pub out_dir: Option<std::path::PathBuf>,
    /// The unlock key, when one has been entered.
    #[serde(default)]
    pub license_key: String,
    /// Display language; `None` follows Windows.
    #[serde(default)]
    pub language: Option<crate::i18n::Lang>,
    /// The "Rate it on the Store" line (src/rate.rs).
    #[serde(default)]
    pub rate: crate::rate::RateState,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_update: true,
            last_update_check: 0,
            text_format: Default::default(),
            sheet_format: Default::default(),
            use_out_dir: false,
            out_dir: None,
            license_key: String::new(),
            language: None,
            rate: Default::default(),
        }
    }
}

pub fn data_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into()))
        .join("LegacyDocConverter")
}

fn settings_path() -> std::path::PathBuf {
    data_dir().join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(settings: &Settings) {
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(settings_path(), json);
    }
}
