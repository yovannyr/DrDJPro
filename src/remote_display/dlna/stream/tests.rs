use super::*;

/// A frame that is already older than the 28ms throttle window must be evicted
/// from the bounded queue when `Cast::frame` delivers a full 1280x720 RGB frame.
#[test]
fn stale_queued_frame_is_replaced_by_cast_frame() {
    let frames: Frames = Arc::new(ArrayQueue::new(1));
    let (_tx, rx) = mpsc::channel();

    let mut cast = Cast {
        frames: Arc::clone(&frames),
        stop: Arc::new(AtomicBool::new(false)),
        last: Instant::now() - Duration::from_millis(60),
        events: rx,
    };

    // Seed the window with a stale frame that is far too small to be current.
    let stale = vec![7u8; 16];
    frames
        .push((Instant::now() - Duration::from_millis(250), stale))
        .expect("seed stale frame");
    assert_eq!(frames.len(), 1);

    let fresh = vec![9u8; FRAME];
    cast.frame(&fresh, (1280, 720));

    assert_eq!(
        frames.len(),
        1,
        "stale frame must be replaced, not appended"
    );
    let (stamp, bytes) = frames.pop().expect("queued frame");
    assert_eq!(bytes, fresh);
    assert_eq!(stamp, cast.last);
}

/// The HLS playlist and its segment are served over a loopback connection for
/// peer 127.0.0.2 while the service never records a `seen` heartbeat.
#[test]
fn hls_playlist_and_segment_are_probed_from_localhost() {
    let segment: Vec<u8> = (0..512u32).map(|i| (i % 251) as u8).collect();
    let segments: Segments = Arc::new(Mutex::new(VecDeque::new()));
    segments
        .lock()
        .expect("segments")
        .push_back((1, Arc::new(segment.clone())));

    let service = Service {
        peer: Ipv4Addr::new(127, 0, 0, 2),
        probe: Some(Ipv4Addr::LOCALHOST),
        path: "/token/".to_string(),
        segments,
        stop: Arc::new(AtomicBool::new(false)),
        mime: "application/vnd.apple.mpegurl",
        hls: true,
        seen: Mutex::new(None),
    };

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    listener.set_nonblocking(true).unwrap();
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .expect("blocking client");

    let service = Arc::new(service);
    let server = service.clone();
    let worker = thread::spawn(move || server.listen(listener));
    struct Shutdown(Stop);
    impl Drop for Shutdown {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let shutdown = Shutdown(service.stop.clone());
    let playlist_resp = client
        .get(format!("http://{}/token/live.m3u8", addr))
        .send()
        .expect("playlist request");
    assert!(playlist_resp.status().is_success());
    let body = playlist_resp.text().expect("playlist body");
    assert!(body.contains("#EXTM3U"));
    assert!(body.contains("1.ts"));

    let segment_resp = client
        .get(format!("http://{}/token/1.ts", addr))
        .send()
        .expect("segment request");
    assert!(segment_resp.status().is_success());
    assert_eq!(
        segment_resp.bytes().expect("segment bytes").to_vec(),
        segment
    );

    drop(shutdown);
    worker.join().unwrap();

    assert!(
        service.seen.lock().expect("seen").is_none(),
        "loopback probing must not mark the peer as seen"
    );
}
