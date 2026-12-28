//! Wireless networks, through the service of Windows that manages them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use crate::i18n::tr;
use crate::win::from_wide;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::core::{GUID, HSTRING, PCWSTR};

/// How a network is protected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lock {
    Open,
    /// With a password, and what Windows calls that kind.
    Password(&'static str),
    /// With an account of a company or school, which Windows has to set up.
    Company,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: String,
    /// From 0 to 100.
    pub signal: u32,
    pub lock: Lock,
    /// Windows remembers how to connect.
    pub known: bool,
    pub connected: bool,
}

/// How the last attempt to connect ended, with the name of the network and the reason when it failed.
pub type Outcome = Arc<Mutex<Option<(String, Option<String>)>>>;

/// Why there is nothing to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// There is no wireless card, or its service is stopped.
    Missing,
    /// Windows keeps the list from programs while location is off.
    Location,
}

pub struct Wifi {
    client: HANDLE,
    card: GUID,
    pub outcome: Outcome,
    /// The other reference to the outcome, lent to the callback.
    lent: *const Mutex<Option<(String, Option<String>)>>,
}

impl Drop for Wifi {
    fn drop(&mut self) {
        unsafe {
            // Waits for a callback under way, so nothing uses what is given back next.
            WlanCloseHandle(self.client, None);
            drop(Arc::from_raw(self.lent));
        }
    }
}

fn lock(auth: DOT11_AUTH_ALGORITHM, secured: bool) -> Lock {
    match auth {
        _ if !secured => Lock::Open,
        DOT11_AUTH_ALGO_WPA_PSK => Lock::Password("WPAPSK"),
        DOT11_AUTH_ALGO_RSNA_PSK => Lock::Password("WPA2PSK"),
        DOT11_AUTH_ALGO_WPA3_SAE => Lock::Password("WPA3SAE"),
        _ => Lock::Company,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Description of a network, in the language of Windows.
fn profile(name: &str, lock: Lock, password: &str) -> String {
    let security = match lock {
        Lock::Password(kind) => {
            let cipher = if kind == "WPAPSK" { "TKIP" } else { "AES" };
            // Sixty-four digits are the key itself instead of the words it comes from.
            let raw = password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit());
            let form = if raw { "networkKey" } else { "passPhrase" };
            format!(
                "<authEncryption><authentication>{kind}</authentication><encryption>{cipher}</encryption>\
                 <useOneX>false</useOneX></authEncryption><sharedKey><keyType>{form}</keyType>\
                 <protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
                escape(password)
            )
        }
        _ => "<authEncryption><authentication>open</authentication><encryption>none</encryption>\
              <useOneX>false</useOneX></authEncryption>"
            .to_owned(),
    };
    let name = escape(name);
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">\
         <name>{name}</name><SSIDConfig><SSID><name>{name}</name></SSID></SSIDConfig>\
         <connectionType>ESS</connectionType><connectionMode>auto</connectionMode>\
         <MSM><security>{security}</security></MSM></WLANProfile>"
    )
}

fn reason(code: u32) -> String {
    let buffer = [0u16; 512];
    unsafe { WlanReasonCodeToString(code, &buffer, None) };
    from_wide(&buffer)
}

fn ssid(raw: &DOT11_SSID) -> String {
    String::from_utf8_lossy(&raw.ucSSID[..(raw.uSSIDLength as usize).min(32)]).into_owned()
}

unsafe extern "system" fn on_event(data: *mut L2_NOTIFICATION_DATA, context: *mut core::ffi::c_void) {
    unsafe {
        let (data, outcome) = (&*data, &*(context as *const Mutex<Option<(String, Option<String>)>>));
        let failed = data.NotificationCode == wlan_notification_acm_connection_attempt_fail.0 as u32;
        let complete = data.NotificationCode == wlan_notification_acm_connection_complete.0 as u32;
        if !(failed || complete) || data.pData.is_null() || (data.dwDataSize as usize) < size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>() {
            return;
        }
        let info = &*(data.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA);
        // An attempt that failed is also "complete", with the reason in it.
        let why = (info.wlanReasonCode != WLAN_REASON_CODE_SUCCESS).then(|| reason(info.wlanReasonCode));
        *outcome.lock().unwrap() = Some((ssid(&info.dot11Ssid), why));
    }
}

fn failure(code: u32) -> String {
    windows::core::Error::from(windows::Win32::Foundation::WIN32_ERROR(code)).message()
}

impl Wifi {
    pub fn open() -> Option<Self> {
        unsafe {
            let (mut version, mut client) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut version, &mut client) != 0 {
                return None;
            }
            let mut list = std::ptr::null_mut();
            let found = WlanEnumInterfaces(client, None, &mut list) == 0 && (*list).dwNumberOfItems > 0;
            let card = if found { Some((*list).InterfaceInfo[0].InterfaceGuid) } else { None };
            WlanFreeMemory(list.cast());
            let Some(card) = card else {
                WlanCloseHandle(client, None);
                return None;
            };
            let outcome = Outcome::default();
            let lent = Arc::into_raw(outcome.clone());
            WlanRegisterNotification(client, WLAN_NOTIFICATION_SOURCE_ACM, true, Some(on_event), Some(lent.cast()), None, None);
            Some(Self { client, card, outcome, lent })
        }
    }

    pub fn scan(&self) {
        unsafe { WlanScan(self.client, &self.card, None, None, None) };
    }

    /// The networks in reach, the one in use first and then by strength.
    pub fn networks(&self) -> Result<Vec<Network>, Trouble> {
        const DENIED: u32 = 5;
        let mut best: HashMap<String, Network> = HashMap::new();
        unsafe {
            let mut list = std::ptr::null_mut();
            match WlanGetAvailableNetworkList(self.client, &self.card, 0, None, &mut list) {
                0 => {}
                DENIED => return Err(Trouble::Location),
                _ => return Err(Trouble::Missing),
            }
            let items = std::slice::from_raw_parts((*list).Network.as_ptr(), (*list).dwNumberOfItems as usize);
            for item in items {
                let name = ssid(&item.dot11Ssid);
                if name.is_empty() {
                    continue; // Hidden.
                }
                let network = Network {
                    signal: item.wlanSignalQuality,
                    lock: lock(item.dot11DefaultAuthAlgorithm, item.bSecurityEnabled.as_bool()),
                    known: item.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
                    connected: item.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    name: name.clone(),
                };
                // The same network comes once for itself and once for what Windows knows of it.
                best.entry(name)
                    .and_modify(|n| {
                        n.known |= network.known;
                        n.connected |= network.connected;
                        n.signal = n.signal.max(network.signal);
                    })
                    .or_insert(network);
            }
            WlanFreeMemory(list.cast());
        }
        let mut all: Vec<Network> = best.into_values().collect();
        all.sort_by_key(|n| (!n.connected, !n.known, std::cmp::Reverse(n.signal), n.name.clone()));
        Ok(all)
    }

    pub fn is_on(&self) -> bool {
        unsafe {
            let (mut size, mut data) = (0, std::ptr::null_mut());
            if WlanQueryInterface(self.client, &self.card, wlan_intf_opcode_radio_state, None, &mut size, &mut data, None) != 0 {
                return false;
            }
            let state = &*(data as *const WLAN_RADIO_STATE);
            let on = state.PhyRadioState[..(state.dwNumberOfPhys as usize).min(64)]
                .iter()
                .any(|p| p.dot11SoftwareRadioState == dot11_radio_state_on && p.dot11HardwareRadioState == dot11_radio_state_on);
            WlanFreeMemory(data);
            on
        }
    }

    pub fn turn(&self, on: bool) -> Result<(), String> {
        let wanted = if on { dot11_radio_state_on } else { dot11_radio_state_off };
        unsafe {
            let (mut size, mut data) = (0, std::ptr::null_mut());
            let asked = WlanQueryInterface(self.client, &self.card, wlan_intf_opcode_radio_state, None, &mut size, &mut data, None);
            if asked != 0 {
                return Err(failure(asked));
            }
            let count = (*(data as *const WLAN_RADIO_STATE)).dwNumberOfPhys;
            WlanFreeMemory(data);
            let mut result = Ok(());
            // Each band has a switch of its own.
            for index in 0..count {
                let state = WLAN_PHY_RADIO_STATE { dwPhyIndex: index, dot11SoftwareRadioState: wanted, ..Default::default() };
                let size = size_of::<WLAN_PHY_RADIO_STATE>() as u32;
                let code = WlanSetInterface(self.client, &self.card, wlan_intf_opcode_radio_state, size, (&raw const state).cast(), None);
                if code != 0 {
                    result = Err(failure(code));
                }
            }
            result
        }
    }

    /// Starts connecting. How it ends arrives in [`Wifi::outcome`].
    pub fn connect(&self, network: &Network, password: Option<&str>) -> Result<(), String> {
        *self.outcome.lock().unwrap() = None;
        let name = HSTRING::from(network.name.as_str());
        unsafe {
            if !network.known || password.is_some() {
                let text = HSTRING::from(profile(&network.name, network.lock, password.unwrap_or_default()));
                let mut why = 0;
                let code = WlanSetProfile(self.client, &self.card, 0, &text, PCWSTR::null(), true, None, &mut why);
                if code != 0 {
                    return Err(if why != 0 { reason(why) } else { failure(code) });
                }
            }
            let request = WLAN_CONNECTION_PARAMETERS {
                wlanConnectionMode: wlan_connection_mode_profile,
                strProfile: PCWSTR(name.as_ptr()),
                dot11BssType: dot11_BSS_type_any,
                ..Default::default()
            };
            match WlanConnect(self.client, &self.card, &request, None) {
                0 => Ok(()),
                code => Err(failure(code)),
            }
        }
    }

    pub fn disconnect(&self) {
        unsafe { WlanDisconnect(self.client, &self.card, None) };
    }

    pub fn forget(&self, name: &str) {
        unsafe { WlanDeleteProfile(self.client, &self.card, &HSTRING::from(name), None) };
    }
}

impl Network {
    pub fn glyph(&self) -> char {
        match self.signal {
            0..25 => '\u{E872}',
            25..50 => '\u{E873}',
            50..75 => '\u{E874}',
            _ => '\u{E701}',
        }
    }

    pub fn describe(&self) -> String {
        let lock = match self.lock {
            Lock::Open => tr("Open", "Abierta"),
            Lock::Password(_) => tr("Secured", "Segura"),
            Lock::Company => tr("With an account", "Con cuenta"),
        };
        let state = match (self.connected, self.known) {
            (true, _) => tr("Connected", "Conectada"),
            (_, true) => tr("Saved", "Guardada"),
            _ => return format!("{lock} · {} %", self.signal),
        };
        format!("{state} · {lock} · {} %", self.signal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_passwords_cannot_break_the_description() {
        let text = profile("<casa> & \"co\"", Lock::Password("WPA2PSK"), "a<b>&'c'");
        assert!(text.contains("<name>&lt;casa&gt; &amp; &quot;co&quot;</name>"));
        assert!(text.contains("<keyMaterial>a&lt;b&gt;&amp;&apos;c&apos;</keyMaterial>"));
        assert!(text.contains("<keyType>passPhrase</keyType>"));
        assert!(profile("x", Lock::Password("WPA2PSK"), &"a1".repeat(32)).contains("networkKey"));
        assert!(profile("x", Lock::Open, "").contains("<authentication>open</authentication>"));
    }

    #[test]
    fn knows_which_networks_take_a_password() {
        assert_eq!(lock(DOT11_AUTH_ALGO_WPA3_SAE, true), Lock::Password("WPA3SAE"));
        assert_eq!(lock(DOT11_AUTH_ALGO_RSNA, true), Lock::Company);
        assert_eq!(lock(DOT11_AUTH_ALGO_RSNA_PSK, false), Lock::Open);
    }
}
