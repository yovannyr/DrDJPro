//! One lazy thread for both explicit preparation and qualified automatic
//! inference. Model creation, retention and destruction all stay off the UI.
use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    time::{Duration, Instant},
};

#[cfg(feature = "ml-import")]
pub(super) use drdjpro_ui_spike::prepared_stems::PreviewSession as Session;
#[cfg(not(feature = "ml-import"))]
#[derive(Default)]
pub(super) struct Session;

const IDLE: Duration = Duration::from_secs(60);

type Run<S> = Box<dyn FnOnce(&mut S) -> bool + Send>;

enum Command<S> {
    Run(Run<S>),
    Clear,
}

#[derive(Default)]
pub(super) struct ModelWorker<S = Session> {
    tx: Option<SyncSender<Command<S>>>,
    clear_pending: bool,
}

impl<S: Default + 'static> ModelWorker<S> {
    // At most one outstanding job (the controller owns the only receiver).
    // Reserve room for a reset both before and after that one job.
    pub(super) fn submit(
        &mut self,
        job: impl FnOnce(&mut S) -> bool + Send + 'static,
    ) -> Result<(), String> {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::sync_channel(3);
            std::thread::Builder::new()
                .name("stem-separation".into())
                .spawn(move || serve(rx, IDLE))
                .map_err(|e| e.to_string())?;
            self.tx = Some(tx);
        }
        let tx = self.tx.as_ref().ok_or("Stem worker stopped.")?;
        if tx.try_send(Command::Run(Box::new(job))).is_err() {
            self.tx = None;
            return Err("Stem worker stopped.".into());
        }
        self.clear_pending = false;
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        if !self.clear_pending {
            if let Some(tx) = &self.tx {
                if tx.try_send(Command::Clear).is_err() {
                    self.tx = None;
                }
            }
            self.clear_pending = true;
        }
    }
}

fn serve<S: Default>(rx: Receiver<Command<S>>, idle: Duration) {
    let mut retained = None;
    loop {
        let next = if retained.is_some() {
            rx.recv_timeout(idle)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match next {
            Ok(Command::Run(job)) => {
                let mut session = retained
                    .take()
                    .filter(|(_, when): &(S, Instant)| when.elapsed() < idle)
                    .map(|(model, _)| model)
                    .unwrap_or_default();
                // The reply sender is owned by this one command. On unwind
                // the controller sees a disconnect. Never reuse that session
                // or retry the failed work, but keep the next command viable.
                retained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    job(&mut session).then(|| (session, Instant::now()))
                }))
                .ok()
                .flatten();
            }
            Ok(Command::Clear) | Err(RecvTimeoutError::Timeout) => retained = None,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{rc::Rc, thread};
    #[derive(Default)]
    struct Mock {
        // A non-Send model, like any thread-affine runtime.
        count: Rc<usize>,
        retired: Option<mpsc::Sender<thread::ThreadId>>,
    }
    impl Drop for Mock {
        fn drop(&mut self) {
            if let Some(tx) = &self.retired {
                let _ = tx.send(thread::current().id());
            }
        }
    }

    #[test]
    fn model_reuse_is_local_and_cancel_or_invalidation_forces_cold() {
        let mut worker = ModelWorker::<Mock>::default();
        let run = |worker: &mut ModelWorker<Mock>, keep: bool| {
            let (tx, rx) = mpsc::channel();
            worker
                .submit(move |session| {
                    *Rc::make_mut(&mut session.count) += 1;
                    tx.send((*session.count, thread::current().id())).unwrap();
                    keep
                })
                .unwrap();
            rx.recv_timeout(Duration::from_secs(5)).unwrap()
        };
        let (first, id) = run(&mut worker, true);
        assert_ne!(thread::current().id(), id);
        assert_eq!(first, 1);
        assert_eq!(run(&mut worker, false), (2, id));
        assert_eq!(run(&mut worker, true), (1, id));
        for _ in 0..10 {
            worker.clear();
        }
        assert_eq!(run(&mut worker, true), (1, id));
    }

    #[test]
    fn a_panicking_command_disconnects_its_reply_and_next_job_is_cold() {
        let mut worker = ModelWorker::<Mock>::default();
        let (tx, rx) = mpsc::channel::<()>();
        let (retire, retired) = mpsc::channel();
        worker
            .submit(move |session| {
                let _held_reply = tx;
                *Rc::make_mut(&mut session.count) = 42;
                session.retired = Some(retire);
                panic!("simulated inference failure");
            })
            .unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected)
        );
        // Submit immediately, even while the failed session is unwinding.
        let (tx, rx) = mpsc::channel();
        worker
            .submit(move |session| {
                tx.send((*session.count, thread::current().id())).unwrap();
                false
            })
            .unwrap();
        let thread_id = retired.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            (0, thread_id)
        );
    }

    #[test]
    fn idle_worker_destroys_model_off_ui_before_another_request() {
        let (tx, rx) = mpsc::sync_channel(3);
        let handle = thread::spawn(move || serve::<Mock>(rx, Duration::from_millis(10)));
        let (dropped, events) = mpsc::channel();
        tx.send(Command::Run(Box::new(move |session| {
            session.retired = Some(dropped);
            true
        })))
        .unwrap();
        assert_eq!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            handle.thread().id()
        );
        drop(tx);
        handle.join().unwrap();
    }
}
