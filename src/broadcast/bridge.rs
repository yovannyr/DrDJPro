use crate::recording::Feed;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
/// The public stream key enters the encoder through its private stdin. A one-use
/// loopback HTTP input carries only captured stereo PCM; it has no network-facing bind.
pub(super) struct Bridge {
    pub url: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Bridge {
    pub fn start(feed: Arc<Feed>, lost: Arc<AtomicU64>) -> Result<Self, String> {
        let listener =
            TcpListener::bind(("127.0.0.1", 0)).map_err(|_| "Local encoder input unavailable.")?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|_| "Secure randomness unavailable.")?;
        let path = format!(
            "/{}",
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let url = format!(
            "http://{}{}",
            listener.local_addr().map_err(|e| e.to_string())?,
            path
        );
        let stop = Arc::new(AtomicBool::new(false));
        let end = stop.clone();
        let handle = thread::Builder::new()
            .name("broadcast-master-pcm".into())
            .spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(20);
                while !end.load(Ordering::Acquire) && Instant::now() < deadline {
                    match listener.accept() {
                        Ok((mut socket, peer)) if peer.ip().is_loopback() => {
                            if handshake(&mut socket, &path).is_err() {
                                continue;
                            }
                            while feed.frames.pop().is_some() {}
                            feed.overflow.store(false, Ordering::Release);
                            feed.select(3);
                            let mut buf = Vec::with_capacity(8192);
                            while !end.load(Ordering::Acquire) {
                                buf.clear();
                                while buf.len() < 8192 {
                                    let Some(frame) = feed.frames.pop() else {
                                        break;
                                    };
                                    for value in frame {
                                        buf.extend(value.to_le_bytes());
                                    }
                                }
                                if feed.overflow.swap(false, Ordering::AcqRel) {
                                    lost.fetch_add(1, Ordering::Relaxed);
                                }
                                if buf.is_empty() {
                                    thread::sleep(Duration::from_millis(3));
                                } else if socket.write_all(&buf).is_err() {
                                    break;
                                }
                            }
                            feed.close();
                            return;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5))
                        }
                        _ => break,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            url,
            stop,
            handle: Some(handle),
        })
    }
}
fn handshake(socket: &mut TcpStream, path: &str) -> std::io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_millis(300)))?;
    socket.set_write_timeout(Some(Duration::from_millis(450)))?;
    let mut request = Vec::with_capacity(1024);
    let mut bytes = [0; 512];
    let end = Instant::now() + Duration::from_millis(500);
    while request.len() < 8192 && Instant::now() < end {
        let n = socket.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        request.extend_from_slice(&bytes[..n]);
        if request.windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
    }
    if !request.starts_with(format!("GET {path} HTTP/1.").as_bytes())
        || !request.windows(4).any(|s| s == b"\r\n\r\n")
    {
        return Err(std::io::Error::other("Unrecognized encoder input."));
    }
    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
