//! Lo que cambia el escritorio en vivo: fondo, punteros, iconos y el propio Explorador.

use crate::{originals::sandbox, sys};
use std::{fs, os::windows::fs::MetadataExt, path::Path, sync::Mutex, time::Duration};
use windows::{
    Win32::{
        Foundation::{E_FAIL, FILETIME, LPARAM, WPARAM},
        Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_SYSTEM, FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW},
        System::{
            Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ, STGM_READWRITE},
            RestartManager::*,
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
            WindowsProgramming::{GetPrivateProfileStringW, WritePrivateProfileStringW},
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{Error, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

/// En las pruebas no se toca el escritorio: solo se apunta lo que se habría hecho.
pub static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn pretend(what: impl Into<String>) -> bool {
    let test = sandbox::prefix().is_some();
    if test {
        LOG.lock().unwrap().push(what.into());
    }
    test
}

// ---------- Fondo ----------

fn wallpapers() -> Result<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
}

/// Cada pantalla puede tener un fondo distinto, así que se apuntan todos.
pub fn capture_wallpaper() -> Result<String> {
    if sandbox::prefix().is_some() {
        return Ok("4\npantalla|C:\\antes.jpg".into());
    }
    unsafe {
        let d = wallpapers()?;
        let mut lines = vec![d.GetPosition()?.0.to_string()];
        for i in 0..d.GetMonitorDevicePathCount()? {
            // Una pantalla recién desconectada no impide apuntar las demás.
            let Ok(m) = d.GetMonitorDevicePathAt(i).map(|p| sys::take(p)) else { continue };
            if !m.is_empty() && let Ok(p) = d.GetWallpaper(&HSTRING::from(&m)) {
                lines.push(format!("{m}|{}", sys::take(p)));
            }
        }
        Ok(lines.join("\n"))
    }
}

pub fn set_wallpaper(file: &str) -> Result<()> {
    if pretend(format!("fondo {file}")) {
        return Ok(());
    }
    unsafe { wallpapers()?.SetWallpaper(PCWSTR::null(), &HSTRING::from(file)) }
}

pub fn set_position(position: i32) -> Result<()> {
    if pretend(format!("ajuste {position}")) {
        return Ok(());
    }
    unsafe { wallpapers()?.SetPosition(DESKTOP_WALLPAPER_POSITION(position)) }
}

/// Devuelve las imágenes que ya no existen.
pub fn restore_wallpaper(saved: &str) -> Result<Vec<String>> {
    if pretend(format!("restaurar {saved}")) {
        return Ok(vec![]);
    }
    let mut gone = Vec::new();
    unsafe {
        let d = wallpapers()?;
        let mut lines = saved.lines();
        let position = lines.next().and_then(|p| p.parse().ok()).unwrap_or(DWPOS_FILL.0);
        for (monitor, path) in lines.filter_map(|l| l.rsplit_once('|')) {
            if !path.is_empty() && !Path::new(path).is_file() {
                gone.push(path.to_string());
                continue;
            }
            // Una pantalla que ya no está conectada no impide restaurar las demás.
            let _ = d.SetWallpaper(&HSTRING::from(monitor), &HSTRING::from(path));
        }
        d.SetPosition(DESKTOP_WALLPAPER_POSITION(position))?;
    }
    Ok(gone)
}

// ---------- Avisar a Windows ----------

pub fn reload_cursors() {
    if !pretend("punteros") {
        let _ = unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_SENDCHANGE) };
    }
}

pub fn refresh_icons() {
    if pretend("iconos") {
        return;
    }
    let tool = sys::folders().system32.join("ie4uinit.exe");
    if let Ok(Some(p)) = sys::start(&tool.to_string_lossy(), "-show", PCWSTR::null()) {
        p.wait();
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_FLUSH, None, None) };
}

pub fn theme_changed() {
    if !pretend("colores") {
        let text = w!("ImmersiveColorSet");
        unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(text.0 as isize), SMTO_ABORTIFHUNG, 300, None) };
    }
}

// ---------- Reiniciar el Explorador ----------

/// Con el Administrador de reinicio de Windows, el mismo de los instaladores: lo pide, no lo mata, y lo vuelve a abrir
/// con los permisos normales. `false` si no quiso cerrarse.
pub fn restart_explorer() -> Result<bool> {
    if pretend("explorador") {
        return Ok(true);
    }
    let explorer = sys::folders().windows.join("explorer.exe");
    let all: Vec<RM_UNIQUE_PROCESS> = sys::own_processes("explorer.exe").into_iter().filter_map(started).collect();
    let closed = if all.is_empty() { Ok(true) } else { restart(&all) };
    // Nunca se deja a la persona sin barra de tareas.
    if !shell_is_there() {
        let _ = sys::shell_open(&explorer.to_string_lossy(), None, PCWSTR::null());
        shell_is_there();
    }
    closed
}

fn started(id: u32) -> Option<RM_UNIQUE_PROCESS> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let (mut start, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
        let [a, b, c] = &mut other;
        let r = GetProcessTimes(p, &mut start, a, b, c);
        let _ = windows::Win32::Foundation::CloseHandle(p);
        r.ok().map(|()| RM_UNIQUE_PROCESS { dwProcessId: id, ProcessStartTime: start })
    }
}

fn restart(all: &[RM_UNIQUE_PROCESS]) -> Result<bool> {
    unsafe {
        let (mut session, mut key) = (0, [0u16; 64]);
        RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).ok()?;
        let r = RmRegisterResources(session, None, Some(all), None).ok().map(|()| {
            let closed = RmShutdown(session, 0, None).is_ok();
            if closed {
                clear_icon_cache();
            }
            // Lo que se haya cerrado se vuelve a abrir siempre.
            let _ = RmRestart(session, None, None);
            closed
        });
        let _ = RmEndSession(session);
        r
    }
}

fn shell_is_there() -> bool {
    (0..32).any(|_| {
        let there = !unsafe { GetShellWindow() }.is_invalid();
        if !there {
            std::thread::sleep(Duration::from_millis(250));
        }
        there
    })
}

/// Solo son copias de los iconos; Windows las vuelve a crear.
fn clear_icon_cache() {
    for e in fs::read_dir(sys::folders().local.join(r"Microsoft\Windows\Explorer")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.starts_with("iconcache_") && name.ends_with(".db") {
            let _ = fs::remove_file(e.path());
        }
    }
}

// ---------- Icono de carpetas y accesos directos ----------

/// Mientras viva, el archivo se puede escribir; al terminar recupera sus atributos.
struct Unlocked<'a>(&'a Path, u32);
impl<'a> Unlocked<'a> {
    fn new(file: &'a Path) -> Self {
        // Uno nuevo queda como los de Windows: oculto y de sistema.
        let old = fs::metadata(file).map_or((FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM).0, |m| m.file_attributes());
        set_attributes(file, FILE_ATTRIBUTE_NORMAL.0);
        Self(file, old)
    }
}
impl Drop for Unlocked<'_> {
    fn drop(&mut self) {
        set_attributes(self.0, self.1);
    }
}
pub fn set_attributes(path: &Path, value: u32) {
    let _ = unsafe { SetFileAttributesW(&HSTRING::from(path), FILE_FLAGS_AND_ATTRIBUTES(value)) };
}

pub fn write_keeping_attributes(file: &Path, data: &[u8]) -> Result<()> {
    let _open = Unlocked::new(file);
    Ok(fs::write(file, data)?)
}

fn ini_set(file: &Path, section: PCWSTR, key: PCWSTR, value: Option<&str>) -> Result<()> {
    let value = value.map(HSTRING::from);
    unsafe { WritePrivateProfileStringW(section, key, value.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())), &HSTRING::from(file)) }
}

/// Cambia el icono en un `desktop.ini`; lo demás que diga se conserva.
pub fn set_folder_icon(ini: &Path, icon: &str) -> Result<()> {
    let _open = Unlocked::new(ini);
    if !ini.exists() {
        // Con esta marca Windows lo escribe en Unicode.
        fs::write(ini, b"\xff\xfe")?;
    }
    let section = w!(".ShellClassInfo");
    ini_set(ini, section, w!("IconFile"), None)?;
    ini_set(ini, section, w!("IconIndex"), None)?;
    ini_set(ini, section, w!("IconResource"), Some(&format!("{icon},0")))
}

pub fn is_shortcut(file: &Path) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
}
fn is_url(file: &Path) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case("url"))
}

fn link(file: &Path, mode: windows::Win32::System::Com::STGM) -> Result<(IShellLinkW, IPersistFile)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let on_disk: IPersistFile = link.cast()?;
        on_disk.Load(&HSTRING::from(file), mode)?;
        Ok((link, on_disk))
    }
}

pub fn shortcut_icon(file: &Path) -> Result<String> {
    let mut buffer = [0u16; 1024];
    let n = if is_url(file) {
        unsafe { GetPrivateProfileStringW(w!("InternetShortcut"), w!("IconFile"), None, Some(&mut buffer), &HSTRING::from(file)) as usize }
    } else {
        unsafe { link(file, STGM_READ)?.0.GetIconLocation(&mut buffer, &mut 0) }?;
        buffer.iter().position(|c| *c == 0).unwrap_or(0)
    };
    Ok(String::from_utf16_lossy(&buffer[..n]))
}

pub fn set_shortcut_icon(file: &Path, icon: &str) -> Result<()> {
    if is_url(file) {
        ini_set(file, w!("InternetShortcut"), w!("IconFile"), Some(icon))?;
        return ini_set(file, w!("InternetShortcut"), w!("IconIndex"), Some("0"));
    }
    let (link, on_disk) = link(file, STGM_READWRITE)?;
    unsafe {
        link.SetIconLocation(&HSTRING::from(icon), 0)?;
        on_disk.Save(&HSTRING::from(file), true)
    }
}

// ---------- Elegir un archivo ----------

/// La ventana normal de Windows. `None` si la persona la cierra.
pub fn pick_file(title: &str, kind: &str, patterns: &str) -> Option<String> {
    let _com = sys::Com::new();
    let (title, kind, patterns) = (HSTRING::from(title), HSTRING::from(kind), HSTRING::from(patterns));
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let _ = d.SetTitle(&title);
        let _ = d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: PCWSTR(kind.as_ptr()), pszSpec: PCWSTR(patterns.as_ptr()) }]);
        d.Show(Some(GetForegroundWindow())).ok()?;
        Some(sys::take(d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?))
    }
}

pub fn failure(text: &str) -> Error {
    Error::new(E_FAIL, text)
}
