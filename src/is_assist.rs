//! IS Assist (IppisWeb): name, server and default settings of our branded build.
//! Based on RustDesk (AGPLv3): https://github.com/IppisWeb/is-assist
//!
//! Applied at the start of `load_custom_client()`, the same hook RustDesk custom
//! clients use, so every process (GUI, `--server`, `--service`, macOS `service`)
//! sees the same values before reading its config.

use hbb_common::config;

/// Internal name: config folders, Windows service, macOS bundle. Only letters,
/// digits and hyphen (Windows `sc` commands are not quoted).
pub const APP_NAME: &str = "IS-Assist";
/// Name shown to people.
pub const DISPLAY_NAME: &str = "IS Assist";
const SERVER: &str = "assist.ippisweb.com";
const KEY: &str = "aQ0rA8607U6265MPZeJ4hpPcsJ4bn9GlX1wY+W5dp5Y=";
/// IS Hub answers the client API (heartbeat, sysinfo, audit, login, address
/// book, pairing): `<API>/api/heartbeat` and so on.
pub const API: &str = "https://ippisweb.com/api/assist";

pub fn apply() {
    *config::APP_NAME.write().unwrap() = APP_NAME.to_owned();
    {
        let mut locked = config::OVERWRITE_SETTINGS.write().unwrap();
        locked.insert("custom-rendezvous-server".to_owned(), SERVER.to_owned());
        locked.insert("relay-server".to_owned(), SERVER.to_owned());
        locked.insert("key".to_owned(), KEY.to_owned());
        locked.insert("api-server".to_owned(), API.to_owned());
    }
    // Italian unless the person picks another language in Settings.
    config::DEFAULT_LOCAL_SETTINGS
        .write()
        .unwrap()
        .insert("lang".to_owned(), "it".to_owned());
    apply_conn_type();
    // Customers accept each session with a click; the team can switch to a
    // permanent password in Settings > Security.
    config::DEFAULT_SETTINGS
        .write()
        .unwrap()
        .insert("approve-mode".to_owned(), "click".to_owned());
}

/// Local option that unlocks the full app (connect to other computers) on the
/// team's machines: set by the link `is-assist://tecnico` from IS Hub admin.
pub const OPTION_TECNICO: &str = "is-assist-tecnico";

/// Customers see only their own code and the incoming session (RustDesk
/// "incoming only"); the team switches to the full app once per computer.
/// UI only: the service that receives sessions does not depend on it.
fn apply_conn_type() {
    let tecnico = config::LocalConfig::get_option(OPTION_TECNICO) == "Y";
    let mut hard = config::HARD_SETTINGS.write().unwrap();
    if tecnico {
        hard.remove("conn-type");
    } else {
        hard.insert("conn-type".to_owned(), "incoming".to_owned());
    }
}

/// The name used in UI texts instead of "RustDesk".
pub fn display_name() -> String {
    let name = crate::get_app_name();
    if name == APP_NAME {
        DISPLAY_NAME.to_owned()
    } else {
        name
    }
}

/// Windows: a download from IS Hub "Assistenza al volo" is named
/// `IS-Assist-<code>.exe` (a browser may add " (1)"). On the first start of the
/// main window the client sends that one-time code with its ID to IS Hub, so
/// the technician gets the computer without the customer reading any number.
#[cfg(windows)]
pub fn pair_from_exe_name() {
    let Some(code) = code_from_exe_name() else {
        return;
    };
    if config::LocalConfig::get_option(OPTION_ABBINATO) == code {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        let body = serde_json::json!({
            "codice": code,
            "id": config::Config::get_id(),
            "uuid": crate::encode64(hbb_common::get_uuid()),
            "hostname": crate::common::hostname(),
            "os": "windows",
        })
        .to_string();
        for _ in 0..6 {
            match crate::post_request_sync(format!("{API}/api/abbina"), body.clone(), "") {
                Ok(resp) => {
                    let ok = serde_json::from_str::<serde_json::Value>(&resp)
                        .map(|v| v["ok"] == serde_json::Value::Bool(true))
                        .unwrap_or(false);
                    if ok {
                        config::LocalConfig::set_option(OPTION_ABBINATO.to_owned(), code.clone());
                    }
                    hbb_common::log::info!("IS Assist pairing: {}", if ok { "done" } else { "refused" });
                    return;
                }
                Err(err) => {
                    hbb_common::log::warn!("IS Assist pairing failed: {err}");
                    std::thread::sleep(std::time::Duration::from_secs(10));
                }
            }
        }
    });
}

#[cfg(windows)]
const OPTION_ABBINATO: &str = "is-assist-abbinato";

#[cfg(any(windows, test))]
fn code_from_name(exe: &str) -> Option<String> {
    let file = exe.rsplit(['\\', '/']).next()?;
    let rest = ["IS-Assist-", "IS Assist-", "IS Assist "]
        .iter()
        .find_map(|p| file.strip_prefix(p))?;
    let code: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (16..=128).contains(&code.len()).then_some(code)
}

#[cfg(windows)]
fn code_from_exe_name() -> Option<String> {
    let exe = std::env::var(crate::common::PORTABLE_APPNAME_RUNTIME_ENV_KEY)
        .ok()
        .or_else(|| std::env::current_exe().ok()?.to_str().map(str::to_owned))?;
    code_from_name(&exe).or_else(|| code_from_zone_identifier(&exe))
}

/// The help download is saved as plain `IS Assist.exe` (a code in the file name
/// looked like malware to customers). Chrome and Edge keep the download URL in
/// the file's `Zone.Identifier` stream ("Mark of the Web"), and the code is in
/// that URL.
#[cfg(windows)]
fn code_from_zone_identifier(exe: &str) -> Option<String> {
    let bytes = std::fs::read(format!("{exe}:Zone.Identifier")).ok()?;
    let text = match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(utf16) => String::from_utf16_lossy(
            &utf16
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        ),
        None => String::from_utf8_lossy(&bytes).into_owned(),
    };
    code_from_zone_text(&text)
}

#[cfg(any(windows, test))]
fn code_from_zone_text(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let url = line.trim().strip_prefix("HostUrl=")?;
        let rest = url.strip_prefix("https://assist.ippisweb.com/scarica/aiuto/")?;
        let (code, tail) = rest.split_once('/')?;
        let valid = code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        (valid && (16..=128).contains(&code.len()) && tail.ends_with(".exe"))
            .then(|| code.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::{code_from_name, code_from_zone_text};

    #[test]
    fn pairing_code_from_download_url() {
        let c = "AbCdEfGhIjKlMnOpQrStUv12_-x";
        let zone = format!(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://ippisweb.com/aiuto/tok\r\nHostUrl=https://assist.ippisweb.com/scarica/aiuto/{c}/IS-Assist.exe\r\n"
        );
        assert_eq!(code_from_zone_text(&zone).as_deref(), Some(c));
        assert_eq!(code_from_name("C:\\Users\\a\\Downloads\\IS Assist.exe"), None);
        assert_eq!(code_from_zone_text("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n"), None);
        assert_eq!(
            code_from_zone_text(&format!("HostUrl=https://evil.example/scarica/aiuto/{c}/IS-Assist.exe")),
            None
        );
    }

    #[test]
    fn pairing_code_only_from_help_downloads() {
        let c = "AbCdEfGhIjKlMnOpQrStUv12_-x";
        assert_eq!(code_from_name(&format!("C:\\Users\\a\\Downloads\\IS-Assist-{c}.exe")).as_deref(), Some(c));
        assert_eq!(code_from_name(&format!("C:\\Downloads\\IS-Assist-{c} (1).exe")).as_deref(), Some(c));
        assert_eq!(code_from_name(&format!("C:\\Downloads\\IS Assist-{c}.exe")).as_deref(), Some(c));
        assert_eq!(code_from_name(&format!("C:\\Downloads\\IS Assist {c}.exe")).as_deref(), Some(c));
        assert_eq!(code_from_name("C:\\Downloads\\IS-Assist-windows.exe"), None);
        assert_eq!(code_from_name("C:\\Downloads\\IS-Assist-1.5.3-x86_64.exe"), None);
        assert_eq!(code_from_name("C:\\Downloads\\rustdesk.exe"), None);
    }
}
