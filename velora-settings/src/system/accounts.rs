//! Who uses the computer, and what it is called.

use super::{Answer, Button, Change, Control, Done, Group, Panel, Row, Shown, helper, part, power};
use std::sync::Mutex;
use velora_core::i18n::tr;
use windows::Win32::NetworkManagement::NetManagement::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

pub const PANEL: Panel = Panel {
    name: "accounts",
    title: ("Accounts", "Cuentas"),
    glyph: '\u{E77B}',
    words: "user password administrator family computer name usuario contraseña administrador familia nombre del equipo",
    read,
    change,
};

/// What is being written to change the password. It is never shown nor saved.
static PASSWORDS: Mutex<[String; 3]> = Mutex::new([String::new(), String::new(), String::new()]);

struct User {
    name: String,
    full: String,
    admin: bool,
    /// Signs in with an account of Microsoft.
    online: bool,
}

/// Goes through a list the network functions of Windows hand over, and gives it back.
fn entries<T, R>(ask: impl FnOnce(*mut *mut u8, *mut u32) -> u32, each: impl Fn(&T) -> R) -> Vec<R> {
    let (mut raw, mut count) = (std::ptr::null_mut(), 0);
    if ask(&mut raw, &mut count) != 0 || raw.is_null() {
        return Vec::new();
    }
    unsafe {
        let found = std::slice::from_raw_parts(raw.cast::<T>(), count as usize).iter().map(each).collect();
        NetApiBufferFree(Some(raw.cast()));
        found
    }
}

/// The group of administrators has a different name in each language.
fn administrators() -> String {
    use windows::Win32::Security::{CreateWellKnownSid, LookupAccountSidW, PSID, SID_NAME_USE, WinBuiltinAdministratorsSid};
    unsafe {
        let mut memory = [0u8; 68];
        let (sid, mut size) = (PSID(memory.as_mut_ptr().cast()), 68);
        let _ = CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(sid), &mut size);
        let (mut name, mut domain, mut kind) = ([0u16; 256], [0u16; 256], SID_NAME_USE::default());
        let (mut a, mut b) = (256, 256);
        let _ = LookupAccountSidW(PCWSTR::null(), sid, Some(PWSTR(name.as_mut_ptr())), &mut a, Some(PWSTR(domain.as_mut_ptr())), &mut b, &mut kind);
        velora_core::win::from_wide(&name)
    }
}

fn users() -> Vec<User> {
    let group = administrators();
    let word = |p: PWSTR| if p.is_null() { String::new() } else { unsafe { p.to_string() }.unwrap_or_default() };
    let all = entries(
        |raw, count| unsafe { NetUserEnum(PCWSTR::null(), 20, FILTER_NORMAL_ACCOUNT, raw, MAX_PREFERRED_LENGTH, count, &mut 0, None) },
        |u: &USER_INFO_20| (word(u.usri20_name), word(u.usri20_full_name), u.usri20_flags),
    );
    all.into_iter().filter(|(.., flags)| !flags.contains(UF_ACCOUNTDISABLE)).map(|(name, full, _)| {
        let groups = entries(
            |raw, count| unsafe { NetUserGetLocalGroups(PCWSTR::null(), &HSTRING::from(&name), 0, 0, raw, MAX_PREFERRED_LENGTH, count, &mut 0) },
            |g: &LOCALGROUP_USERS_INFO_0| word(g.lgrui0_name),
        );
        let admin = groups.contains(&group);
        User { online: is_online(&name), name, full, admin }
    }).collect()
}

fn is_online(name: &str) -> bool {
    let mut raw = std::ptr::null_mut();
    unsafe {
        if NetUserGetInfo(PCWSTR::null(), &HSTRING::from(name), 24, &mut raw) != 0 || raw.is_null() {
            return false;
        }
        let online = (*raw.cast::<USER_INFO_24>()).usri24_internet_identity.as_bool();
        NetApiBufferFree(Some(raw.cast()));
        online
    }
}

fn own_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

fn kind(user: &User) -> String {
    let admin = if user.admin { tr("Administrator", "Administrador") } else { tr("Standard", "Estándar") };
    if user.online { format!("{admin} · Microsoft") } else { admin.to_owned() }
}

fn read() -> Shown {
    let users = users();
    let own = own_name();
    let me = users.iter().find(|u| u.name.eq_ignore_ascii_case(&own));
    let mut mine = vec![Row::new("me", me.map(|u| u.full.clone()).filter(|f| !f.is_empty()).unwrap_or(own.clone()), Control::None).detail(me.map(kind).unwrap_or(own.clone())).glyph('\u{E77B}')];
    if let Some(on) = power::asks_password() {
        mine.push(Row::new("ask", tr("Ask for the password when it wakes up", "Pedir la contraseña al despertar"), Control::Switch(on)));
    }
    let written = PASSWORDS.lock().unwrap().clone();
    let hint = |i: usize| if written[i].is_empty() { tr("Write it", "Escríbela").to_owned() } else { "•".repeat(8) };
    let password = vec![
        Row::new("password:0", tr("The one you have", "La que tienes"), Control::Secret(hint(0))),
        Row::new("password:1", tr("The new one", "La nueva"), Control::Secret(hint(1))),
        Row::new("password:2", tr("The new one again", "La nueva otra vez"), Control::Secret(hint(2))),
        Row::new("password-set", tr("Change the password", "Cambiar la contraseña"), super::primary(tr("Change", "Cambiar"))),
    ];
    let mut others = Vec::new();
    for user in users.iter().filter(|u| !u.name.eq_ignore_ascii_case(&own)) {
        let plain = |label: &str, question: Option<String>| Button { label: label.to_owned(), primary: false, question };
        let ask = format!("{} «{}»? {}", tr("Remove the account", "¿Quitar la cuenta"), user.name, tr("Its files stay on the disk.", "Sus archivos se quedan en el disco."));
        let role = if user.admin { tr("Make it standard", "Hacerla estándar") } else { tr("Make it administrator", "Hacerla administradora") };
        let both = vec![plain(tr("Remove", "Quitar"), Some(ask)), plain(role, None)];
        let title = if user.full.is_empty() { user.name.clone() } else { user.full.clone() };
        others.push(Row::new(format!("user:{}", user.name), title, Control::Buttons(both)).detail(kind(user)).glyph('\u{E77B}'));
    }
    others.push(Row::new("add", tr("Add an account", "Añadir una cuenta"), Control::Field { text: String::new(), hint: tr("Name", "Nombre").into() })
        .detail(tr("Whoever it is chooses the password when signing in for the first time.", "Quien la use elige la contraseña al entrar por primera vez.")).glyph('\u{E710}'));
    let computer = std::env::var("COMPUTERNAME").unwrap_or_default();
    let name = Row::new("computer", tr("Name", "Nombre"), Control::Field { text: computer.clone(), hint: computer })
        .detail(tr("It changes when it restarts. Letters, digits and hyphens.", "Cambia al reiniciar. Letras, números y guiones."));
    let mut groups = vec![Group::new(tr("You", "Tú"), mine)];
    if me.is_some_and(|u| !u.online) {
        groups.push(Group::new(tr("Your password", "Tu contraseña"), password));
    } else {
        groups[0].note = tr("The password is that of your Microsoft account. It is changed on its web site.", "La contraseña es la de tu cuenta de Microsoft. Se cambia en su sitio web.").into();
    }
    groups.push(Group::new(tr("Others", "Otras personas"), others));
    groups.push(Group::new(tr("This computer", "Este equipo"), vec![name]));
    groups.into()
}

fn change_password() -> Result<(), String> {
    let [old, new, again] = std::mem::take(&mut *PASSWORDS.lock().unwrap());
    if new != again {
        return Err(tr("The new ones are not the same.", "Las nuevas no coinciden.").into());
    }
    let (old, new) = (HSTRING::from(old), HSTRING::from(new));
    match unsafe { NetUserChangePassword(PCWSTR::null(), &HSTRING::from(own_name()), &old, &new) } {
        0 => Ok(()),
        86 => Err(tr("The one you have is not that.", "La que tienes no es esa.").into()),
        2245 => Err(tr("It is too short, or like others you have used.", "Es demasiado corta o se parece a otras que ya usaste.").into()),
        code => Err(format!("{} {code}", tr("Windows did not accept it. Error", "Windows no la aceptó. Error"))),
    }
}

/// Names Windows accepts for an account.
pub fn is_name(name: &str) -> bool {
    let odd = |c: char| c.is_control() || r#""/\[]:;|=,+*?<>@"#.contains(c);
    (1..=20).contains(&name.chars().count()) && !name.contains(odd) && !name.ends_with('.') && name.trim() == name
}

/// With permission: an account that has to choose its password the first time.
pub fn add(name: &str) -> Result<(), String> {
    super::output("net.exe", &["user", name, "/add", "/logonpasswordchg:yes"]).map(drop).ok_or(tr("Windows did not create it.", "Windows no la creó.").into())
}

pub fn remove(name: &str) -> Result<(), String> {
    match unsafe { NetUserDel(PCWSTR::null(), &HSTRING::from(name)) } {
        0 => Ok(()),
        code => Err(format!("{} {code}", tr("Windows did not remove it. Error", "Windows no la quitó. Error"))),
    }
}

pub fn set_admin(name: &str, admin: bool) -> Result<(), String> {
    let what = if admin { "/add" } else { "/delete" };
    super::output("net.exe", &["localgroup", &administrators(), name, what]).map(drop).ok_or(tr("Windows did not accept it.", "Windows no lo aceptó.").into())
}

fn change(key: &str, change: Change) -> Answer {
    if let (Some(i), Change::Write(text)) = (part(key, "password"), &change) {
        if let Some(place) = i.parse::<usize>().ok().filter(|i| *i < 3) {
            PASSWORDS.lock().unwrap()[place].clone_from(text);
        }
        return Ok(Done::Well);
    }
    if let (Some(name), Change::Press(i)) = (part(key, "user"), &change) {
        let admin = users().iter().any(|u| u.name == name && u.admin);
        let words = if *i == 0 { ["remove-user", name] } else if admin { ["standard-user", name] } else { ["admin-user", name] };
        helper::quick(&words)?;
        return Ok(Done::Well);
    }
    match (key, change) {
        ("ask", Change::Switch(on)) => helper::quick(&["ask-password", if on { "on" } else { "off" }])?,
        ("password-set", _) => change_password()?,
        ("add", Change::Write(name)) if !name.is_empty() => {
            if !is_name(&name) {
                return Err(tr("That name cannot be used.", "Ese nombre no se puede usar.").into());
            }
            helper::quick(&["add-user", &name])?;
        }
        ("computer", Change::Write(name)) if !name.is_empty() => {
            if !helper::is_computer_name(&name) {
                return Err(tr("Only letters, digits and hyphens, up to fifteen.", "Solo letras, números y guiones, hasta quince.").into());
            }
            helper::quick(&["rename-computer", &name])?;
        }
        _ => {}
    }
    Ok(Done::Well)
}

#[cfg(test)]
mod tests {
    use super::is_name;

    #[test]
    fn names_of_accounts() {
        assert!(is_name("Ana") && is_name("Ana María") && is_name("ñu"));
        for name in ["", " a", "a.", "a/b", "a\"b", "this name is far too long"] {
            assert!(!is_name(name), "{name}");
        }
    }
}
