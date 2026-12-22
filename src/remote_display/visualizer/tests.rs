use super::*;
use std::time::Duration;

#[test]
fn stable_order_wraparound_resume_and_invalid_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Selection {
        folder: Some(dir.path().into()),
        ..Default::default()
    };
    let flag = AtomicBool::new(false);
    assert!(s.load(&flag, |_, _| Ok(Ok(()))).is_err());
    for name in ["Z.milk", "A.MILK", "B.milk", "wrong.txt"] {
        fs::write(dir.path().join(name), format!("[preset00]\nname={name}")).unwrap();
    }
    fs::write(dir.path().join("C.milk"), "bad").unwrap();
    let select = |s: &Selection| {
        s.load(&flag, |text, _| {
            if text.contains("B.milk") {
                Ok(Err("broken shader".into()))
            } else {
                Ok(Ok(()))
            }
        })
        .unwrap()
    };
    let a = dir.path().join("A.MILK");
    let z = dir.path().join("Z.milk");
    assert_eq!(select(&s), a);
    s.current = Some(a.clone());
    s.direction = Direction::Previous;
    assert_eq!(select(&s), z);
    s.direction = Direction::Next;
    assert_eq!(select(&s), z);
    s.current = Some(z.clone());
    assert_eq!(select(&s), a);
    s.direction = Direction::Resume;
    assert_eq!(select(&s), z);
    let mut attempts = vec![];
    assert!(s
        .load(&flag, |text, _| {
            attempts.push(text.to_string());
            Ok(Err("failed".into()))
        })
        .is_err());
    assert_eq!(attempts.len(), 3);
    let mut count = 0;
    let err = s.load(&flag, |_, _| {
        count += 1;
        if count == 1 {
            Err("lost".into())
        } else {
            Ok(Ok(()))
        }
    });
    assert_eq!(err.unwrap_err(), "lost");
    assert_eq!(count, 1);
    attempts.sort();
    attempts.dedup();
    assert_eq!(attempts.len(), 3);
    fs::remove_file(z).unwrap();
    assert_eq!(select(&s), a);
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
            folder: Some(dir.path().into()),
            ..Default::default()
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
