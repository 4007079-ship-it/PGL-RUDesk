// PGL-RUDesk: wake a sleeping computer from anywhere through another computer in its LAN.
//
// Hosts report their MAC addresses in PeerInfo.platform_additions ("pgl_macs") and the
// client keeps them in the peer's config. To wake a peer, the client logs in to a helper
// peer with a port-forward request for "PGL-WOL:<macs>"; the helper sends the magic
// packets on its LAN and refuses the tunnel with PGL_WOL_SENT.
use crate::client::{
    handle_hash, handle_login_from_ui, handle_test_delay, Client, Data, Interface,
    LoginConfigHandler,
};
use async_trait::async_trait;
use base::message_proto::*;
use hbb_common::{
    bail,
    config::{LanPeers, LocalConfig, PeerConfig},
    log,
    protobuf::Message as _,
    rendezvous_proto::ConnType,
    tokio::{
        self,
        time::{timeout, Duration, Instant},
    },
    ResultType, Stream,
};
use std::sync::{Arc, RwLock};

pub const PLATFORM_KEY: &str = "pgl_macs";
const MACS_OPTION: &str = "pgl-macs";
const HELPER_OPTION: &str = "pgl-wol-helper";
const REQUEST_PREFIX: &str = "PGL-WOL:";
const PGL_WOL_SENT: &str = "PGL-WOL-SENT";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);

fn valid_mac(mac: &str) -> bool {
    let parts: Vec<&str> = mac.split(':').collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
        && mac != "00:00:00:00:00:00"
}

fn parse_macs(list: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for mac in list.split(',').map(|m| m.trim().to_ascii_lowercase()) {
        if valid_mac(&mac) && !out.contains(&mac) {
            out.push(mac);
        }
    }
    out
}

/// MAC addresses of this host's network cards that have an IPv4 address.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn local_macs() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for interface in default_net::get_interfaces() {
        if interface.ipv4.iter().all(|i| i.addr.is_loopback()) {
            continue;
        }
        if let Some(mac) = interface.mac_addr {
            let mac = mac.address().to_ascii_lowercase();
            if valid_mac(&mac) && !out.contains(&mac) {
                out.push(mac);
            }
        }
    }
    out
}

/// Client side: keep the MACs a peer reported on login.
pub fn remember_macs(config: &mut PeerConfig, platform_additions: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(platform_additions) else {
        return;
    };
    let Some(list) = v.get(PLATFORM_KEY).and_then(|l| l.as_array()) else {
        return;
    };
    let joined = list
        .iter()
        .filter_map(|m| m.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let macs = parse_macs(&joined);
    if !macs.is_empty() {
        config.options.insert(MACS_OPTION.to_owned(), macs.join(","));
    }
}

fn known_macs(id: &str) -> Vec<String> {
    let mut list = PeerConfig::load(id)
        .options
        .get(MACS_OPTION)
        .cloned()
        .unwrap_or_default();
    for peer in LanPeers::load().peers.iter().filter(|p| p.id == id) {
        for (_, mac) in peer.ip_mac.iter() {
            list.push(',');
            list.push_str(mac);
        }
    }
    parse_macs(&list)
}

/// For the UI: {"known": bool, "helper": "<last helper id>"}.
pub fn info(id: &str) -> String {
    serde_json::json!({
        "known": !known_macs(id).is_empty(),
        "helper": PeerConfig::load(id).options.get(HELPER_OPTION).cloned().unwrap_or_default(),
    })
    .to_string()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn send_magic_packets(macs: &[String]) -> usize {
    let mut sent = 0;
    for mac in macs {
        let Ok(addr) = mac.parse() else { continue };
        for interface in default_net::get_interfaces() {
            for ipv4 in &interface.ipv4 {
                if ipv4.addr.is_loopback() {
                    continue;
                }
                match wol::send_wol(addr, None, Some(std::net::IpAddr::V4(ipv4.addr))) {
                    Ok(_) => sent += 1,
                    Err(e) => log::debug!("pgl-wol: {} via {}: {}", mac, ipv4.addr, e),
                }
            }
        }
    }
    sent
}

/// Helper side, called for an authorized port-forward login. Some(reply) when the
/// request is a wake request; the reply goes back as the login error.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn handle_request(host: &str, port: i32) -> Option<String> {
    let list = host.strip_prefix(REQUEST_PREFIX)?;
    if port != 0 {
        return None;
    }
    let macs = parse_macs(list);
    if macs.is_empty() {
        return Some("PGL-WOL: no valid MAC address".to_owned());
    }
    let sent = send_magic_packets(&macs);
    log::info!("pgl-wol: woke {} ({} packets)", macs.join(","), sent);
    Some(if sent > 0 {
        PGL_WOL_SENT.to_owned()
    } else {
        "PGL-WOL: no network to send on".to_owned()
    })
}

/// Client side: wake `target` through `helper`. Ok(()) when the helper sent the packets.
#[tokio::main(flavor = "current_thread")]
pub async fn wake(target: String, helper: String) -> ResultType<()> {
    let macs = known_macs(&target);
    if macs.is_empty() {
        bail!("pgl-wol-unknown-mac");
    }
    // Also try our own LAN, in case we are next to it.
    crate::lan::send_wol(target.clone());
    let mut config = PeerConfig::load(&target);
    config.options.insert(HELPER_OPTION.to_owned(), helper.clone());
    config.store(&target);
    ask_helper(&helper, &macs).await
}

async fn ask_helper(helper: &str, macs: &[String]) -> ResultType<()> {
    let lc = Arc::new(RwLock::new(LoginConfigHandler::default()));
    {
        let mut lc = lc.write().unwrap();
        lc.initialize(
            helper.to_owned(),
            ConnType::PORT_FORWARD,
            None,
            false,
            None,
            None,
            None,
        );
        lc.port_forward = (format!("{REQUEST_PREFIX}{}", macs.join(",")), 0);
    }
    let iface = WolInterface { lc };
    let id = iface.get_id();
    let key = crate::get_key(false).await;
    let token = LocalConfig::get_option("access_token");
    let ((mut stream, _, _, _, _), _) =
        Client::start(&id, &key, &token, ConnType::PORT_FORWARD, iface.clone()).await?;
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let bytes = match timeout(left, stream.next()).await {
            Err(_) => bail!("pgl-wol-timeout"),
            Ok(Some(Ok(bytes))) => bytes,
            Ok(Some(Err(e))) => bail!("{e}"),
            Ok(None) => bail!("Reset by the peer"),
        };
        let msg = Message::parse_from_bytes(&bytes)?;
        match msg.union {
            Some(message::Union::Hash(hash)) => {
                if !iface.handle_hash("", hash, &mut stream).await {
                    bail!("Login was refused");
                }
            }
            Some(message::Union::LoginResponse(lr)) => match lr.union {
                Some(login_response::Union::Error(err)) if err == PGL_WOL_SENT => return Ok(()),
                Some(login_response::Union::Error(err)) => {
                    if err.starts_with("Failed to access remote") {
                        bail!("pgl-wol-old-helper");
                    }
                    bail!("{err}");
                }
                // A helper that does not know wake requests would open a tunnel instead.
                Some(login_response::Union::PeerInfo(_)) => bail!("pgl-wol-old-helper"),
                _ => {}
            },
            Some(message::Union::TestDelay(t)) => iface.handle_test_delay(t, &mut stream).await,
            _ => {}
        }
    }
}

#[derive(Clone)]
struct WolInterface {
    lc: Arc<RwLock<LoginConfigHandler>>,
}

#[async_trait]
impl Interface for WolInterface {
    fn send(&self, _data: Data) {}

    fn msgbox(&self, msgtype: &str, title: &str, text: &str, _link: &str) {
        log::info!("pgl-wol: {msgtype}: {title} {text}");
    }

    fn handle_login_error(&self, _err: &str) -> bool {
        false
    }

    fn handle_peer_info(&self, _pi: PeerInfo) {}

    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {}

    async fn handle_hash(&self, pass: &str, hash: Hash, peer: &mut Stream) -> bool {
        handle_hash(self.lc.clone(), pass, hash, self, peer).await
    }

    async fn handle_login_from_ui(
        &self,
        os_username: String,
        os_password: String,
        password: String,
        remember: bool,
        peer: &mut Stream,
    ) {
        handle_login_from_ui(
            self.lc.clone(),
            os_username,
            os_password,
            password,
            remember,
            peer,
        )
        .await
    }

    async fn handle_test_delay(&self, t: TestDelay, peer: &mut Stream) {
        if !t.from_client {
            handle_test_delay(t, peer).await;
        }
    }

    fn get_lch(&self) -> Arc<RwLock<LoginConfigHandler>> {
        self.lc.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_valid_unique_macs() {
        assert_eq!(
            parse_macs("AA:bb:cc:dd:ee:ff, aa:bb:cc:dd:ee:ff,00:00:00:00:00:00,zz:1,11:22:33:44:55:66"),
            vec!["aa:bb:cc:dd:ee:ff", "11:22:33:44:55:66"]
        );
    }

    #[test]
    fn remembers_macs_from_peer_info() {
        let mut config = PeerConfig::default();
        remember_macs(&mut config, r#"{"pgl_macs":["AA:BB:CC:DD:EE:01"],"is_wayland":true}"#);
        assert_eq!(config.options.get(MACS_OPTION).unwrap(), "aa:bb:cc:dd:ee:01");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn only_wake_requests_are_handled() {
        assert_eq!(handle_request("localhost", 3389), None);
        assert_eq!(handle_request("PGL-WOL:aa:bb:cc:dd:ee:01", 22), None);
        assert!(handle_request("PGL-WOL:nonsense", 0).is_some());
    }
}
