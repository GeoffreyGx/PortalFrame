//! Wi-Fi camera discovery over SSDP/UPnP: cameras in remote-control mode announce
//! themselves on the local network.

use super::Msg;
use eframe::egui;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

pub fn discover_wifi(tx: Sender<Msg>, ui: egui::Context) {
    std::thread::spawn(move || {
        let found = ssdp_search().unwrap_or_default();
        let _ = tx.send(Msg::WifiFound(found));
        ui.request_repaint();
    });
}

fn ssdp_search() -> std::io::Result<Vec<(String, String)>> {
    use std::net::UdpSocket;
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.set_read_timeout(Some(Duration::from_millis(300)))?;
    let mut found: Vec<(String, String)> = Vec::new();
    for st in ["ssdp:all", "urn:schemas-canon-com:service:ICPO-SmartPhoneEOSSystemService:1"] {
        let req = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
        );
        let _ = sock.send_to(req.as_bytes(), "239.255.255.250:1900");
    }
    let end = Instant::now() + Duration::from_millis(2500);
    let mut buf = [0u8; 2048];
    while Instant::now() < end {
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]).to_string();
            let header = |k: &str| {
                text.lines()
                    .find(|l| l.to_lowercase().starts_with(&format!("{}:", k.to_lowercase())))
                    .map(|l| l.split_once(':').map(|x| x.1).unwrap_or("").trim().to_string())
                    .unwrap_or_default()
            };
            let desc = format!("{} {}", header("SERVER"), header("ST")).trim().to_string();
            let ip = from.ip().to_string();
            let lower = desc.to_lowercase();
            let camera_like = ["canon", "nikon", "sony", "fuji", "olympus", "panasonic", "ptp", "camera", "eos"]
                .iter()
                .any(|k| lower.contains(k));
            if camera_like && !found.iter().any(|(i, _)| *i == ip) {
                found.push((ip, desc));
            }
        }
    }
    Ok(found)
}
