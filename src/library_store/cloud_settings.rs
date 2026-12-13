//! Explicitly accepted application preferences are saved for the next launch.
use super::{phrase_guide, portable::Sets, Command, Store, APPLICATION_ID, SCHEMA_VERSION};
use crate::{
    audio_devices::StartupSelection,
    delay_fx::FxPreferences,
    output_preferences::OutputRoutes,
    sampler::{PadSettings, Preferences as SamplerPreferences, SLOT_COUNT},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::sync::mpsc;

/// Only these preferences can travel. Cloud document keys never select arbitrary rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Audio,
    Routes,
    Fx,
    Guide,
    Language,
    Sampler,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SamplerMix {
    gain: f32,
    pads: [PadSettings; SLOT_COUNT],
}

fn decode<T: DeserializeOwned>(raw: &str) -> Result<T, String> {
    serde_json::from_str(raw).map_err(|_| "Invalid application preference".into())
}

fn encode(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

/// Local crate IDs never belong to the synchronized column layout.
pub(crate) fn layout(db: &Connection) -> Result<String, String> {
    let mut columns = super::read_library_columns(db)?;
    columns.crate_icons.clear();
    columns.collapsed_crates.clear();
    encode(&columns)
}

impl Setting {
    pub(crate) const ALL: [Self; 6] = [
        Self::Audio,
        Self::Routes,
        Self::Fx,
        Self::Guide,
        Self::Language,
        Self::Sampler,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Audio => "startup_audio_device_v1",
            Self::Routes => "audio_output_routes_v1",
            Self::Fx => "delay_fx_v1",
            Self::Guide => "phrase_guide_v1",
            Self::Language => "language_v1",
            Self::Sampler => "sampler_v1",
        }
    }

    fn max_bytes(self) -> usize {
        match self {
            Self::Audio => 4096,
            Self::Routes | Self::Sampler => 65_536,
            Self::Fx => 8192,
            Self::Guide => 16_384,
            Self::Language => 2,
        }
    }

    fn load<T: Default + DeserializeOwned>(self, db: &Connection) -> Result<T, String> {
        let raw: Option<String> = db
            .query_row(
                "SELECT CASE WHEN length(CAST(value AS BLOB)) <= ?2 THEN value ELSE '' END
                 FROM library_meta WHERE key = ?1",
                params![self.key(), self.max_bytes() as i64],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        raw.as_deref()
            .map(decode)
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub(crate) fn read(self, db: &Connection) -> Result<String, String> {
        let raw = match self {
            Self::Audio => encode(&super::startup_selection(db)?)?,
            Self::Routes => encode(&self.load::<OutputRoutes>(db)?)?,
            Self::Fx => encode(&self.load::<FxPreferences>(db)?)?,
            Self::Guide => encode(&phrase_guide::load(db)?.options)?,
            Self::Language => crate::language::saved_code()?,
            Self::Sampler => {
                let local = self.load::<SamplerPreferences>(db)?;
                local.validate()?;
                encode(&SamplerMix {
                    gain: local.gain,
                    pads: local.pads,
                })?
            }
        };
        self.validate(&raw)?;
        Ok(raw)
    }

    pub(crate) fn validate(self, raw: &str) -> Result<(), String> {
        if raw.len() > self.max_bytes() {
            return Err("Application preference exceeds its size limit".into());
        }
        match self {
            Self::Audio => decode::<StartupSelection>(raw)?.validate(),
            Self::Routes => decode::<OutputRoutes>(raw)?.validate(),
            Self::Fx => decode::<FxPreferences>(raw)?.validate(),
            Self::Guide if decode::<phrase_guide::Options>(raw)?.valid() => Ok(()),
            Self::Language if matches!(raw, "de" | "en" | "es") => Ok(()),
            Self::Sampler => {
                let mix: SamplerMix = decode(raw)?;
                SamplerPreferences {
                    gain: mix.gain,
                    pads: mix.pads,
                    ..Default::default()
                }
                .validate()
            }
            _ => Err("Invalid application preference".into()),
        }
    }

    pub(crate) fn summary(self, raw: &str) -> Result<String, String> {
        self.validate(raw)?;
        let label = match self {
            Self::Audio => decode::<StartupSelection>(raw)?.device.map_or_else(
                || "System default audio device".to_owned(),
                |d| format!("Audio device · {} · {}", d.backend, d.name),
            ),
            Self::Routes => format!(
                "Replace output profiles · {} profiles",
                decode::<OutputRoutes>(raw)?.routes.len()
            ),
            Self::Fx => "Deck effects".to_owned(),
            Self::Guide => "Phrase guide preferences".to_owned(),
            Self::Language => format!("Language · {raw}"),
            Self::Sampler => "Sampler gain, pad volume and looping".to_owned(),
        };
        Ok(format!("After restart · {label}"))
    }

    fn merged(self, db: &Connection, raw: &str) -> Result<String, String> {
        match self {
            Self::Guide => {
                let mut local = phrase_guide::load(db)?;
                local.options = decode(raw)?;
                encode(&local)
            }
            Self::Sampler => {
                let mix: SamplerMix = decode(raw)?;
                let mut local = self.load::<SamplerPreferences>(db)?;
                local.gain = mix.gain;
                local.pads = mix.pads;
                local.validate()?;
                encode(&local)
            }
            _ => Ok(raw.to_owned()),
        }
    }
}

pub(super) struct Write {
    setting: Setting,
    expected: String,
    raw: String,
    reply: mpsc::Sender<Result<(), String>>,
}

impl Write {
    pub(super) fn run(self, store: &mut Store) {
        let result = self.commit(store);
        let _ = self.reply.send(result);
    }

    fn commit(&self, store: &mut Store) -> Result<(), String> {
        self.setting.validate(&self.raw)?;
        if self.setting == Setting::Language {
            return crate::language::save_synced(&self.expected, &self.raw);
        }
        let tx = store
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let app: i32 = tx
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let version: i32 = tx
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if app != APPLICATION_ID
            || version != SCHEMA_VERSION
            || self.setting.read(&tx)? != self.expected
        {
            return Err("Local preferences changed. Synchronize again.".into());
        }
        let value = self.setting.merged(&tx, &self.raw)?;
        if value.len() > self.setting.max_bytes() {
            return Err("Combined preference exceeds its local size limit".into());
        }
        tx.execute(
            "INSERT INTO library_meta(key,value) VALUES(?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [self.setting.key(), value.as_str()],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        store.backup_pending = true;
        Ok(())
    }
}

impl Sets {
    /// Called only by the sync worker, never from the audio or GUI threads.
    pub(crate) fn install_setting(
        &self,
        setting: Setting,
        expected: String,
        raw: String,
    ) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.0
            .try_send(Command::CloudSettings(Write {
                setting,
                expected,
                raw,
                reply,
            }))
            .map_err(|_| "Library busy. Try applying this setting again.".to_string())?;
        result
            .recv()
            .map_err(|_| "Library storage stopped".to_string())?
    }
}
