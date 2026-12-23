//! SSDP discovery and UPnP AVTransport control. Only the operator's explicit
//! Send action starts a receiver-specific, short-lived HTTP video source.
mod stream;
use reqwest::blocking::Client;
use std::{
    collections::HashSet,
    io::Read,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
pub(super) use stream::{Cast, Route};
use url::Url;
const AV: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const CM: &str = "urn:schemas-upnp-org:service:ConnectionManager:1";
const MAX_XML: u64 = 256 * 1024;
type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Device {
    pub name: String,
    identity: String,
    pub peer: Ipv4Addr,
    local: Ipv4Addr,
    protocol: Protocol,
    mime: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Protocol {
    Dlna {
        control: Url,
        urn: String,
        description: Url,
    },
    AirPlay(u16),
    GoogleCast,
}
impl Device {
    pub fn label(&self) -> String {
        let kind = match self.protocol {
            Protocol::Dlna { .. } => "DLNA",
            Protocol::AirPlay(_) => "AirPlay",
            Protocol::GoogleCast => "Google Cast",
        };
        format!("{} · {kind} · {}", self.name, self.peer)
    }
}
fn interfaces() -> Result<Vec<if_addrs::Ifv4Addr>> {
    let nets: Vec<_> = if_addrs::get_if_addrs()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) if a.ip.is_private() && !a.netmask.is_unspecified() => Some(a),
            _ => None,
        })
        .collect();
    if nets.is_empty() {
        return Err("No private IPv4 network".into());
    }
    Ok(nets)
}
fn local_to(n: &if_addrs::Ifv4Addr, peer: Ipv4Addr) -> bool {
    peer.is_private()
        && peer != n.ip
        && (u32::from(peer) & u32::from(n.netmask)) == (u32::from(n.ip) & u32::from(n.netmask))
}
fn client(ip: Ipv4Addr) -> Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .local_address(IpAddr::V4(ip))
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|e| e.to_string())
}
fn fetch(request: reqwest::blocking::RequestBuilder) -> Result<String> {
    let response = request.send().map_err(|e| {
        if e.is_timeout() {
            "Timeout".to_owned()
        } else {
            e.to_string()
        }
    })?;
    let status = response.status();
    let mut body = String::new();
    response
        .take(MAX_XML + 1)
        .read_to_string(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() > MAX_XML as usize {
        return Err("DLNA: oversized response".into());
    }
    if !status.is_success() {
        if value(&body, "errorCode").as_deref() == Some("716") {
            return Err("716 · TV cannot reach video source".into());
        }
        return Err(format!("HTTP {status}"));
    }
    Ok(body)
}
fn same_device(url: &Url, ip: Ipv4Addr) -> bool {
    url.scheme() == "http"
        && url.host() == Some(url::Host::Ipv4(ip))
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}
fn location(packet: &[u8], peer: Ipv4Addr) -> Option<Url> {
    if !peer.is_private() {
        return None;
    }
    let mut lines = std::str::from_utf8(packet).ok()?.lines();
    if !lines.next()?.starts_with("HTTP/1.1 200 ") {
        return None;
    }
    let path = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("location"))?
        .1
        .trim();
    let url = Url::parse(path).ok()?;
    same_device(&url, peer).then_some(url)
}
fn soap(c: &Client, url: &Url, service: &str, action: &str, args: &str) -> Result<String> {
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{service}">{args}</u:{action}></s:Body></s:Envelope>"#
    );
    let request = c.post(url.clone());
    // Some TVs probe the stream for five seconds before returning fault 716.
    let request = if action == "SetAVTransportURI" {
        request.timeout(Duration::from_secs(9))
    } else {
        request
    };
    fetch(
        request
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header("SOAPAction", format!("\"{service}#{action}\""))
            .body(body),
    )
    .map_err(|e| format!("DLNA {action}: {e}"))
}
fn field<'a>(node: roxmltree::Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|c| c.has_tag_name(tag))?
        .text()
        .map(str::trim)
}
fn value(xml: &str, tag: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name(tag))?
        .text()
        .map(|s| s.trim().to_owned())
}
fn video(sink: &str) -> Option<&'static str> {
    ["video/mp2t", "video/mpeg"].into_iter().find(|mime| {
        sink.split(',').any(|p| {
            let mut fields = p.trim().split(':');
            fields
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("http-get"))
                && fields.nth(1).is_some_and(|s| s.eq_ignore_ascii_case(mime))
        })
    })
}
fn describe(c: &Client, local: Ipv4Addr, peer: Ipv4Addr, base: &Url) -> Option<Device> {
    if !same_device(base, peer) {
        return None;
    }
    let description = base.clone();
    let text = fetch(c.get(base.clone())).ok()?;
    let doc = roxmltree::Document::parse(&text).ok()?;
    let base = field(doc.root_element(), "URLBase")
        .map_or_else(|| Some(base.clone()), |v| Url::parse(v).ok())?;
    if !same_device(&base, peer) {
        return None;
    }
    let dev = doc.descendants().find(|n| {
        n.has_tag_name("device")
            && field(*n, "deviceType")
                .is_some_and(|v| v.starts_with("urn:schemas-upnp-org:device:MediaRenderer:"))
    })?;
    let name: String = field(dev, "friendlyName")?
        .chars()
        .filter(|c| !c.is_control())
        .take(96)
        .collect();
    let services = dev.children().find(|n| n.has_tag_name("serviceList"))?;
    let service = |id: &str| {
        let prefix = id.strip_suffix('1')?;
        services.children().find_map(|n| {
            let urn = field(n, "serviceType")?;
            let version = urn.strip_prefix(prefix)?.parse::<u8>().ok()?;
            if version == 0 {
                return None;
            }
            let url = base.join(field(n, "controlURL")?).ok()?;
            same_device(&url, peer).then_some((url, format!("{prefix}{version}")))
        })
    };
    let (control, urn) = service(AV)?;
    let (cm, cm_urn) = service(CM)?;
    let protocols = soap(c, &cm, &cm_urn, "GetProtocolInfo", "").ok()?;
    let mime = video(&value(&protocols, "Sink")?)?;
    Some(Device {
        name,
        identity: field(dev, "UDN")?.to_owned(),
        local,
        peer,
        protocol: Protocol::Dlna {
            control,
            urn,
            description,
        },
        mime,
    })
}
fn mdns(nets: &[if_addrs::Ifv4Addr]) -> Vec<Device> {
    use mdns_sd::{ServiceDaemon, ServiceEvent};
    let Ok(d) = ServiceDaemon::new() else {
        return vec![];
    };
    let mut found = vec![];
    if d.disable_interface(mdns_sd::IfKind::All).is_err() {
        let _ = d.shutdown();
        return found;
    }
    for net in nets {
        let _ = d.enable_interface(IpAddr::V4(net.ip));
    }
    let services = ["_googlecast._tcp.local.", "_airplay._tcp.local."];
    let channels = services.map(|s| d.browse(s).ok());
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        for (i, ch) in channels.iter().enumerate() {
            let Some(ch) = ch else { continue };
            let Ok(ServiceEvent::ServiceResolved(info)) =
                ch.recv_timeout(Duration::from_millis(70))
            else {
                continue;
            };
            let protocol = if i == 0 {
                let flags = info
                    .get_property_val_str("ca")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or_default();
                if flags & 1 == 0 || info.get_port() != 8009 {
                    continue;
                }
                Protocol::GoogleCast
            } else {
                let flags = info
                    .get_property_val_str("features")
                    .and_then(|s| s.split(',').next())
                    .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
                    .unwrap_or_default();
                if flags & 1 == 0 || info.get_port() < 1024 {
                    continue;
                }
                Protocol::AirPlay(info.get_port())
            };
            let name: String = info
                .get_property_val_str("fn")
                .unwrap_or_else(|| {
                    info.get_fullname()
                        .trim_end_matches(services[i])
                        .trim_end_matches('.')
                })
                .chars()
                .filter(|c| !c.is_control())
                .take(96)
                .collect();
            for peer in info.get_addresses_v4() {
                if let Some(n) = nets.iter().find(|n| local_to(n, peer)) {
                    let device = Device {
                        name: name.clone(),
                        identity: info
                            .get_property_val_str(if i == 0 { "id" } else { "deviceid" })
                            .unwrap_or_else(|| info.get_fullname())
                            .to_owned(),
                        peer,
                        local: n.ip,
                        protocol: protocol.clone(),
                        mime: "application/vnd.apple.mpegurl",
                    };
                    if found.len() < 32 && !found.contains(&device) {
                        found.push(device)
                    }
                }
            }
        }
        if channels.iter().all(Option::is_none) {
            break;
        }
    }
    let _ = d.shutdown();
    found
}
fn discover() -> Result<Vec<Device>> {
    let nets = interfaces()?;
    let mut devices = vec![];
    let sockets:Vec<_>=nets.iter().filter_map(|n|{
        let socket=UdpSocket::bind((n.ip,0)).ok()?;
        socket.set_nonblocking(true).ok()?;
        for service in ["urn:schemas-upnp-org:device:MediaRenderer:1",AV]{
            let packet=format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {service}\r\n\r\n");
            let _=socket.send_to(packet.as_bytes(),"239.255.255.250:1900");
        }
        Some((n,socket))
    }).collect();
    let start = Instant::now();
    let mut candidates = HashSet::new();
    let mut packet = [0; 8192];
    let mut other = vec![];
    thread::scope(|scope| {
        scope.spawn(|| other = mdns(&nets));
        while start.elapsed() < Duration::from_millis(2500) && candidates.len() < 32 {
            for (n, socket) in &sockets {
                if let Ok((len, SocketAddr::V4(peer))) = socket.recv_from(&mut packet) {
                    if local_to(n, *peer.ip()) {
                        if let Some(url) = location(&packet[..len], *peer.ip()) {
                            candidates.insert((n.ip, *peer.ip(), url));
                        }
                    }
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    });
    for (local, peer, base) in candidates {
        if start.elapsed() > Duration::from_secs(10) {
            break;
        }
        if let Some(dev) = describe(&client(local)?, local, peer, &base) {
            if !devices.contains(&dev) {
                devices.push(dev)
            }
        }
    }
    devices.extend(other);
    devices.sort_by_key(|d| d.peer);
    Ok(devices)
}
pub(super) type Search = mpsc::Receiver<Result<Vec<Device>>>;
pub(super) fn search() -> Result<Search> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("visual-discovery".into())
        .spawn(move || {
            let _ = tx.send(discover());
        })
        .map_err(|e| e.to_string())?;
    Ok(rx)
}

impl Device {
    fn verify(&self) -> Result<()> {
        let same = match &self.protocol {
            Protocol::Dlna { description, .. } => {
                describe(&client(self.local)?, self.local, self.peer, description).as_ref()
                    == Some(self)
            }
            _ => mdns(&interfaces()?).contains(self),
        };
        if same {
            Ok(())
        } else {
            Err("Display changed · refresh displays".into())
        }
    }
    fn action(&self, c: &Client, action: &str, args: &str) -> Result<String> {
        let Protocol::Dlna {
            control: url, urn, ..
        } = &self.protocol
        else {
            return Err("Not DLNA".into());
        };
        soap(
            c,
            url,
            urn,
            action,
            &format!("<InstanceID>0</InstanceID>{args}"),
        )
    }
    fn set_uri(&self, c: &Client, uri: &str) -> Result<()> {
        let meta=format!(r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="1" parentID="0" restricted="1"><dc:title>DrDJ Pro</dc:title><upnp:class>object.item.videoItem</upnp:class><res protocolInfo="http-get:*:{}:*">{uri}</res></item></DIDL-Lite>"#,self.mime).replace('<',"&lt;").replace('>',"&gt;");
        self.action(
            c,
            "SetAVTransportURI",
            &format!(
                "<CurrentURI>{uri}</CurrentURI><CurrentURIMetaData>{meta}</CurrentURIMetaData>"
            ),
        )?;
        Ok(())
    }
    fn release(&self, c: &Client, uri: &str) {
        if let Ok(xml) = self.action(c, "GetMediaInfo", "") {
            if value(&xml, "CurrentURI").as_deref() == Some(uri) {
                let _ = self.action(c, "Stop", "");
            }
        }
    }
}
#[cfg(test)]
mod tests;
