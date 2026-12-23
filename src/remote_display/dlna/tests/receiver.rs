//! Loopback renderer for both transport control and video delivery.
use super::*;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
fn request(stream: &mut TcpStream) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut buf = Vec::new();
    while !buf.ends_with(b"\r\n\r\n") {
        let mut b = [0];
        stream.read_exact(&mut b).unwrap();
        buf.push(b[0]);
        assert!(buf.len() < 8192);
    }
    let head = String::from_utf8(buf).unwrap();
    let len = head
        .lines()
        .filter_map(|s| s.split_once(':'))
        .find(|p| p.0.eq_ignore_ascii_case("content-length"))
        .unwrap()
        .1
        .trim()
        .parse::<usize>()
        .unwrap();
    let mut body = vec![0; len];
    stream.read_exact(&mut body).unwrap();
    String::from_utf8(body).unwrap()
}
fn reply(stream: &mut TcpStream, body: &str) {
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap()
}
#[test]
#[ignore = "uses the local FFmpeg installation, no TV"]
fn live_renderer() {
    let ip = Ipv4Addr::LOCALHOST;
    let control = TcpListener::bind((ip, 0)).unwrap();
    let addr = control.local_addr().unwrap();
    let join = thread::spawn(move || {
        let mut desc = control.accept().unwrap().0;
        let mut buf = [0; 4096];
        let n = desc.read(&mut buf).unwrap();
        assert!(buf[..n].starts_with(b"GET "));
        reply(&mut desc,"<root><device><friendlyName>Test</friendlyName><UDN>uuid:test</UDN><deviceType>urn:schemas-upnp-org:device:MediaRenderer:3</deviceType><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:3</serviceType><controlURL>/control</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:2</serviceType><controlURL>/manager</controlURL></service></serviceList></device></root>");
        let mut cm = control.accept().unwrap().0;
        assert!(request(&mut cm).contains("ConnectionManager:2"));
        reply(&mut cm, "<r><Sink>http-get:*:video/mp2t:*</Sink></r>");
        let mut stream = control.accept().unwrap().0;
        let xml = request(&mut stream);
        assert!(xml.contains("AVTransport:3"));
        let url = value(&xml, "CurrentURI").unwrap();
        assert!(xml.contains("SetAVTransportURI") && xml.contains("video/mp2t"));
        reply(&mut stream, "");
        let mut s = control.accept().unwrap().0;
        assert!(request(&mut s).contains("u:Play"));
        reply(&mut s, "");
        let client = client(ip).unwrap();
        let head = client.head(&url).send().unwrap();
        assert_eq!(head.status(), 200);
        let mut r = client.get(&url).send().unwrap();
        assert_eq!(r.headers()["content-type"], "video/mp2t");
        let mut packet = [0; 188 * 3];
        r.read_exact(&mut packet).unwrap();
        assert!(packet.as_chunks::<188>().0.iter().all(|p| p[0] == 0x47));
        let mut s = control.accept().unwrap().0;
        assert!(request(&mut s).contains("GetMediaInfo"));
        reply(&mut s, &format!("<r><CurrentURI>{url}</CurrentURI></r>"));
        let mut s = control.accept().unwrap().0;
        assert!(request(&mut s).contains("u:Stop"));
        reply(&mut s, "");
    });
    let device = Device {
        name: "Test".into(),
        local: ip,
        peer: ip,
        identity: "uuid:test".into(),
        protocol: Protocol::Dlna {
            control: Url::parse(&format!("http://{addr}/control")).unwrap(),
            urn: "urn:schemas-upnp-org:service:AVTransport:3".into(),
            description: Url::parse(&format!("http://{addr}/")).unwrap(),
        },
        mime: "video/mp2t",
    };
    let mut cast = Cast::start(device, Route::Direct).unwrap();
    let bytes = vec![128; 1280 * 720 * 3];
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(18));
        cast.frame(&bytes, (1280, 720));
        if let Ok(result) = cast.events.try_recv() {
            result.unwrap();
            break;
        }
        thread::sleep(Duration::from_millis(32));
    }
    drop(cast);
    let start = Instant::now();
    while !join.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(6));
        thread::sleep(Duration::from_millis(20))
    }
    join.join().unwrap()
}

#[test]
fn lg_delayed_source_failure_reports_716() {
    let addr = Ipv4Addr::LOCALHOST;
    let control = TcpListener::bind((addr, 0)).unwrap();
    let url = Url::parse(&format!("http://{}/", control.local_addr().unwrap())).unwrap();
    let tv = thread::spawn(move || {
        let mut s = control.accept().unwrap().0;
        assert!(request(&mut s).contains("SetAVTransportURI"));
        thread::sleep(Duration::from_millis(3200));
        let body = "<UPnPError><errorCode>716</errorCode></UPnPError>";
        write!(
            s,
            "HTTP/1.1 500 Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    let err = soap(&client(addr).unwrap(), &url, AV, "SetAVTransportURI", "").unwrap_err();
    tv.join().unwrap();
    assert!(err.contains("716"), "{err}");
}
