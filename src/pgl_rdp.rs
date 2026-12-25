// PGL-RUDesk: hand an RDP address to the system's RDP client. Windows uses mstsc; macOS and
// the other platforms use the rdp: URI that Microsoft's Windows App (and Remmina) register.
use std::process::Command;

fn valid_address(address: &str) -> bool {
    !address.is_empty()
        && address.len() <= 255
        && address
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c))
}

pub fn uri(address: &str) -> String {
    format!("rdp://full%20address=s:{address}")
}

/// Windows: opens mstsc and returns true. Elsewhere false: the UI opens the rdp: URI.
pub fn open(address: &str) -> bool {
    if !valid_address(address) {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        return Command::new("mstsc")
            .arg(format!("/v:{address}"))
            .spawn()
            .is_ok();
    }
    #[cfg(not(target_os = "windows"))]
    false
}

/// macOS: open a local RDP tunnel in Windows App. False elsewhere.
pub fn open_local(port: u16) -> bool {
    #[cfg(target_os = "macos")]
    {
        return Command::new("open")
            .arg(uri(&format!("localhost:{port}")))
            .spawn()
            .is_ok();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = port;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_addresses_that_are_not_host_names() {
        assert!(valid_address("192.168.1.10:3390"));
        assert!(valid_address("office-pc.local"));
        assert!(!valid_address("pc /admin"));
        assert!(!valid_address("pc\"&calc"));
        assert_eq!(uri("pc:3389"), "rdp://full%20address=s:pc:3389");
    }
}
