//! One explicit, cancellable probe. A thread can be retiring after the
//! mode changes. Its receiver stays occupied until it really exits.
use super::*;
use crate::audio_devices::stem_probe::{self, Report, Setup, Status};

#[derive(Default)]
pub(super) struct DeviceTest {
    engine: std::rc::Weak<DualDeckEngine>,
    setup: Option<Setup>,
    running: Option<ProbeTask>,
    result: Option<Report>,
    retry: bool,
}

struct ProbeTask {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Option<Report>>,
}
impl Drop for ProbeTask {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl DeviceTest {
    pub(super) fn allows_on_load(&self, engine: &Rc<DualDeckEngine>) -> bool {
        // Only independently qualified profile keys belong here. The local
        // synthetic test never grants permission to run model inference.
        const QUALIFIED: &[&str] = &[];
        cfg!(feature = "ml-import")
            && self.current(engine)
            && self.result.as_ref().is_some_and(|report| {
                report.status == Status::EvidenceRequired
                    && report
                        .key
                        .as_deref()
                        .is_some_and(|key| QUALIFIED.contains(&key))
            })
    }

    pub(super) fn busy(&self) -> bool {
        self.running.is_some()
    }
    fn reset(&mut self) {
        if let Some(task) = &self.running {
            task.cancel.store(true, Ordering::Release);
        }
        self.setup = None;
        self.result = None;
        self.retry = false;
        self.engine = Default::default();
    }

    fn current(&self, engine: &Rc<DualDeckEngine>) -> bool {
        std::ptr::eq(self.engine.as_ptr(), Rc::as_ptr(engine))
            && self.setup.as_ref().is_some_and(|s| s.current(engine))
    }
}

fn display(d: &StemDialog<'_>, state: i32) {
    d.set_probe_status(state);
    d.set_probe_details("".into());
    d.set_probe_key("".into());
}

impl AudioController {
    pub(super) fn invalidate_stem_probe(&self) {
        self.stems.borrow_mut().probe.reset();
        if let Some(ui) = self.ui.upgrade() {
            display(&ui.global::<StemDialog>(), 0);
        }
    }

    pub(super) fn wire_stem_probe(self: &Rc<Self>, d: &StemDialog<'_>) {
        let weak = Rc::downgrade(self);
        d.on_check_device(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<StemDialog>();
            let mut s = c.stems.borrow_mut();
            if let Some(task) = &s.probe.running {
                if task.cancel.load(Ordering::Acquire) && !s.probe.retry {
                    // A second explicit click after cancellation requests a
                    // fresh test as soon as the sole worker slot is free.
                    if s.policy.mode.permits_prepare() && s.job.is_none() {
                        s.probe.retry = true;
                        display(&d, 1);
                    }
                } else {
                    s.probe.reset();
                    display(&d, 0);
                }
                return;
            }
            if !s.policy.mode.permits_prepare() || s.job.is_some() || s.on_load.busy() {
                return;
            }
            let engine = c.engine.borrow();
            s.probe.reset();
            if engine.output_failed() {
                display(&d, 4);
                return;
            }
            let setup = Setup::capture(&engine);
            s.probe.setup = Some(setup.clone());
            s.probe.engine = Rc::downgrade(&engine);
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("stem-device-test".into())
                .spawn(move || {
                    let _ = tx.send(stem_probe::measure(setup, &stop));
                })
                .is_err()
            {
                s.probe.reset();
                display(&d, 8);
                return;
            }
            s.probe.running = Some(ProbeTask { cancel, rx });
            display(&d, 1);
        });
    }

    pub(super) fn poll_stem_probe(&self) {
        let mut state = self.stems.borrow_mut();
        let probe = &mut state.probe;
        if probe.setup.is_none() && probe.running.is_none() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<StemDialog>();
        if probe.setup.is_some() && !probe.current(&self.engine.borrow()) {
            probe.reset();
            display(&d, 9);
        }
        let Some(task) = &probe.running else { return };
        let reply = match task.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            other => other.ok().flatten(),
        };
        let cancelled = task.cancel.load(Ordering::Acquire);
        probe.running = None;
        if cancelled {
            if std::mem::take(&mut probe.retry) {
                drop(state);
                display(&d, 0);
                d.invoke_check_device();
            }
            return;
        }
        let Some(result) = reply else {
            probe.reset();
            display(&d, 8);
            return;
        };
        let code = match result.status {
            Status::Missing => 2,
            Status::Unverified => 3,
            Status::UnknownAudio => 4,
            Status::Incomplete => 5,
            Status::Slow => 6,
            Status::EvidenceRequired => 7,
        };
        d.set_probe_status(code);
        d.set_probe_details(result.details.as_str().into());
        d.set_probe_key(result.key.as_deref().unwrap_or("").into());
        probe.result = Some(result);
    }
}
