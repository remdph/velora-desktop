//! La capa con permisos para atender también a las ventanas de administrador.
//!
//! Windows no deja que un programa normal lea ni escriba teclas en ellas. Lo decide la integridad del programa, que
//! solo sube con el permiso de un administrador. Para pedirlo una única vez se instala una copia en Archivos de
//! programa, donde nadie más puede cambiarla, y una tarea que la abre cuando el escritorio la necesita.
//!
//! Antes de escuchar nada, la copia renuncia a ser administrador: conserva la integridad, que es lo que cuenta para
//! las teclas, y no puede tocar nada más que lo que ya podía el usuario.

use std::path::PathBuf;
use std::time::Duration;
use velora_core::ipc::{self, Command};
use velora_core::reg::{self, HKLM};
use velora_core::win::{Handle, window_pid};
use velora_core::{log, process};
use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::TaskScheduler::{ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN, TaskScheduler};
use windows::Win32::System::Threading::{CreateProcessAsUserW, GetCurrentProcess, NORMAL_PRIORITY_CLASS, OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{BSTR, Error, HSTRING, PWSTR, Result};

pub const PROGRAM: &str = "velora-keys.exe";

/// Cambia cuando el escritorio y la capa dejan de entenderse. Con otro, la copia instalada no se usa.
const PROTOCOL: u32 = 1;
const NAME: &str = if cfg!(debug_assertions) { "Velora Dev" } else { "Velora" };

fn key() -> String {
    format!(r"SOFTWARE\{NAME}\Keyboard")
}

fn folder() -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        Some(PathBuf::from(path?).join(NAME))
    }
}

fn copy() -> Option<PathBuf> {
    folder().map(|f| f.join(PROGRAM))
}

/// Si está instalada y se entiende con esta versión.
pub fn is_ready() -> bool {
    reg::dword(HKLM, &key(), "Protocol") == Some(PROTOCOL) && copy().is_some_and(|p| p.exists())
}

/// Si hay algo que quitar.
pub fn is_installed() -> bool {
    reg::dword(HKLM, &key(), "Protocol").is_some()
}

/// Si la copia instalada es de otra versión.
pub fn is_older() -> bool {
    let read = |path: Option<PathBuf>| path.and_then(|p| std::fs::read(p).ok());
    is_installed() && read(copy()) != read(process::component(PROGRAM))
}

/// Si esta cuenta es de administrador pero trabaja sin serlo, que es cuando sirve pedirlo.
pub fn can_ask() -> bool {
    unsafe {
        let Ok(token) = own_token(TOKEN_QUERY) else { return false };
        let (mut kind, mut size) = (TOKEN_ELEVATION_TYPE::default(), 0);
        let room = size_of_val(&kind) as u32;
        let known = GetTokenInformation(token.0, TokenElevationType, Some((&raw mut kind).cast()), room, &mut size);
        known.is_ok() && kind == TokenElevationTypeLimited
    }
}

/// Pide permiso a Windows para instalarla o quitarla, y llama a `done` al terminar, aunque el usuario diga que no. El
/// escritorio se entera solo, y cambia de capa.
pub fn ask(on: bool, done: impl FnOnce() + Send + 'static) {
    let Some(program) = process::component(PROGRAM) else { return done() };
    std::thread::spawn(move || {
        process::run_as_administrator_and_wait(&program.to_string_lossy(), if on { "--install" } else { "--remove" });
        done();
    });
}

unsafe fn own_token(access: TOKEN_ACCESS_MASK) -> Result<Handle> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut token)? };
    Ok(Handle(token))
}

/// El identificador del usuario, como texto.
fn user() -> Result<String> {
    unsafe {
        let token = own_token(TOKEN_QUERY)?;
        let mut size = 0;
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut size);
        // Alineado para la estructura que va al principio.
        let mut buffer = vec![0u64; size as usize / 8 + 1];
        GetTokenInformation(token.0, TokenUser, Some(buffer.as_mut_ptr().cast()), size, &mut size)?;
        let sid = (*(buffer.as_ptr() as *const TOKEN_USER)).User.Sid;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(sid, &mut text)?;
        let user = text.to_string().unwrap_or_default();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(user)
    }
}

fn tasks() -> Result<ITaskFolder> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let none = VARIANT::default();
        service.Connect(&none, &none, &none, &none)?;
        service.GetFolder(&BSTR::from("\\"))
    }
}

/// Cada usuario tiene la suya.
fn task(user: &str) -> BSTR {
    BSTR::from(format!("{NAME} Keyboard {user}"))
}

fn description(program: &str, user: &str) -> String {
    let program = program.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>Velora</Author><Description>Lets the keyboard shortcuts of Velora work in every program, also in those that run as administrator.</Description></RegistrationInfo>
  <Principals><Principal id="User"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="User"><Exec><Command>{program}</Command><Arguments>--everywhere</Arguments></Exec></Actions>
</Task>"#
    )
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// La instala. Solo funciona como administrador.
pub fn install() -> std::result::Result<(), String> {
    let folder = folder().ok_or("no program files")?;
    let own = std::env::current_exe().map_err(text)?;
    std::fs::create_dir_all(&folder).map_err(text)?;
    let place = folder.join(PROGRAM);
    if place.exists() {
        // En uso no se puede sobrescribir, pero sí apartar.
        let old = folder.join(format!("{PROGRAM}.old"));
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&place, &old).map_err(text)?;
    }
    std::fs::copy(own, &place).map_err(text)?;
    let user = user().map_err(text)?;
    // El usuario la puede poner en marcha, pero no cambiar.
    let rights = format!("D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;{user})");
    let none = VARIANT::default();
    let xml = BSTR::from(description(&place.to_string_lossy(), &user));
    unsafe {
        tasks()
            .and_then(|t| t.RegisterTask(&task(&user), &xml, TASK_CREATE_OR_UPDATE.0, &none, &none, TASK_LOGON_INTERACTIVE_TOKEN, &VARIANT::from(BSTR::from(rights))))
            .map_err(text)?;
    }
    reg::set_dword(HKLM, &key(), "Protocol", PROTOCOL)?;
    ipc::send(ipc::DESKTOP_CLASS, Command::RestartKeyboard);
    Ok(())
}

/// Quita la copia y la tarea de este usuario. Solo funciona como administrador.
pub fn remove() -> std::result::Result<(), String> {
    let user = user().map_err(text)?;
    // Puede que nunca llegara a existir.
    let _ = tasks().and_then(|t| unsafe { t.DeleteTask(&task(&user), 0) });
    let _ = reg::delete_key(HKLM, &key());
    reg::delete_if_empty(HKLM, &format!(r"SOFTWARE\{NAME}"));
    ipc::send(ipc::DESKTOP_CLASS, Command::RestartKeyboard);
    if let Some(folder) = folder() {
        for name in [PROGRAM.to_owned(), format!("{PROGRAM}.old")] {
            let path = folder.join(name);
            // La que esté en marcha tarda un momento en cerrarse.
            for _ in 0..40 {
                if !path.exists() || std::fs::remove_file(&path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let _ = std::fs::remove_dir(folder);
    }
    Ok(())
}

/// La pone en marcha, sin que Windows pregunte nada.
pub fn start() -> Result<()> {
    let user = user()?;
    unsafe { tasks()?.GetTask(&task(&user))?.Run(&VARIANT::default())? };
    Ok(())
}

/// Lo primero que hace al abrirla la tarea: seguir en otro proceso que ya no es administrador.
///
/// Hasta entonces no escribe en ningún archivo, porque los del usuario podrían llevar a otro sitio.
pub fn begin() -> Result<()> {
    let desktop = ipc::find(ipc::DESKTOP_CLASS).map(window_pid).ok_or_else(Error::empty)?;
    unsafe {
        let token = own_token(TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY)?;
        let mut administrators = [0u64; SECURITY_MAX_SID_SIZE as usize / 8 + 1];
        let sid = PSID(administrators.as_mut_ptr().cast());
        let mut size = size_of_val(&administrators) as u32;
        CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(sid), &mut size)?;
        let mut weaker = HANDLE::default();
        let without = [SID_AND_ATTRIBUTES { Sid: sid, Attributes: 0 }];
        CreateRestrictedToken(token.0, DISABLE_MAX_PRIVILEGE, Some(&without), None, None, &mut weaker)?;
        let weaker = Handle(weaker);
        let exe = std::env::current_exe().map_err(|_| Error::empty())?;
        let mut line: Vec<u16> = format!("\"{}\" --serve {desktop}", exe.display()).encode_utf16().chain([0]).collect();
        let exe = HSTRING::from(exe.as_path());
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut info = PROCESS_INFORMATION::default();
        CreateProcessAsUserW(Some(weaker.0), &exe, Some(PWSTR(line.as_mut_ptr())), None, None, false, NORMAL_PRIORITY_CLASS, None, None, &startup, &mut info)?;
        drop((Handle(info.hProcess), Handle(info.hThread)));
    }
    Ok(())
}

/// Abre la capa para este programa: la que llega a todas partes si está instalada, y si no la normal.
pub fn open() {
    std::thread::spawn(|| {
        if is_ready() {
            match start() {
                Ok(()) => {
                    // Puede tardar un poco si el equipo acaba de arrancar.
                    for _ in 0..50 {
                        std::thread::sleep(Duration::from_millis(100));
                        if ipc::find(ipc::KEYS_CLASS).is_some() {
                            return;
                        }
                    }
                    log!("the keyboard layer for every program did not start");
                }
                Err(e) => log!("keyboard layer for every program: {e}"),
            }
        }
        match process::component(PROGRAM) {
            Some(exe) => {
                if let Err(e) = process::spawn(&exe, &format!("--serve {}", std::process::id())) {
                    log!("keyboard layer: {e}");
                }
            }
            None => log!("{PROGRAM} is missing"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_is_for_this_user_and_survives_odd_folders() {
        let xml = description(r"C:\Program Files\A & B\velora-keys.exe", "S-1-5-21-1");
        assert!(xml.contains("<UserId>S-1-5-21-1</UserId>") && xml.contains(r"C:\Program Files\A &amp; B\velora-keys.exe"));
        assert!(user().unwrap().starts_with("S-1-5-"));
    }
}
