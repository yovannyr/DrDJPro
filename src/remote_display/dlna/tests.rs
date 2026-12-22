use super::*;
mod receiver;
#[test]
fn rejects_redirected_locations_and_audio_only() {
    let ip = Ipv4Addr::new(192, 168, 12, 4);
    let response = |url: &str| {
        location(
            format!("HTTP/1.1 200 OK\r\nLOCATION: {url}\r\n\r\n").as_bytes(),
            ip,
        )
    };
    assert!(response("http://192.168.12.4:1934/").is_some());
    for bad in [
        "http://127.0.0.1/",
        "http://192.168.12.5/",
        "http://other.test/",
        "file:///etc/hosts",
        "http://user@192.168.12.4/",
    ] {
        assert!(response(bad).is_none())
    }
    assert_eq!(
        video("http-get:*:audio/mpeg:*,http-get:*:image/jpeg:*"),
        None
    );
    assert_eq!(
        video("http-get:*:video/mpeg:*,http-get:*:video/MP2T:*"),
        Some("video/mp2t")
    );
}
#[test]
#[ignore = "explicit read-only discovery on the test LAN"]
fn list_displays() {
    let devices = discover().unwrap();
    for d in &devices {
        println!("{}", d.label())
    }
}
