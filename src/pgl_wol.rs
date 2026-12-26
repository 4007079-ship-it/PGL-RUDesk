// PGL-RUDesk: wake a sleeping computer from anywhere through another computer in its LAN,
// the way AnyDesk does it.
//
// Hosts scan their LAN for other PGL-RUDesk computers and report their MAC addresses and
// those neighbours in PeerInfo.platform_additions; the client keeps both in the peer's
// config. To wake a peer, the client tries its neighbours in turn with a port-forward login
// request for "PGL-WOL:<macs>". A neighbour answers it before any password check: it only
// sends magic packets (rate limited, and only while "allow-wake-neighbors" is on) and
// refuses the login with PGL_WOL_SENT.
use crate::client::{
    handle_hash, handle_login_from_ui, handle_test_delay, Client, Data, Interface,
    LoginConfigHandler,
};
use base::config::keys;
use async_trait::async_trait;
use base::message_proto::*;
use hbb_common::{
    bail,
    config::{Config, LanPeers, LocalConfig, PeerConfig},
    log,
    protobuf::Message as _,
    rendezvous_proto::ConnType,
    tokio::{
        self,
        time::{timeout, Duration},
    },
    ResultType, Stream,
};
use std::sync::{Arc, RwLock};

pub const PLATFORM_KEY: &str = "pgl_macs";
pub const NEIGHBORS_KEY: &str = "pgl_lan_ids";
const MACS_OPTION: &str = "pgl-macs";
const NEIGHBORS_OPTION: &str = "pgl-lan-ids";
const HELPER_OPTION: &str = "pgl-wol-helper";
const SCAN_INTERVAL: Duration = Duration::from_secs(30 * 60);
const MAX_REQUESTS_PER_MINUTE: usize = 10;
const HELPER_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_PREFIX: &str = "PGL-WOL:";
const PGL_WOL_SENT: &str = "PGL-WOL-SENT";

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

fn string_list(v: &serde_json::Value, key: &str) -> Option<String> {
    let list = v.get(key)?.as_array()?;
    Some(
        list.iter()
            .filter_map(|m| m.as_str())
            .collect::<Vec<_>>()
            .join(","),
    )
}

/// Client side: keep the MACs and LAN neighbours a peer reported on login.
pub fn remember_macs(config: &mut PeerConfig, platform_additions: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(platform_additions) else {
        return;
    };
    if let Some(joined) = string_list(&v, PLATFORM_KEY) {
        let macs = parse_macs(&joined);
        if !macs.is_empty() {
            config.options.insert(MACS_OPTION.to_owned(), macs.join(","));
        }
    }
    if let Some(ids) = string_list(&v, NEIGHBORS_KEY) {
        let ids: Vec<&str> = ids
            .split(',')
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
            .take(20)
            .collect();
        config.options.insert(NEIGHBORS_OPTION.to_owned(), ids.join(","));
    }
}

/// Host side: other PGL-RUDesk computers found in this LAN.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn neighbor_ids() -> Vec<String> {
    let me = Config::get_id();
    LanPeers::load()
        .peers
        .into_iter()
        .filter(|p| p.online && p.id != me)
        .map(|p| p.id)
        .take(20)
        .collect()
}

/// Host side: scan the LAN for neighbours now and then, so a client can wake this
/// computer through one of them.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn start_neighbor_scan() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    // lan::discover runs its own runtime, so it gets a thread of its own.
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("pgl-wol-scan".into())
            .spawn(|| {
                std::thread::sleep(Duration::from_secs(60));
                loop {
                    if let Err(e) = crate::lan::discover() {
                        log::debug!("pgl-wol: LAN scan failed: {}", e);
                    }
                    std::thread::sleep(SCAN_INTERVAL);
                }
            });
        if let Err(e) = spawned {
            log::error!("pgl-wol: failed to start the LAN scan: {}", e);
        }
    });
}

const POLL_INTERVAL: Duration = Duration::from_secs(30);
const POLL_PATH: &str = "/api/pgl/maint/wol/poll";

/// Wake requests from the admin panel: every POLL_INTERVAL this host tells the account server
/// its MAC addresses, and the server answers with the MACs an admin asked to wake in the
/// network this host shares a public IP with.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn start_server_poll() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("pgl-wol-poll".into())
            .spawn(|| loop {
                std::thread::sleep(POLL_INTERVAL);
                if let Err(e) = poll_server() {
                    hbb_common::throttled_log!(
                        Duration::from_secs(3600),
                        debug,
                        "pgl-wol: server poll failed: {}",
                        e
                    );
                }
            });
        if let Err(e) = spawned {
            log::error!("pgl-wol: failed to start the server poll: {}", e);
        }
    });
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn poll_server() -> ResultType<()> {
    let api = crate::common::get_api_server(
        Config::get_option("api-server"),
        Config::get_option("custom-rendezvous-server"),
    );
    if api.is_empty() || crate::is_public(&api) {
        return Ok(());
    }
    let url = format!("{}{}", api, POLL_PATH);
    let body = serde_json::json!({ "id": Config::get_id(), "macs": local_macs() });
    let reply: serde_json::Value = crate::hbbs_http::create_http_client_with_url(&url)
        .post(&url)
        .json(&body)
        .timeout(Duration::from_secs(15))
        .send()?
        .error_for_status()?
        .json()?;
    let macs = parse_macs(&string_list(&reply, "wake").unwrap_or_default());
    if macs.is_empty() || rate_limited() {
        return Ok(());
    }
    let sent = send_magic_packets(&macs);
    log::info!("pgl-wol: admin wake of {} ({} packets)", macs.join(","), sent);
    Ok(())
}

fn neighbors_of(id: &str) -> Vec<String> {
    let config = PeerConfig::load(id);
    let mut out: Vec<String> = Vec::new();
    let last = config.options.get(HELPER_OPTION).cloned().unwrap_or_default();
    let listed = config.options.get(NEIGHBORS_OPTION).cloned().unwrap_or_default();
    for n in std::iter::once(last.as_str()).chain(listed.split(',')) {
        if !n.is_empty() && n != id && !out.iter().any(|x| x == n) {
            out.push(n.to_owned());
        }
    }
    out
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

/// For the UI: {"known": bool, "neighbors": n}.
pub fn info(id: &str) -> String {
    serde_json::json!({
        "known": !known_macs(id).is_empty(),
        "neighbors": neighbors_of(id).len(),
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

fn rate_limited() -> bool {
    static RECENT: std::sync::Mutex<Vec<std::time::Instant>> = std::sync::Mutex::new(Vec::new());
    let mut recent = RECENT.lock().unwrap();
    let now = std::time::Instant::now();
    recent.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
    if recent.len() >= MAX_REQUESTS_PER_MINUTE {
        return true;
    }
    recent.push(now);
    false
}

/// Helper side, called for every port-forward login request before the password check.
/// Some(reply) when the request is a wake request; the reply goes back as the login error.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn handle_request(host: &str, port: i32) -> Option<String> {
    let list = host.strip_prefix(REQUEST_PREFIX)?;
    if port != 0 {
        return None;
    }
    if !Config::get_bool_option(keys::OPTION_ALLOW_WAKE_NEIGHBORS) {
        return Some("PGL-WOL: disabled on this computer".to_owned());
    }
    if rate_limited() {
        return Some("PGL-WOL: too many requests".to_owned());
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

/// Client side: wake `target` through the first neighbour that answers.
#[tokio::main(flavor = "current_thread")]
pub async fn wake(target: String) -> ResultType<()> {
    let macs = known_macs(&target);
    if macs.is_empty() {
        bail!("pgl-wol-unknown-mac");
    }
    // Also try our own LAN, in case we are next to it.
    crate::lan::send_wol(target.clone());
    let neighbors = neighbors_of(&target);
    if neighbors.is_empty() {
        bail!("pgl-wol-no-neighbors");
    }
    for helper in neighbors {
        match timeout(HELPER_TIMEOUT, ask_helper(&helper, &macs)).await {
            Ok(Ok(())) => {
                let mut config = PeerConfig::load(&target);
                config.options.insert(HELPER_OPTION.to_owned(), helper);
                config.store(&target);
                return Ok(());
            }
            Ok(Err(e)) => log::info!("pgl-wol: {} could not wake {}: {}", helper, target, e),
            Err(_) => log::info!("pgl-wol: {} did not answer", helper),
        }
    }
    bail!("pgl-wol-no-helper-online")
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
    loop {
        let bytes = match stream.next().await {
            Some(Ok(bytes)) => bytes,
            Some(Err(e)) => bail!("{e}"),
            None => bail!("Reset by the peer"),
        };
        let msg = Message::parse_from_bytes(&bytes)?;
        match msg.union {
            // The neighbour needs no password for a wake request; a saved one is sent if
            // there is one, so an old neighbour still answers with a clear error.
            Some(message::Union::Hash(_)) => {
                handle_login_from_ui(iface.lc.clone(), String::new(), String::new(), String::new(), false, &mut stream).await;
            }
            Some(message::Union::LoginResponse(lr)) => match lr.union {
                Some(login_response::Union::Error(err)) if err == PGL_WOL_SENT => return Ok(()),
                Some(login_response::Union::Error(err)) => bail!("{err}"),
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

    #[test]
    fn remembers_neighbours_from_peer_info() {
        let mut config = PeerConfig::default();
        remember_macs(&mut config, r#"{"pgl_lan_ids":["123456789","bad id",""]}"#);
        assert_eq!(config.options.get(NEIGHBORS_OPTION).unwrap(), "123456789");
    }
}
