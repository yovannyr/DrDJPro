use super::{Command, Store, Worker};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::mpsc::{self, Receiver, Sender, TrySendError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options {
    #[serde(default)]
    pub direction: u8,
    pub mode: u8,
    pub key: bool,
    pub phrase: bool,
    pub energy: bool,
    pub global: u8,
    pub key_tol: u8,
    pub phrase_tol: u8,
    pub energy_tol: u8,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            direction: 0,
            mode: 3,
            key: true,
            phrase: true,
            energy: true,
            global: 50,
            key_tol: 50,
            phrase_tol: 50,
            energy_tol: 30,
        }
    }
}
impl Options {
    pub fn valid(self) -> bool {
        self.mode < 4
            && self.direction < 2
            && [self.global, self.key_tol, self.phrase_tol, self.energy_tol]
                .iter()
                .all(|v| *v <= 100)
    }
}
#[derive(Default, Serialize, Deserialize, Clone)]
pub(crate) struct GuideData {
    pub options: Options,
    pub outcomes: BTreeMap<String, (u32, u32)>,
}

pub(crate) enum Action {
    Load,
    Save(Options),
    Outcome(String, bool),
}
pub(super) struct Request(Action, Sender<Result<GuideData, String>>);
impl Worker {
    pub(crate) fn phrase_guide(
        &self,
        action: Action,
    ) -> Result<Receiver<Result<GuideData, String>>, TrySendError<()>> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .try_send(Command::PhraseGuide(Request(action, reply)))
            .map_err(|e| match e {
                TrySendError::Full(_) => TrySendError::Full(()),
                TrySendError::Disconnected(_) => TrySendError::Disconnected(()),
            })?;
        Ok(rx)
    }
}

/// Let controller tests hold the shared queue full and deliver replies on demand.
#[cfg(test)]
pub(crate) fn test_worker() -> (Worker, impl Fn(Result<GuideData, String>) -> bool) {
    let (tx, queue) = mpsc::sync_channel(1);
    let worker = Worker {
        requested_path: Default::default(),
        tx,
        events: mpsc::channel().1,
        stem_queue: mpsc::channel().1,
        join: std::thread::spawn(|| Ok(())),
    };
    (worker, move |result| match queue.try_recv() {
        Ok(Command::PhraseGuide(Request(Action::Load, reply))) => {
            assert!(reply.send(result).is_ok());
            true
        }
        Err(mpsc::TryRecvError::Empty) => false,
        _ => panic!("expected a phrase settings load"),
    })
}

pub(super) fn load(db: &Connection) -> Result<GuideData, String> {
    let raw:Option<String>=db.query_row("SELECT CASE WHEN length(CAST(value AS BLOB))<=16384 THEN value ELSE '' END FROM library_meta WHERE key='phrase_guide_v1'",[],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    let data: GuideData = raw
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if !data.options.valid()
        || data.outcomes.len() > 90
        || data.outcomes.values().any(|(yes, total)| yes > total)
    {
        return Err("Invalid phrase guide settings.".into());
    }
    Ok(data)
}
impl Request {
    pub(super) fn run(self, store: &mut Store) {
        let Self(action, reply) = self;
        if matches!(action, Action::Load) {
            let _ = reply.send(load(&store.connection));
            return;
        }
        let result = (|| -> Result<GuideData, String> {
            let tx = store
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            let mut data = load(&tx)?;
            match action {
                Action::Save(v) if v.valid() => {
                    if data.options != v {
                        super::cloud_clock::record(
                            &tx,
                            crate::library::cloud_tracks::Document::Preference("phrase_guide_v1"),
                        )?;
                    }
                    data.options = v;
                }
                Action::Outcome(pair, ok) if pair.len() <= 40 => {
                    let (yes, total) = data.outcomes.entry(pair).or_default();
                    if *total < u32::MAX {
                        *total += 1;
                        *yes += u32::from(ok);
                    }
                }
                _ => return Err("Invalid phrase guide settings.".into()),
            }
            let json = serde_json::to_string(&data).map_err(|e| e.to_string())?;
            tx.execute("INSERT INTO library_meta(key,value) VALUES('phrase_guide_v1',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[json]).map_err(|e|e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(data)
        })();
        if result.is_ok() {
            store.backup_pending = true;
        }
        let _ = reply.send(result);
    }
}
