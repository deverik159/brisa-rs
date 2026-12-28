//! Encuentra el teclado AULA y abre su configurador oficial. Brisa nunca le envía órdenes:
//! el protocolo no está publicado y un comando equivocado podría desconfigurarlo.

use crate::{desktop::failure, sys};
use std::{path::Path, process::Command};
use windows::{
    Win32::{
        Devices::HumanInterfaceDevice::HidD_GetProductString,
        Foundation::CloseHandle,
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        UI::Input::{GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICENAME},
    },
    core::{HSTRING, Result},
};

const HUB: &str = "https://hub.aulacn.com/";
/// AULA MINI 60 HE PRO por cable.
const USB_ID: &str = "vid_0c45&pid_80a2";

/// Las direcciones de los teclados y ratones conectados.
fn devices() -> Vec<String> {
    let size = size_of::<RAWINPUTDEVICELIST>() as u32;
    unsafe {
        let mut n = 0;
        GetRawInputDeviceList(None, &mut n, size);
        let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize + 8];
        n = list.len() as u32;
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut n, size);
        if got == u32::MAX {
            return vec![];
        }
        list[..got as usize].iter().filter_map(|d| {
            let (mut text, mut n) = ([0u16; 1024], 1024);
            let got = GetRawInputDeviceInfoW(Some(d.hDevice), RIDI_DEVICENAME, Some(text.as_mut_ptr() as _), &mut n);
            (got != u32::MAX && got > 0).then(|| String::from_utf16_lossy(&text[..got as usize]).trim_end_matches('\0').to_string())
        }).collect()
    }
}

/// El nombre que da el propio teclado, o `None` si no está conectado.
pub fn find() -> Option<String> {
    let path = devices().into_iter().find(|d| d.to_lowercase().contains(USB_ID))?;
    Some(product(&path).unwrap_or("MINI 60 HE PRO".into()))
}

fn product(path: &str) -> Option<String> {
    let mut text = [0u16; 127];
    unsafe {
        // Acceso 0: solo consulta la descripción, sin leer teclas ni escribir.
        let h = CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let ok = HidD_GetProductString(h, text.as_mut_ptr() as _, size_of_val(&text) as u32);
        let _ = CloseHandle(h);
        ok.then_some(())?;
    }
    let n = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..n]).trim().to_string()).filter(|s| !s.is_empty())
}

fn browser() -> Option<String> {
    const PATHS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";
    ["msedge.exe", "chrome.exe"].iter().flat_map(|n| [windows_registry::LOCAL_MACHINE, windows_registry::CURRENT_USER].map(|r| r.open(format!(r"{PATHS}\{n}")).and_then(|k| k.get_string("")).ok()))
        .flatten().map(|p| p.trim_matches('"').to_string()).find(|p| Path::new(p).is_file())
}

/// En una ventana propia, sin pestañas y con un perfil separado del navegador de siempre.
pub fn open_hub() -> Result<()> {
    let exe = browser().ok_or_else(|| failure("browser"))?;
    let profile = sys::folders().local.join(r"Brisa-rs\aula-hub");
    Command::new(exe).arg(format!("--app={HUB}")).arg(format!("--user-data-dir={}", profile.display()))
        .args(["--window-size=1280,860", "--no-first-run", "--no-default-browser-check"]).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_without_touching() {
        let all = devices();
        assert!(all.iter().any(|d| d.starts_with(r"\\?\")), "{all:?}");
        println!("{} dispositivos, teclado AULA: {:?}, navegador: {:?}", all.len(), find(), browser());
    }
}
