//! Automatic banks are recipes. Only the existing manual editor owns hot_cues.
use super::{Command, Store, Worker};
use crate::hot_cues::SLOT_COUNT;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rule {
    pub kind: String,
    /// One-based occurrence of this section kind.
    pub occurrence: u32,
    /// Relative position inside the section, in thousandths.
    pub offset: u16,
}

pub(crate) type Pattern = [Option<Rule>; SLOT_COUNT];

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Catalog {
    pub presets: BTreeMap<String, Pattern>,
    pub assignments: BTreeMap<i32, String>,
}

impl Catalog {
    fn valid(&self) -> bool {
        self.presets.iter().all(|(name, rules)| {
            !name.trim().is_empty()
                && name.chars().count() <= 64
                && !name.chars().any(char::is_control)
                && rules.iter().any(Option::is_some)
                && rules.iter().flatten().all(|rule| {
                    !rule.kind.is_empty()
                        && rule.kind.len() <= 64
                        && rule.occurrence > 0
                        && rule.offset < 1000
                })
        }) && self
            .assignments
            .iter()
            .all(|(id, name)| *id > 0 && self.presets.contains_key(name))
    }
}

pub(crate) enum Action {
    Load,
    Save(String, Box<Pattern>),
    Assign(Vec<i32>, Option<String>),
}
type ResultSet = Result<Catalog, String>;
pub(super) struct Request(Action, Sender<ResultSet>);
impl Worker {
    pub(crate) fn auto_cues(&self, action: Action) -> Result<Receiver<ResultSet>, String> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .try_send(Command::AutoCues(Request(action, reply)))
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
}

fn read(db: &rusqlite::Connection) -> ResultSet {
    let json: Option<String> = db
        .query_row(
            "SELECT CASE WHEN length(CAST(value AS BLOB)) <= 16777216 THEN value ELSE '' END
         FROM library_meta WHERE key = 'auto_cue_rules_v1'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let data: Catalog = json
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if !data.valid() {
        return Err("Invalid automatic cue preset.".into());
    }
    Ok(data)
}

impl Request {
    pub(super) fn run(self, store: &mut Store) {
        let Self(action, reply) = self;
        if matches!(action, Action::Load) {
            let _ = reply.send(read(&store.connection));
            return;
        }
        let result = (|| -> ResultSet {
            let tx = store
                .connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            let mut data = read(&tx)?;
            match action {
                Action::Save(name, rules) => {
                    // Names are immutable so saving a draft cannot change another playlist.
                    if data.presets.contains_key(&name) {
                        return Err("Choose a new preset name.".into());
                    }
                    data.presets.insert(name, *rules);
                }
                Action::Assign(ids, preset) => {
                    for id in ids {
                        if let Some(name) = &preset {
                            data.assignments.insert(id, name.clone());
                        } else {
                            data.assignments.remove(&id);
                        }
                    }
                }
                Action::Load => unreachable!(),
            }
            if !data.valid() {
                return Err("Invalid automatic cue preset.".into());
            }
            let json = serde_json::to_string(&data).map_err(|e| e.to_string())?;
            if json.len() > 16_777_216 {
                return Err("Automatic cue preset storage is full.".into());
            }
            tx.execute(
                "INSERT INTO library_meta(key,value) VALUES ('auto_cue_rules_v1',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [json],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(data)
        })();
        if result.is_ok() {
            store.backup_pending = true;
        }
        let _ = reply.send(result);
    }
}
