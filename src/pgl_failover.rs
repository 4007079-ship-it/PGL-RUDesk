// PGL-RUDesk: switch to the backup ID/relay server while the main one is unreachable.
//
// Both sides of a connection must use the same server, so instead of registering with two
// servers at once (one failing mediator restarts all of them) the whole client moves to the
// backup when the main server stops answering, and moves back once it answers again.
use hbb_common::{
    config::{self, Config, RENDEZVOUS_PORT},
    log,
    tokio::{self, net::TcpStream, time::timeout},
};
use std::time::Duration;

pub const MAIN: &str = "157.228.187.7";
pub const BACKUP: &str = "48.102.40.28";

const INTERVAL: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const PROBES_TO_SWITCH: u32 = 3;

pub fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        tokio::spawn(run());
    });
}

async fn reachable(host: &str) -> bool {
    let addr = format!("{host}:{RENDEZVOUS_PORT}");
    matches!(timeout(PROBE_TIMEOUT, TcpStream::connect(addr)).await, Ok(Ok(_)))
}

fn on_backup() -> bool {
    *config::EXE_RENDEZVOUS_SERVER.read().unwrap() == BACKUP
}

// Only the default PGL-RUDesk server fails over; a server the user entered, or one
// taken from a Windows licence file name, is left alone.
fn uses_main() -> bool {
    let exe = config::EXE_RENDEZVOUS_SERVER.read().unwrap().clone();
    if !exe.is_empty() && exe != BACKUP {
        return false;
    }
    let custom = Config::get_option("custom-rendezvous-server");
    custom.is_empty() || custom == MAIN || custom == format!("{MAIN}:{RENDEZVOUS_PORT}")
}

fn switch(to_backup: bool) {
    *config::EXE_RENDEZVOUS_SERVER.write().unwrap() =
        if to_backup { BACKUP.to_owned() } else { String::new() };
    log::info!(
        "pgl-failover: switched to the {} server",
        if to_backup { "backup" } else { "main" }
    );
    crate::RendezvousMediator::restart();
}

async fn run() {
    let mut main_down = 0;
    let mut main_up = 0;
    loop {
        tokio::time::sleep(INTERVAL).await;
        if !uses_main() {
            main_down = 0;
            main_up = 0;
            continue;
        }
        if reachable(MAIN).await {
            main_down = 0;
            main_up += 1;
            if on_backup() && main_up >= PROBES_TO_SWITCH {
                switch(false);
            }
        } else {
            main_up = 0;
            main_down += 1;
            if !on_backup() && main_down >= PROBES_TO_SWITCH && reachable(BACKUP).await {
                switch(true);
            }
        }
    }
}

fn label(server: &str) -> &'static str {
    match server.split(':').next().unwrap_or("") {
        MAIN => "main",
        BACKUP => "backup",
        _ => "",
    }
}

/// For the UI: which server is in use ("main", "backup", or "" for one set by the user).
pub fn status() -> String {
    serde_json::json!({"active": active(), "backup": BACKUP}).to_string()
}

#[cfg(not(target_os = "android"))]
#[tokio::main(flavor = "current_thread")]
async fn active() -> &'static str {
    // The server process owns the failover state; ask it, as the UI does for the ID.
    label(&crate::ipc::get_rendezvous_server(1000).await.0)
}

#[cfg(target_os = "android")]
fn active() -> &'static str {
    label(&Config::get_rendezvous_server())
}
