//! Lo que se le pregunta o se le pide a Windows.

use std::{path::PathBuf, sync::OnceLock, time::{Duration, Instant}};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND},
        Globalization::GetUserDefaultUILanguage,
        Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            Services::*,
        },
        UI::{
            Shell::*,
            WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW},
        },
    },
    core::{GUID, HSTRING, PCWSTR, PWSTR, Result, w},
};

pub struct Folders {
    pub local: PathBuf,
    pub roaming: PathBuf,
    pub windows: PathBuf,
    pub program_data: PathBuf,
    /// Nunca se borran, ni ninguna carpeta que las contenga.
    pub system: Vec<PathBuf>,
    /// Además, tampoco nada de lo que tienen dentro.
    pub personal: Vec<PathBuf>,
}

/// Copia un texto que reservó Windows y libera el original.
pub unsafe fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { String::from_utf16_lossy(p.as_wide()) };
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(|p| PathBuf::from(unsafe { take(p) }))
}

pub fn folders() -> &'static Folders {
    static F: OnceLock<Folders> = OnceLock::new();
    F.get_or_init(|| {
        let get = |id: &GUID| known(id).unwrap_or_default();
        let many = |ids: &[&GUID]| ids.iter().filter_map(|i| known(i)).filter(|p| p.is_absolute()).collect::<Vec<_>>();
        Folders {
            local: get(&FOLDERID_LocalAppData),
            roaming: get(&FOLDERID_RoamingAppData),
            windows: get(&FOLDERID_Windows),
            program_data: get(&FOLDERID_ProgramData),
            system: many(&[
                &FOLDERID_Profile, &FOLDERID_LocalAppData, &FOLDERID_RoamingAppData, &FOLDERID_ProgramData,
                &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_Windows, &FOLDERID_System,
            ]),
            personal: many(&[
                &FOLDERID_Documents, &FOLDERID_Desktop, &FOLDERID_Pictures, &FOLDERID_Videos, &FOLDERID_Music, &FOLDERID_Downloads,
            ]),
        }
    })
}

pub fn is_admin() -> bool {
    static A: OnceLock<bool> = OnceLock::new();
    *A.get_or_init(|| unsafe { IsUserAnAdmin() }.as_bool())
}

pub fn speaks_spanish() -> bool {
    let language = unsafe { GetUserDefaultUILanguage() };
    language & 0x3ff == 0x0a
}

/// `false` si la persona desactivó las animaciones en Windows.
pub fn wants_motion() -> bool {
    let mut on = windows::core::BOOL(1);
    let r = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    r.is_err() || on.as_bool()
}

pub fn is_running(exe: &str) -> bool {
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        let mut found = false;
        while more && !found {
            let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            found = String::from_utf16_lossy(&e.szExeFile[..end]).eq_ignore_ascii_case(exe);
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Bytes y elementos de la papelera de todas las unidades.
pub fn recycle_bin() -> (u64, u64) {
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    match unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut i) } {
        Ok(()) => (i.i64Size.max(0) as u64, i.i64NumItems.max(0) as u64),
        Err(_) => (0, 0),
    }
}

pub fn empty_recycle_bin() -> bool {
    unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) }.is_ok()
}

/// Detiene un servicio y lo vuelve a iniciar al terminar, si estaba en marcha.
pub struct PausedService {
    manager: SC_HANDLE,
    service: SC_HANDLE,
    restart: bool,
}

impl PausedService {
    pub fn new(name: &str) -> Result<Self> {
        unsafe {
            let manager = OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?;
            let service = match OpenServiceW(manager, &HSTRING::from(name), SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS) {
                Ok(s) => s,
                Err(e) => {
                    let _ = CloseServiceHandle(manager);
                    return Err(e);
                }
            };
            let mut me = Self { manager, service, restart: false };
            if me.state()? != SERVICE_STOPPED {
                me.restart = true;
                ControlService(service, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default())?;
                let start = Instant::now();
                while me.state()? != SERVICE_STOPPED {
                    if start.elapsed() > Duration::from_secs(30) {
                        return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
            Ok(me)
        }
    }
    fn state(&self) -> Result<SERVICE_STATUS_CURRENT_STATE> {
        let mut s = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(self.service, &mut s) }?;
        Ok(s.dwCurrentState)
    }
}

impl Drop for PausedService {
    fn drop(&mut self) {
        unsafe {
            if self.restart {
                let _ = StartServiceW(self.service, None);
            }
            let _ = CloseServiceHandle(self.service);
            let _ = CloseServiceHandle(self.manager);
        }
    }
}

pub struct Disk {
    pub letter: char,
    pub free: u64,
    pub total: u64,
}

/// Unidades fijas, con la de Windows primero.
pub fn disks() -> Vec<Disk> {
    let mask = unsafe { GetLogicalDrives() };
    let mut list = Vec::new();
    for letter in ('A'..='Z').filter(|c| mask & (1 << (*c as u8 - b'A')) != 0) {
        let root = HSTRING::from(format!("{letter}:\\"));
        const FIXED: u32 = 3;
        let (mut free, mut total) = (0, 0);
        if unsafe { GetDriveTypeW(&root) } == FIXED && unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None) }.is_ok() && total > 0 {
            list.push(Disk { letter, free, total });
        }
    }
    let home = folders().windows.to_string_lossy().chars().next().unwrap_or('C').to_ascii_uppercase();
    list.sort_by_key(|d| (d.letter != home, d.letter));
    list
}

/// Abre un archivo, carpeta o `shell:` como lo haría el Explorador.
pub fn shell_open(file: &str, args: Option<&str>, verb: PCWSTR) -> Result<()> {
    let (file, args) = (HSTRING::from(file), HSTRING::from(args.unwrap_or_default()));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut i) }
}

/// Abre otra copia con permisos de administrador; Windows pide la confirmación.
pub fn relaunch_as_admin() -> bool {
    std::env::current_exe().is_ok_and(|p| shell_open(&p.to_string_lossy(), None, w!("runas")).is_ok())
}

/// Pinta la barra de título del color de la ventana (Windows 11; en Windows 10 solo claro u oscuro).
pub fn paint_title_bar(hwnd: isize, dark: bool, back: u32, text: u32) {
    let hwnd = HWND(hwnd as _);
    let bgr = |c: u32| ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff);
    let (dark, back, text) = (u32::from(dark), bgr(back), bgr(text));
    for (what, value) in [(DWMWA_USE_IMMERSIVE_DARK_MODE, dark), (DWMWA_CAPTION_COLOR, back), (DWMWA_TEXT_COLOR, text)] {
        let _ = unsafe { DwmSetWindowAttribute(hwnd, what, &value as *const u32 as _, 4) };
    }
}

/// COM en este hilo, mientras viva el valor.
pub struct Com(bool);
impl Com {
    pub fn new() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}
