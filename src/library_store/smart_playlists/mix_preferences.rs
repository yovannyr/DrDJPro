//! Library-local Automix defaults. Reading never repairs or rewrites stored values.
use super::super::{APPLICATION_ID, SCHEMA_VERSION};
use super::StoreResult;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MixPreferences {
    pub seconds: i32,
    pub tempo: bool,
    pub same_genre: bool,
    pub flow: i32,
    #[serde(default)]
    pub auto_play: bool,
    #[serde(default)]
    pub skip_trim: bool,
    #[serde(default)]
    pub play_seconds: i32,
    #[serde(default)]
    pub limit_seconds: i32,
}

impl Default for MixPreferences {
    fn default() -> Self {
        Self {
            seconds: 30,
            tempo: false,
            same_genre: false,
            flow: 2,
            auto_play: false,
            skip_trim: false,
            play_seconds: 0,
            limit_seconds: 0,
        }
    }
}

impl MixPreferences {
    fn validate(self) -> StoreResult<Self> {
        if !(15..=60).contains(&self.seconds)
            || !(0..=3).contains(&self.flow)
            || !(0..=10).contains(&self.play_seconds)
            || !(0..=3600).contains(&self.limit_seconds)
        {
            return Err("Invalid Automix settings".into());
        }
        Ok(self)
    }
}

pub(super) fn access(
    db: &mut Connection,
    save: Option<MixPreferences>,
) -> StoreResult<MixPreferences> {
    let Some(settings) = save else {
        let raw: Option<String> = db
            .query_row(
                "SELECT CASE WHEN length(CAST(value AS BLOB)) <= 512 THEN value ELSE '' END
             FROM library_meta WHERE key = 'automix_v1'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        return raw
            .as_deref()
            .map(serde_json::from_str::<MixPreferences>)
            .transpose()?
            .unwrap_or_default()
            .validate();
    };
    let raw = serde_json::to_string(&settings.validate()?)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let app: i32 = tx.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: i32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if app != APPLICATION_ID || version != SCHEMA_VERSION {
        return Err("Library schema changed".into());
    }
    tx.execute(
        "INSERT INTO library_meta(key,value) VALUES ('automix_v1',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [raw],
    )?;
    tx.commit()?;
    Ok(settings)
}
