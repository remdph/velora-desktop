//! Brillo de los monitores por DDC/CI, en un hilo aparte: cada orden tarda decenas de milisegundos y no puede
//! ir dentro del gancho del teclado.

use std::sync::mpsc::{Sender, channel};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::core::BOOL;

/// Recibe cambios en puntos de porcentaje.
pub fn spawn() -> Sender<i32> {
    let (sender, receiver) = channel::<i32>();
    std::thread::spawn(move || {
        while let Ok(mut delta) = receiver.recv() {
            // Agrupa pulsaciones rápidas en un solo cambio.
            while let Ok(more) = receiver.try_recv() {
                delta += more;
            }
            let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(delta as isize)) };
        }
    });
    sender
}

unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, delta: LPARAM) -> BOOL {
    unsafe {
        let mut count = 0;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).is_err() || count == 0 {
            return true.into();
        }
        let mut screens = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(monitor, &mut screens).is_err() {
            return true.into();
        }
        for screen in &screens {
            let handle = screen.hPhysicalMonitor;
            let (mut least, mut now, mut most) = (0, 0, 0);
            if GetMonitorBrightness(handle, &mut least, &mut now, &mut most) != 0 && most > least {
                let next = now as i32 + delta.0 as i32 * (most - least) as i32 / 100;
                SetMonitorBrightness(handle, next.clamp(least as i32, most as i32) as u32);
            }
        }
        let _ = DestroyPhysicalMonitors(&screens);
        true.into()
    }
}
