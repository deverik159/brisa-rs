//! Lo que cambia el escritorio en vivo: fondo, punteros, iconos y el propio Explorador.

use crate::{originals::sandbox, sys};
use std::{fs, os::windows::fs::MetadataExt, path::Path, sync::{Mutex, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};
use windows::{
    Win32::{
        Foundation::{CloseHandle, E_FAIL, FILETIME, HANDLE, HWND, LPARAM, WAIT_TIMEOUT, WPARAM},
        Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_SYSTEM, FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW},
        System::{
            Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ, STGM_READWRITE},
            RestartManager::*,
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject},
            WindowsProgramming::{GetPrivateProfileStringW, WritePrivateProfileStringW},
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{BOOL, Error, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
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

/// Los píxeles de la pantalla más grande.
pub fn largest_screen() -> (u32, u32) {
    const USUAL: (u32, u32) = (1920, 1080);
    if sandbox::prefix().is_some() {
        return USUAL;
    }
    let read = || -> Result<Vec<(u32, u32)>> {
        unsafe {
            let d = wallpapers()?;
            Ok((0..d.GetMonitorDevicePathCount()?).filter_map(|i| {
                let m = sys::take(d.GetMonitorDevicePathAt(i).ok()?);
                let r = d.GetMonitorRECT(&HSTRING::from(m)).ok()?;
                Some((r.right.abs_diff(r.left), r.bottom.abs_diff(r.top)))
            }).collect())
        }
    };
    read().ok().and_then(|l| l.into_iter().max_by_key(|(w, h)| w * h)).filter(|s| s.0 > 0).unwrap_or(USUAL)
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

/// El Explorador recuerda el icono de cada carpeta y no vuelve a leer su `desktop.ini` aunque se le avise. Solo lo olvida
/// cuando alguien personaliza una carpeta con la función de Windows, sea la que sea: aquí, una nuestra que no usa nadie.
fn forget_folder_icons(home: &Path) -> Result<()> {
    let own = home.join("refresh");
    fs::create_dir_all(&own)?;
    let mut icon: Vec<u16> = r"%SystemRoot%\System32\imageres.dll".encode_utf16().chain([0]).collect();
    let mut wanted = SHFOLDERCUSTOMSETTINGS { dwSize: size_of::<SHFOLDERCUSTOMSETTINGS>() as u32, dwMask: FCSM_ICONFILE, pszIconFile: PWSTR(icon.as_mut_ptr()), iIconIndex: -3, ..Default::default() };
    unsafe { SHGetSetFolderCustomSettings(&mut wanted, &HSTRING::from(own.as_path()), FCS_FORCEWRITE) }
}

pub fn refresh_icons(home: &Path) {
    if pretend("iconos") {
        return;
    }
    let _ = forget_folder_icons(home);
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

/// Con el Administrador de reinicio de Windows, el mismo de los instaladores: lo pide y lo vuelve a abrir con los permisos
/// normales. Si en unos segundos no se ha ido, se termina; nunca mientras copia archivos. `false` si está ocupado.
pub fn restart_explorer() -> Result<bool> {
    if pretend("explorador") {
        return Ok(true);
    }
    let all: Vec<RM_UNIQUE_PROCESS> = sys::own_processes("explorer.exe").into_iter().filter_map(started).collect();
    // Se mira antes de pedir nada: un Explorador a medio cerrar deja a la persona sin escritorio.
    if all.iter().any(|p| is_busy(p.dwProcessId)) {
        return Ok(false);
    }
    // Los permisos con los que estaba abierto, para poder abrirlo igual: Brisa puede ser administrador y él no debe serlo.
    let person = sys::Person::of_window(unsafe { GetShellWindow() });
    let closed = if all.is_empty() { Ok(true) } else { restart(&all) };
    // Nunca se deja a la persona sin barra de tareas.
    if !bring_back(person.as_ref()) && closed == Ok(true) {
        return Err(failure("shell"));
    }
    closed
}

/// Espera a que el escritorio vuelva solo y, si no, lo abre. Hasta tres veces: el nuevo también puede quedarse a medias.
fn bring_back(person: Option<&sys::Person>) -> bool {
    let explorer = sys::folders().windows.join("explorer.exe");
    for _ in 0..3 {
        if wait_for_shell() {
            return true;
        }
        // Mientras quede uno a medias, los nuevos no arrancan. Este se acaba de abrir y no ha enseñado nada.
        let stuck: Vec<Closing> = sys::own_processes("explorer.exe").into_iter().filter_map(Closing::new).collect();
        finish_stuck(&stuck, Duration::ZERO, &AtomicBool::new(stuck.iter().any(|p| is_busy(p.0))));
        if !person.is_some_and(|p| p.open(&explorer).is_ok()) {
            let _ = sys::shell_open(&explorer.to_string_lossy(), None, PCWSTR::null());
        }
    }
    wait_for_shell()
}

/// Si no hay ninguno abierto basta un momento; si se está abriendo, en un equipo cargado puede tardar bastante más.
fn wait_for_shell() -> bool {
    let start = Instant::now();
    loop {
        if shell_is_there() {
            return true;
        }
        let patience = if sys::own_processes("explorer.exe").is_empty() { 2 } else { 12 };
        if start.elapsed() >= Duration::from_secs(patience) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Un Explorador que se está cerrando.
struct Closing(u32, HANDLE);
// Un identificador de proceso se puede usar desde cualquier hilo.
unsafe impl Sync for Closing {}
impl Closing {
    fn new(id: u32) -> Option<Self> {
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, id) }.ok().map(|h| Self(id, h))
    }
    fn is_open(&self) -> bool {
        unsafe { WaitForSingleObject(self.1, 0) == WAIT_TIMEOUT }
    }
}
impl Drop for Closing {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.1) };
    }
}

/// Si enseña el progreso de una copia o una pregunta. Las demás ventanas no cuentan: el Explorador tiene varias de ayuda
/// que Windows da por visibles aunque midan cero y sigan ahí cuando ya no hay barra de tareas.
fn is_busy(id: u32) -> bool {
    unsafe extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
        let data = unsafe { &mut *(data.0 as *mut (u32, bool)) };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
        if owner == data.0 && unsafe { IsWindowVisible(window) }.as_bool() {
            let mut name = [0; 64];
            let n = unsafe { GetClassNameW(window, &mut name) } as usize;
            data.1 = ["OperationStatusWindow", "#32770"].contains(&String::from_utf16_lossy(&name[..n]).as_str());
        }
        (!data.1).into()
    }
    let mut data = (id, false);
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut data as isize)) };
    data.1
}

/// Lo normal es que se vaya en menos de un segundo. A veces se queda a medias y, mientras siga ahí, el nuevo no arranca y no
/// hay barra de tareas. Pasado ese tiempo se termina, salvo que haya empezado a copiar archivos.
fn finish_stuck(all: &[Closing], patience: Duration, done: &AtomicBool) {
    let step = Duration::from_millis(100);
    let mut idle = vec![Duration::ZERO; all.len()];
    while !done.load(Ordering::Relaxed) && all.iter().any(Closing::is_open) {
        for (p, time) in all.iter().zip(&mut idle).filter(|(p, _)| p.is_open()) {
            *time = if is_busy(p.0) { Duration::ZERO } else { *time + step };
            if *time >= patience {
                let _ = unsafe { TerminateProcess(p.1, 1) };
            }
        }
        std::thread::sleep(step);
    }
}

fn started(id: u32) -> Option<RM_UNIQUE_PROCESS> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let (mut start, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
        let [a, b, c] = &mut other;
        let r = GetProcessTimes(p, &mut start, a, b, c);
        let _ = CloseHandle(p);
        r.ok().map(|()| RM_UNIQUE_PROCESS { dwProcessId: id, ProcessStartTime: start })
    }
}

fn restart(all: &[RM_UNIQUE_PROCESS]) -> Result<bool> {
    unsafe {
        let (mut session, mut key) = (0, [0u16; 64]);
        RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).ok()?;
        let r = RmRegisterResources(session, None, Some(all), None).ok().map(|()| {
            let targets: Vec<Closing> = all.iter().filter_map(|p| Closing::new(p.dwProcessId)).collect();
            let done = AtomicBool::new(false);
            let asked = std::thread::scope(|t| {
                t.spawn(|| finish_stuck(&targets, Duration::from_secs(5), &done));
                let asked = RmShutdown(session, 0, None).is_ok();
                done.store(true, Ordering::Relaxed);
                asked
            });
            let closed = asked || !targets.is_empty() && !targets.iter().any(Closing::is_open);
            if closed {
                clear_icon_cache();
            }
            // Lo que se haya cerrado se vuelve a abrir siempre.
            #[cfg(test)]
            if tests::LEAVE_CLOSED.load(Ordering::Relaxed) {
                return closed;
            }
            let _ = RmRestart(session, None, None);
            closed
        });
        let _ = RmEndSession(session);
        r
    }
}

fn shell_is_there() -> bool {
    // Un Explorador que no responde no cuenta: la persona solo vería la pantalla vacía.
    let shell = unsafe { GetShellWindow() };
    !shell.is_invalid() && !unsafe { IsHungAppWindow(shell) }.as_bool()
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
/// `icon` es el archivo y el número del icono, como `archivo.ico,0`.
pub fn set_folder_icon(ini: &Path, icon: &str) -> Result<()> {
    let _open = Unlocked::new(ini);
    if !ini.exists() {
        // Con esta marca Windows lo escribe en Unicode.
        fs::write(ini, b"\xff\xfe")?;
    }
    let section = w!(".ShellClassInfo");
    ini_set(ini, section, w!("IconFile"), None)?;
    ini_set(ini, section, w!("IconIndex"), None)?;
    ini_set(ini, section, w!("IconResource"), Some(icon))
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

/// Sin icono propio: Windows enseña el del programa.
pub fn clear_shortcut_icon(file: &Path) -> Result<()> {
    if is_url(file) {
        ini_set(file, w!("InternetShortcut"), w!("IconFile"), None)?;
        return ini_set(file, w!("InternetShortcut"), w!("IconIndex"), None);
    }
    set_shortcut_icon(file, "")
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY;

    /// El icono que Windows enseñaría para esa carpeta, con su propia memoria.
    fn shown(dir: &Path) -> String {
        let mut info = SHFILEINFOW::default();
        unsafe { SHGetFileInfoW(&HSTRING::from(dir), Default::default(), Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_ICONLOCATION) };
        String::from_utf16_lossy(&info.szDisplayName).trim_end_matches('\0').to_lowercase()
    }

    #[test]
    fn a_stuck_process_is_ended_unless_it_is_busy() {
        let quiet = |what: &str| {
            use std::os::windows::process::CommandExt;
            std::process::Command::new(sys::folders().system32.join("ping.exe")).args(["-n", what, "127.0.0.1"]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).spawn().unwrap()
        };
        let mut child = quiet("30");
        let stuck = [Closing::new(child.id()).unwrap()];
        assert!(!is_busy(child.id()));
        // Si Windows ya terminó de cerrarlo, no se toca nada.
        finish_stuck(&stuck, Duration::ZERO, &AtomicBool::new(true));
        assert!(stuck[0].is_open());
        let start = std::time::Instant::now();
        finish_stuck(&stuck, Duration::from_millis(400), &AtomicBool::new(false));
        assert!(!stuck[0].is_open() && start.elapsed() >= Duration::from_millis(400));
        child.wait().unwrap();

        // El que enseña una pregunta se queda como está: aquí, esta misma prueba. Otra ventana cualquiera no cuenta.
        let show = |class| unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, None, WS_POPUP | WS_VISIBLE, -9000, -9000, 5, 5, None, None, None, None) }.unwrap();
        let other = show(w!("STATIC"));
        assert!(!is_busy(std::process::id()));
        let window = show(w!("#32770"));
        assert!(is_busy(std::process::id()));
        let me = [Closing::new(std::process::id()).unwrap()];
        let done = AtomicBool::new(false);
        std::thread::scope(|t| {
            t.spawn(|| finish_stuck(&me, Duration::from_millis(200), &done));
            std::thread::sleep(Duration::from_millis(800));
            done.store(true, Ordering::Relaxed);
        });
        unsafe { DestroyWindow(window).and(DestroyWindow(other)) }.unwrap();
    }

    /// Como si Windows no volviera a abrir el Explorador que cerró.
    pub static LEAVE_CLOSED: AtomicBool = AtomicBool::new(false);

    /// Reinicia el Explorador de verdad: solo se lanza a mano, por su nombre y con permiso de quien usa el equipo.
    #[test]
    #[ignore]
    fn restarts_explorer_for_real() {
        let _com = sys::Com::new();
        let home = std::env::temp_dir().join(format!("brisa-reinicio-{}", std::process::id()));
        for i in 0..4 {
            refresh_icons(&home);
            LEAVE_CLOSED.store(i % 2 == 1, Ordering::Relaxed);
            let start = std::time::Instant::now();
            let closed = restart_explorer();
            println!("{i}: {closed:?} en {} ms", start.elapsed().as_millis());
            assert!(closed.unwrap() && shell_is_there());
            std::thread::sleep(Duration::from_secs(6));
        }
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_new_folder_icon_is_seen() {
        let _com = sys::Com::new();
        let home = std::env::temp_dir().join(format!("brisa-carpeta-{}", std::process::id()));
        let dir = home.join("una");
        fs::create_dir_all(&dir).unwrap();
        set_attributes(&dir, FILE_ATTRIBUTE_READONLY.0);
        for icon in ["imageres.dll", "shell32.dll", "ddores.dll"] {
            set_folder_icon(&dir.join("desktop.ini"), &format!(r"%SystemRoot%\System32\{icon},3")).unwrap();
            forget_folder_icons(&home).unwrap();
            assert!(shown(&dir).ends_with(icon), "{icon}: {}", shown(&dir));
        }
        // Al recuperar, el archivo puede desaparecer.
        fs::remove_file(dir.join("desktop.ini")).unwrap();
        forget_folder_icons(&home).unwrap();
        assert!(!shown(&dir).ends_with("ddores.dll"));
        set_attributes(&dir, FILE_ATTRIBUTE_NORMAL.0);
        fs::remove_dir_all(home).unwrap();
    }
}
