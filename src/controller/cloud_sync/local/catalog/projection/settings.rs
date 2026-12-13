//! Independent per-setting documents avoid overwriting unrelated preferences.
use super::{cloud_clock, digest, err, params, Backend, Connection, LocalDocument, LocalSource};
use crate::library_store::{cloud_settings::Setting, portable::Sets};

fn find(item: &str) -> Result<Setting, String> {
    Setting::ALL
        .into_iter()
        .find(|setting| digest(setting.key()) == item)
        .ok_or_else(|| "Unknown application preference".into())
}

pub(super) fn validate(item: &str, raw: &str) -> Result<(), String> {
    find(item)?.validate(raw)
}

pub(super) fn preview(item: &str, raw: &str) -> Result<String, String> {
    find(item)?.summary(raw)
}

impl Backend {
    pub(in crate::controller::cloud_sync::local::catalog) fn capture_settings(
        &self,
        db: &Connection,
    ) -> Result<(), String> {
        let tx = db.unchecked_transaction().map_err(err)?;
        for setting in Setting::ALL {
            let (value, stamp) = if setting == Setting::Language {
                crate::language::saved_code_with_time()?
            } else {
                (
                    setting.read(&tx)?,
                    cloud_clock::read(&tx, LocalDocument::Preference(setting.key()))?,
                )
            };
            self.observe_document(
                "settings",
                &digest(setting.key()),
                value,
                LocalSource::default(),
                stamp,
            )?;
        }
        Ok(())
    }

    pub(super) fn install_setting(
        &self,
        db: &Connection,
        store: &Sets,
        item: &str,
        raw: &str,
        baseline: Option<&str>,
        revision: i64,
    ) -> Result<(), String> {
        let setting = find(item)?;
        let current = setting.read(db)?;
        setting.validate(raw)?;
        // A previous attempt can have committed locally before its acknowledgement.
        if current != raw {
            if baseline != Some(digest(&current).as_str()) {
                return Err("Local preferences changed. Synchronize again.".into());
            }
            store.install_setting(setting, current, raw.to_owned())?;
        }
        let changed = self
            .db
            .execute(
                "UPDATE sync_queue SET incoming=NULL, fingerprint=?1
             WHERE scope=?2 AND account=?3 AND kind='settings' AND item=?4
               AND revision=?5 AND incoming=?6",
                params![
                    digest(raw),
                    self.scope,
                    self.account()?,
                    item,
                    revision,
                    raw
                ],
            )
            .map_err(err)?;
        if changed != 1 {
            return Err("Preference saved. Synchronize again to refresh pending changes.".into());
        }
        Ok(())
    }
}
