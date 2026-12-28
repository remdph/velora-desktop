//! The windows Windows has always had for all this, one click away. Those of its own Settings application need Explorer.

use super::{Answer, Change, Done, Group, Panel, Row, Shown, buttons};
use std::path::PathBuf;
use velora_core::i18n::tr;
use velora_core::process;

pub const PANEL: Panel = Panel {
    name: "advanced",
    title: ("Advanced", "Avanzado"),
    glyph: '\u{E90F}',
    words: "control panel registry services device manager disk management event viewer task scheduler group policy panel de control registro servicios administrador de dispositivos discos eventos tareas directivas restaurar sistema",
    read,
    change,
};

/// Name in both languages, what is run and its arguments.
type Tool = (&'static str, &'static str, &'static str, &'static str);

const COMPUTER: &[Tool] = &[
    ("Device manager", "Administrador de dispositivos", "devmgmt.msc", ""),
    ("Disks and partitions", "Discos y particiones", "diskmgmt.msc", ""),
    ("Services", "Servicios", "services.msc", ""),
    ("Task scheduler", "Programador de tareas", "taskschd.msc", ""),
    ("Event viewer", "Visor de eventos", "eventvwr.msc", ""),
    ("Performance", "Rendimiento", "perfmon.exe", ""),
    ("What this computer has", "Qué tiene este equipo", "msinfo32.exe", ""),
    ("DirectX and graphics", "DirectX y gráficos", "dxdiag.exe", ""),
    ("How Windows starts", "Cómo arranca Windows", "msconfig.exe", ""),
    ("Registry", "Registro", "regedit.exe", ""),
    ("Group policy", "Directivas de grupo", "gpedit.msc", ""),
    ("Local security", "Seguridad local", "secpol.msc", ""),
];

const SYSTEM: &[Tool] = &[
    ("Memory, effects and variables", "Memoria, efectos y variables", "SystemPropertiesAdvanced.exe", ""),
    ("Restore points", "Puntos de restauración", "SystemPropertiesProtection.exe", ""),
    ("Go back to a restore point", "Volver a un punto de restauración", "rstrui.exe", ""),
    ("Remote desktop and assistance", "Escritorio remoto y asistencia", "SystemPropertiesRemote.exe", ""),
    ("Parts of Windows", "Características de Windows", "OptionalFeatures.exe", ""),
    ("Programs and features", "Programas y características", "control.exe", "appwiz.cpl"),
    ("Accounts that sign in", "Cuentas que inician sesión", "netplwiz.exe", ""),
    ("Saved passwords", "Contraseñas guardadas", "control.exe", "/name Microsoft.CredentialManager"),
    ("Certificates", "Certificados", "certmgr.msc", ""),
    ("Encrypted disks (BitLocker)", "Discos cifrados (BitLocker)", "control.exe", "/name Microsoft.BitLockerDriveEncryption"),
    ("Backups", "Copias de seguridad", "control.exe", "/name Microsoft.BackupAndRestoreCenter"),
];

const CLASSIC: &[Tool] = &[
    ("Mouse", "Ratón", "control.exe", "main.cpl"),
    ("Keyboard", "Teclado", "control.exe", "main.cpl,@1"),
    ("Sound", "Sonido", "control.exe", "mmsys.cpl"),
    ("Network cards", "Tarjetas de red", "control.exe", "ncpa.cpl"),
    ("Internet options", "Opciones de Internet", "control.exe", "inetcpl.cpl"),
    ("Power", "Energía", "control.exe", "powercfg.cpl"),
    ("Date and time", "Fecha y hora", "control.exe", "timedate.cpl"),
    ("Region", "Región", "control.exe", "intl.cpl"),
    ("Colours of the screen", "Colores de la pantalla", "colorcpl.exe", ""),
    ("Letters of the screen", "Letras de la pantalla", "cttune.exe", ""),
    ("Fonts", "Fuentes", "control.exe", "fonts"),
    ("Firewall", "Cortafuegos", "control.exe", "firewall.cpl"),
    ("Game controllers", "Mandos de juego", "control.exe", "joy.cpl"),
];

/// Pages of the Settings application of Windows that Velora does not have.
const PAGES: &[Tool] = &[
    ("All its settings", "Todos sus ajustes", "ms-settings:", ""),
    ("PIN, face and fingerprint", "PIN, cara y huella", "ms-settings:signinoptions", ""),
    ("Night light", "Luz nocturna", "ms-settings:nightlight", ""),
    ("Languages of Windows", "Idiomas de Windows", "ms-settings:regionlanguage", ""),
    ("Reset this computer", "Restablecer este equipo", "ms-settings:recovery", ""),
    ("Activation", "Activación", "ms-settings:activation", ""),
];

const GROUPS: [(&str, &[Tool]); 4] = [("computer", COMPUTER), ("system", SYSTEM), ("classic", CLASSIC), ("page", PAGES)];

/// Editions of Windows for homes do not have some of them.
fn is_here(tool: &Tool) -> bool {
    let folder = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or(r"C:\Windows".into()));
    tool.2.contains(':') || folder.join("System32").join(tool.2).exists() || folder.join(tool.2).exists()
}

fn rows(name: &str, tools: &[Tool]) -> Vec<Row> {
    let row = |(i, t): (usize, &Tool)| Row::new(format!("{name}:{i}"), tr(t.0, t.1), buttons([tr("Open", "Abrir")]));
    tools.iter().enumerate().filter(|(_, t)| is_here(t)).map(row).collect()
}

fn read() -> Shown {
    let folder = Row::new("panel", tr("Control Panel", "Panel de control"), buttons([tr("Open the folder", "Abrir la carpeta")]))
        .detail(tr("Everything it has, as a folder.", "Todo lo que tiene, como una carpeta.")).glyph('\u{E838}');
    let note = tr("These windows are of Windows, and look like it.", "Estas ventanas son de Windows, y se nota.");
    let needs = tr("They only open with the Windows desktop. Velora offers to change to it, and comes back with Ctrl+Alt+Shift+V.", "Solo se abren con el escritorio de Windows. Velora ofrece cambiar a él, y se vuelve con Ctrl+Alt+Mayús+V.");
    vec![
        Group::new("", vec![folder]).note(note),
        Group::new(tr("The computer", "El equipo"), rows("computer", COMPUTER)),
        Group::new(tr("The system", "El sistema"), rows("system", SYSTEM)),
        Group::new(tr("The classic ones", "Los clásicos"), rows("classic", CLASSIC)),
        Group::new(tr("Settings of Windows", "Configuración de Windows"), rows("page", PAGES)).note(needs),
    ]
    .into()
}

fn change(key: &str, _: Change) -> Answer {
    if key == "panel" {
        process::open_folder(process::CONTROL_PANEL);
        return Ok(Done::Well);
    }
    let Some((name, i)) = key.split_once(':') else { return Ok(Done::Well) };
    let tool = GROUPS.iter().find(|(n, _)| *n == name).and_then(|(_, tools)| tools.get(i.parse::<usize>().ok()?));
    let Some(tool) = tool else { return Ok(Done::Well) };
    let opened = if name == "page" { process::open_windows_page(tool.2) } else { process::open(None, tool.2, tool.3) };
    if opened || name == "page" { Ok(Done::Well) } else { Err(tr("Windows could not open it.", "Windows no pudo abrirlo.").into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name that is wrong would be a button that is missing.
    #[test]
    fn most_of_them_are_in_this_computer() {
        let missing: Vec<&str> = [COMPUTER, SYSTEM, CLASSIC].into_iter().flatten().filter(|t| !is_here(t)).map(|t| t.2).collect();
        println!("{missing:?}");
        assert!(missing.len() <= 3, "{missing:?}");
    }
}
