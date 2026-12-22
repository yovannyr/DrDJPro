//! Explicitly paired, single-viewer HTTP output for a trusted private network.
//! No audio, filesystem access, cross-origin API, discovery multicast or remote control.
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
const PAGE: &str = r#"<!doctype html><meta name="viewport" content="width=device-width"><title>DrDJ Pro</title>
<style>body{margin:0;background:black;color:white;text-align:center;font:6vw sans-serif;cursor:none}img{position:absolute;inset:0;width:100%;height:100%;object-fit:contain;background:black}</style>
<p>DrDJ Pro<br>CODE</p><img hidden><script>
var i=document.querySelector('img'),p=document.querySelector('p'),last=0;
document.onclick=function(){if(document.documentElement.requestFullscreen)document.documentElement.requestFullscreen()};
function tick(){var x=new XMLHttpRequest();x.open('GET','/frame/TOKEN');x.responseType='blob';x.timeout=1300;
var start=Date.now();x.onloadend=function(){
if(x.status!==200){if(x.status===204)i.hidden=true;setTimeout(tick,350);return}
var url=URL.createObjectURL(x.response),next=new Image();
function done(){URL.revokeObjectURL(url);setTimeout(tick,42)}
next.onerror=done;next.onload=function(){
if(Date.now()-start<1800){last=Date.now();i.replaceWith(next);i=next;p.hidden=true}done()};next.src=url};x.send()}
setInterval(function(){if(Date.now()-last>1800)i.hidden=true},200);tick()
</script>"#;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub label: String,
    key: u128,
}
struct Guest {
    screen: Screen,
    peer: Ipv4Addr,
    seen: Instant,
}
#[derive(Default)]
struct State {
    guests: Vec<Guest>,
    active: Option<u128>,
    picture: Option<(Instant, Arc<Vec<u8>>)>,
}
impl State {
    fn expire(&mut self) {
        self.guests
            .retain(|g| g.seen.elapsed() < Duration::from_secs(5));
        if !self
            .guests
            .iter()
            .any(|g| Some(g.screen.key) == self.active)
        {
            self.active = None;
            self.picture = None;
        }
    }
}
pub struct Lan {
    pub address: SocketAddr,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}
impl Drop for Lan {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.choose(None);
    }
}
impl Lan {
    pub fn start() -> io::Result<Self> {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        // Route lookup only. UDP connect sends no datagram.
        s.connect((Ipv4Addr::new(192, 168, 0, 1), 9))?;
        let SocketAddr::V4(addr) = s.local_addr()? else {
            return Err(io::Error::other("IPv4"));
        };
        if !addr.ip().is_private() {
            return Err(io::Error::other("Private IPv4 required"));
        }
        Self::bind(*addr.ip())
    }
    fn bind(ip: Ipv4Addr) -> io::Result<Self> {
        let listener = TcpListener::bind((ip, 0))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let server = Self {
            address,
            state: state.clone(),
            stop: stop.clone(),
        };
        thread::Builder::new()
            .name("visual-lan".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut s, SocketAddr::V4(peer)))
                            if peer.ip().is_private() || peer.ip().is_loopback() =>
                        {
                            let _ = serve(&mut s, address, *peer.ip(), &state, &stop);
                        }
                        _ => thread::sleep(Duration::from_millis(6)),
                    }
                }
            })?;
        Ok(server)
    }
    pub fn screens(&self) -> Vec<Screen> {
        let mut s = self.state.lock().unwrap();
        s.expire();
        s.guests.iter().map(|g| g.screen.clone()).collect()
    }
    pub fn choose(&self, target: Option<&Screen>) -> bool {
        let mut s = self.state.lock().unwrap();
        s.expire();
        s.picture = None;
        s.active = target
            .filter(|t| s.guests.iter().any(|g| &g.screen == *t))
            .map(|t| t.key);
        s.active.is_some()
    }
    pub fn selected(&self) -> Option<Screen> {
        let mut s = self.state.lock().unwrap();
        s.expire();
        s.guests
            .iter()
            .find(|g| Some(g.screen.key) == s.active)
            .map(|g| g.screen.clone())
    }
    pub fn publish(&self, target: &Screen, frame: Vec<u8>) {
        let mut s = self.state.lock().unwrap();
        if s.active == Some(target.key) {
            s.picture = Some((Instant::now(), Arc::new(frame)));
        }
    }
}
fn serve(
    s: &mut TcpStream,
    address: SocketAddr,
    peer: Ipv4Addr,
    state: &Mutex<State>,
    stop: &AtomicBool,
) -> io::Result<()> {
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_millis(300)))?;
    s.set_write_timeout(Some(Duration::from_millis(450)))?;
    let start = Instant::now();
    let mut buf = [0; 4096];
    let mut len = 0;
    while !buf[..len].ends_with(b"\r\n\r\n") {
        if start.elapsed() > Duration::from_millis(400) || stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let n = s.read(&mut buf[len..])?;
        if n == 0 {
            return Ok(());
        }
        len += n;
    }
    let Ok(req) = std::str::from_utf8(&buf[..len]) else {
        return Ok(());
    };
    let mut lines = req.lines();
    let Some(path) = lines
        .next()
        .and_then(|l| l.strip_prefix("GET "))
        .and_then(|l| l.strip_suffix(" HTTP/1.1"))
    else {
        return Ok(());
    };
    let hosts: Vec<_> = lines
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
        .map(|(_, v)| v.trim())
        .collect();
    if hosts != [address.to_string()] {
        return Ok(());
    }
    let (status, mime, data) = {
        let mut st = state.lock().unwrap();
        st.expire();
        if path == "/" && st.guests.len() < 12 {
            let key = rand::random::<u128>();
            let code = format!("{:06}", key % 1000000);
            if st
                .guests
                .iter()
                .any(|g| g.screen.key % 1000000 == key % 1000000)
            {
                return Ok(());
            }
            st.guests.push(Guest {
                screen: Screen {
                    key,
                    label: format!("LAN · {peer} · {code}"),
                },
                peer,
                seen: Instant::now(),
            });
            (
                "200 OK",
                "text/html",
                Arc::new(
                    PAGE.replace("TOKEN", &format!("{key:032x}"))
                        .replace("CODE", &code)
                        .into_bytes(),
                ),
            )
        } else {
            let Some(key) = path
                .strip_prefix("/frame/")
                .and_then(|v| u128::from_str_radix(v, 16).ok())
            else {
                return Ok(());
            };
            let Some(g) = st
                .guests
                .iter_mut()
                .find(|g| g.peer == peer && g.screen.key == key)
            else {
                return Ok(());
            };
            g.seen = Instant::now();
            if let Some((_, frame)) = st.picture.as_ref().filter(|(time, _)| {
                st.active == Some(key) && time.elapsed() < Duration::from_secs(1)
            }) {
                ("200 OK", "image/jpeg", frame.clone())
            } else {
                ("204 No Content", "text/plain", Arc::new(vec![]))
            }
        }
    };
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    write!(s,"HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n",data.len())?;
    s.write_all(&data)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_only() {
        let server = Lan::bind(Ipv4Addr::LOCALHOST).unwrap();
        let get = |path: &str| {
            let mut s = TcpStream::connect(server.address).unwrap();
            thread::sleep(Duration::from_millis(55));
            write!(s, "GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", server.address).unwrap();
            let mut result = String::new();
            s.read_to_string(&mut result).unwrap();
            result
        };
        let page = get("/");
        assert!(page.contains("DrDJ Pro"));
        let a = server.screens()[0].clone();
        get("/");
        let b = server.screens()[1].clone();
        let read = |s: &Screen| get(&format!("/frame/{:032x}", s.key));
        assert!(read(&a).contains("204 No Content"));
        assert!(server.choose(Some(&a)));
        server.publish(&a, vec![65; 512 * 1024]);
        assert!(read(&a).ends_with(&"A".repeat(512 * 1024)));
        server.publish(&a, b"live".to_vec());
        assert!(read(&a).ends_with("live"));
        assert!(!read(&b).ends_with("live"));
        server.choose(Some(&b));
        server.publish(&a, b"old".to_vec());
        assert!(!read(&b).ends_with("old"));
        server.choose(None);
        assert!(read(&a).contains("204 No Content"));
        assert!(get("/../").is_empty());
        assert!(get("/frame/1").is_empty());
        server.choose(Some(&a));
        server.state.lock().unwrap().guests[0].seen -= Duration::from_secs(6);
        assert!(server.selected().is_none());
        let flag = server.stop.clone();
        drop(server);
        assert!(flag.load(Ordering::Acquire));
    }
}
