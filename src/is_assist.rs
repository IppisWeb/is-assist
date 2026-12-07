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

pub fn apply() {
    *config::APP_NAME.write().unwrap() = APP_NAME.to_owned();
    {
        let mut locked = config::OVERWRITE_SETTINGS.write().unwrap();
        locked.insert("custom-rendezvous-server".to_owned(), SERVER.to_owned());
        locked.insert("relay-server".to_owned(), SERVER.to_owned());
        locked.insert("key".to_owned(), KEY.to_owned());
    }
    // Customers accept each session with a click; the team can switch to a
    // permanent password in Settings > Security.
    config::DEFAULT_SETTINGS
        .write()
        .unwrap()
        .insert("approve-mode".to_owned(), "click".to_owned());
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
