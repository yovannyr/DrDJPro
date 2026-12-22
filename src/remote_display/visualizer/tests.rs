use super::*;
use std::time::Duration;

use std::fs;
#[test]
fn exact_file_parent_and_rejection_without_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("A.MILK");
    let s = Selection {
        current: Some(path.clone()),
    };
    let flag = AtomicBool::new(false);
    fs::write(dir.path().join("other.milk"), ORBIT).unwrap();
    assert!(s.load(&flag, |_, _| panic!()).is_err());
    fs::write(&path, "bad").unwrap();
    assert!(s.load(&flag, |_, _| panic!()).is_err());
    fs::write(&path, ORBIT).unwrap();
    assert_eq!(
        s.load(&flag, |_, parent| {
            assert_eq!(parent, dir.path());
            Ok(Err("shader".into()))
        })
        .unwrap_err(),
        "shader"
    );
    assert_eq!(s.load(&flag, |_, _| Ok(Ok(()))).unwrap(), path);
}

struct Fake;
impl Backend for Fake {
    fn create() -> Result<Self, String> {
        Ok(Self)
    }
    fn load_selection(&mut self, s: &Selection, flag: &AtomicBool) -> Result<PathBuf, String> {
        s.load(flag, |data, _| {
            assert!(data.starts_with("[preset00]"));
            Ok(Ok(()))
        })
    }
    fn draw(&mut self, job: &Job, rgb: &mut Vec<u8>) -> Result<(), String> {
        if job.pcm.is_empty() {
            return Err("context lost".into());
        }
        rgb.extend_from_slice(&[42, 0, 0]);
        Ok(())
    }
}

#[test]
fn new_request_recovers_after_context_loss() {
    let mut worker = Worker::spawn::<Fake>().unwrap();
    let receive = |worker: &mut Worker| {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(frame) = worker.poll().unwrap() {
                return frame;
            }
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
    };
    assert!(worker.ready());
    for request in 0..3 {
        let id = RequestId {
            session: 55,
            request,
        };
        worker
            .submit(
                id,
                (1, 1),
                Selection::default(),
                if request == 1 { vec![] } else { vec![0., 0.] },
            )
            .unwrap();

        let frame = receive(&mut worker);
        assert_eq!(frame.id, id);
        assert_eq!(frame.size, (1, 1));
        if request == 1 {
            assert_eq!(frame.preset.unwrap_err(), "context lost");
            assert!(frame.rgb.is_empty());
        } else {
            assert_eq!(frame.preset.unwrap(), PathBuf::from("DrDJ - Orbit.milk"));
            assert_eq!(frame.rgb, [42, 0, 0]);
            worker.recycle(frame.rgb);
        }
    }
}

#[test]
fn cancelling_a_blocked_load_discards_remaining_candidates_and_draw() {
    use std::sync::{atomic::AtomicUsize, Mutex};
    static CHANNEL: Mutex<Option<(mpsc::Sender<()>, Receiver<()>)>> = Mutex::new(None);
    static ATTEMPTS: AtomicUsize = AtomicUsize::new(0);
    struct Blocking;
    impl Backend for Blocking {
        fn create() -> Result<Self, String> {
            Ok(Self)
        }
        fn load_selection(&mut self, s: &Selection, token: &AtomicBool) -> Result<PathBuf, String> {
            s.load(token, |_, path| {
                if path.as_os_str().is_empty() {
                    return Ok(Ok(()));
                }
                ATTEMPTS.fetch_add(1, Ordering::Relaxed);
                let (started, release) = CHANNEL.lock().unwrap().take().unwrap();
                started.send(()).unwrap();
                release.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(Err("rejected".into()))
            })
        }
        fn draw(&mut self, job: &Job, _: &mut Vec<u8>) -> Result<(), String> {
            assert_eq!(job.id.request, 2);
            Ok(())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    for file in ["a.milk", "b.milk"] {
        fs::write(dir.path().join(file), ORBIT).unwrap();
    }
    let (a, b) = mpsc::channel();
    let (c, d) = mpsc::channel();
    *CHANNEL.lock().unwrap() = Some((a, d));
    let mut w = Worker::spawn::<Blocking>().unwrap();
    let id = |request| RequestId {
        session: 1,
        request,
    };
    w.submit(
        id(1),
        (1, 1),
        Selection {
            current: Some(dir.path().join("a.milk")),
        },
        vec![],
    )
    .unwrap();
    b.recv_timeout(Duration::from_secs(5)).unwrap();
    w.stop();
    assert!(w.ready());
    assert_eq!(w.draw_average, Duration::ZERO);
    w.submit(id(2), (1, 1), Selection::default(), vec![])
        .unwrap();
    c.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(frame) = w.poll().unwrap() {
            assert_eq!(frame.id, id(2));
            assert!(frame.preset.is_ok());
            break;
        }
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(ATTEMPTS.load(Ordering::Relaxed), 1);
}
