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
