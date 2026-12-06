//! SSDP advertiser equivalent to koron/go-ssdp (2018) as used by telly:
//! socket bound to 224.0.0.0:1900, group 239.255.255.250 joined on every IPv4
//! interface that is up, M-SEARCH answers and `ssdp:alive` every 15 seconds.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);

fn iface_up(name: &str) -> bool {
    std::fs::read_to_string(format!("/sys/class/net/{name}/flags"))
        .ok()
        .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
        .is_some_and(|f| f & 0x1 != 0)
}

fn interfaces() -> Vec<(String, Ipv4Addr)> {
    let mut out: Vec<(String, Ipv4Addr)> = Vec::new();
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(v4) = &i.addr {
            if v4.ip.is_unspecified() || !iface_up(&i.name) || out.iter().any(|(n, _)| *n == i.name)
            {
                continue;
            }
            out.push((i.name.clone(), v4.ip));
        }
    }
    out
}

struct Adv {
    sock: Socket,
    ifaces: Vec<(String, Ipv4Addr)>,
    st: String,
    usn: String,
    location: String,
    server: String,
}

impl Adv {
    fn build(&self, first: &str, kind_line: &str) -> Vec<u8> {
        let mut b = String::new();
        b.push_str(first);
        b.push_str(kind_line);
        b.push_str(&format!("USN: {}\r\n", self.usn));
        if !self.location.is_empty() {
            b.push_str(&format!("LOCATION: {}\r\n", self.location));
        }
        if !self.server.is_empty() {
            b.push_str(&format!("SERVER: {}\r\n", self.server));
        }
        b.push_str("CACHE-CONTROL: max-age=1800\r\n\r\n");
        b.into_bytes()
    }

    fn alive(&self) {
        let msg = self.build(
            "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n",
            &format!("NT: {}\r\nNTS: ssdp:alive\r\n", self.st),
        );
        let to: SocketAddr = SocketAddrV4::new(GROUP, 1900).into();
        for (_, ip) in &self.ifaces {
            if self.sock.set_multicast_if_v4(ip).is_err() {
                return;
            }
            if self.sock.send_to(&msg, &to.into()).is_err() {
                return;
            }
        }
    }

    fn handle(&self, from: SocketAddr, raw: &[u8]) {
        if !raw.starts_with(b"M-SEARCH ") {
            return;
        }
        let text = String::from_utf8_lossy(raw);
        let mut lines = text.split("\r\n").flat_map(|l| l.split('\n'));
        let Some(req_line) = lines.next() else { return };
        let parts: Vec<&str> = req_line.split(' ').collect();
        if parts.len() != 3 || !parts[2].starts_with("HTTP/") {
            return;
        }
        let (mut man, mut st) = (String::new(), String::new());
        for l in lines {
            if l.is_empty() {
                break;
            }
            let Some((k, v)) = l.split_once(':') else {
                return;
            };
            let v = v.trim_matches(|c| c == ' ' || c == '\t').to_string();
            if k.eq_ignore_ascii_case("MAN") && man.is_empty() {
                man = v;
            } else if k.eq_ignore_ascii_case("ST") && st.is_empty() {
                st = v;
            }
        }
        if man != "\"ssdp:discover\"" {
            return;
        }
        if st != "ssdp:all" && st != "upnp:rootdevice" && st != self.st {
            return;
        }
        let msg = self.build("HTTP/1.1 200 OK\r\n", &format!("ST: {}\r\n", self.st));
        let _ = self.sock.send_to(&msg, &from.into());
    }
}

/// `setupSSDP`.
pub fn setup(base_address: &str, device_name: &str, device_uuid: &str) -> Result<(), String> {
    crate::log_debug!("Advertising telly as {device_name} ({device_uuid})");
    let laddr = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 0), 1900);
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).map_err(|e| {
        format!(
            "listen udp4 {laddr}: socket: {}",
            crate::gofmt::go_errno_text(&e)
        )
    })?;
    let _ = sock.set_reuse_address(true);
    // Go's listenDatagram binds a multicast laddr to the wildcard address
    // (same port, SO_REUSEADDR) so unicast and all groups are received.
    let bind_addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, laddr.port());
    sock.bind(&SocketAddr::V4(bind_addr).into()).map_err(|e| {
        format!(
            "listen udp4 {laddr}: bind: {}",
            crate::gofmt::go_errno_text(&e)
        )
    })?;
    let _ = sock.set_recv_buffer_size(65535);
    let _ = sock.set_multicast_loop_v4(true);
    let mut joined = Vec::new();
    for (name, ip) in interfaces() {
        if sock.join_multicast_v4(&GROUP, &ip).is_ok() {
            joined.push((name, ip));
        }
    }
    if joined.is_empty() {
        return Err("no interfaces had joined to group".into());
    }
    let adv = Arc::new(Adv {
        sock,
        ifaces: joined,
        st: "upnp:rootdevice".into(),
        usn: format!("uuid:{device_uuid}::upnp:rootdevice"),
        location: format!("http://{base_address}/device.xml"),
        server: device_name.to_string(),
    });
    let recv: std::net::UdpSocket = adv.sock.try_clone().map_err(|e| e.to_string())?.into();
    let a = adv.clone();
    std::thread::Builder::new()
        .name("ssdp-recv".into())
        .spawn(move || {
            let mut buf = vec![0u8; 65535];
            loop {
                match recv.recv_from(&mut buf) {
                    Ok((n, from)) => a.handle(from, &buf[..n]),
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("ssdp-alive".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(15));
                adv.alive();
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}
