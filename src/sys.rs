//! Lo que se le pregunta o se le pide a Windows.

use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, sync::OnceLock, time::{Duration, Instant}};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HLOCAL, HWND, LocalFree, PROPERTYKEY, WAIT_TIMEOUT},
        Globalization::GetUserDefaultUILanguage,
        Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
        Security::{Authorization::ConvertSidToStringSidW, DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenPrimary, TokenUser},
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetLongPathNameW},
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ},
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            RemoteDesktop::ProcessIdToSessionId,
            Services::*,
            Threading::{CreateProcessWithTokenW, GetCurrentProcess, GetExitCodeProcess, GetProcessId, INFINITE, LOGON_WITH_PROFILE, OpenProcessToken, OpenProcess, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, STARTUPINFOW, WaitForSingleObject},
        },
        UI::{
            Shell::*,
            WindowsAndMessaging::{GetWindowThreadProcessId, SPI_GETCLIENTAREAANIMATION, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW},
        },
    },
    core::{GUID, HRESULT, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

pub struct Folders {
    pub profile: PathBuf,
    pub local: PathBuf,
    pub roaming: PathBuf,
    pub windows: PathBuf,
    pub system32: PathBuf,
    pub program_data: PathBuf,
    /// Archivos de programa, de 64 y de 32 bits.
    pub programs: Vec<PathBuf>,
    /// Menú Inicio y escritorio, propios y de todos.
    pub shortcuts: Vec<PathBuf>,
    pub shared_shortcuts: Vec<PathBuf>,
    /// Lo que hay dentro se abre al iniciar sesión.
    pub startup: PathBuf,
    pub shared_startup: PathBuf,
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
            profile: get(&FOLDERID_Profile),
            local: get(&FOLDERID_LocalAppData),
            roaming: get(&FOLDERID_RoamingAppData),
            windows: get(&FOLDERID_Windows),
            system32: get(&FOLDERID_System),
            program_data: get(&FOLDERID_ProgramData),
            programs: many(&[&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86]),
            shortcuts: many(&[&FOLDERID_StartMenu, &FOLDERID_CommonStartMenu, &FOLDERID_Desktop, &FOLDERID_PublicDesktop]),
            startup: get(&FOLDERID_Startup),
            shared_startup: get(&FOLDERID_CommonStartup),
            shared_shortcuts: many(&[&FOLDERID_CommonStartMenu, &FOLDERID_PublicDesktop]),
            system: many(&[
                &FOLDERID_Profile, &FOLDERID_LocalAppData, &FOLDERID_RoamingAppData, &FOLDERID_ProgramData,
                &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_Windows, &FOLDERID_System,
            ]),
            personal: many(&[
                &FOLDERID_Documents, &FOLDERID_Desktop, &FOLDERID_Pictures, &FOLDERID_Videos, &FOLDERID_Music, &FOLDERID_Downloads,
                &FOLDERID_SavedGames, &FOLDERID_SkyDrive,
            ]),
        }
    })
}

/// Las carpetas personales que tienen icono propio.
pub fn icon_folders() -> Vec<(&'static str, PathBuf)> {
    [("Escritorio", &FOLDERID_Desktop), ("Descargas", &FOLDERID_Downloads), ("Documentos", &FOLDERID_Documents), ("Imagenes", &FOLDERID_Pictures), ("Musica", &FOLDERID_Music), ("Videos", &FOLDERID_Videos)]
        .into_iter().filter_map(|(n, id)| Some((n, known(id)?))).collect()
}
/// El escritorio propio y el de todos.
pub fn desktops() -> Vec<PathBuf> {
    [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].into_iter().filter_map(known).collect()
}

/// El número de compilación de Windows: 22000 o más es Windows 11.
pub fn build() -> u32 {
    windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").and_then(|k| k.get_string("CurrentBuildNumber")).ok().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// «25H2», por ejemplo; vacío en los Windows 10 más antiguos.
pub fn version() -> String {
    windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").and_then(|k| k.get_string("DisplayVersion")).unwrap_or_default()
}
/// La del equipo, aunque Brisa corra emulada.
pub fn architecture() -> &'static str {
    let mut info = windows::Win32::System::SystemInformation::SYSTEM_INFO::default();
    unsafe { windows::Win32::System::SystemInformation::GetNativeSystemInfo(&mut info) };
    if unsafe { info.Anonymous.Anonymous.wProcessorArchitecture } == windows::Win32::System::SystemInformation::PROCESSOR_ARCHITECTURE_ARM64 { "ARM64" } else { "AMD64" }
}

pub fn is_admin() -> bool {
    static A: OnceLock<bool> = OnceLock::new();
    *A.get_or_init(|| unsafe { IsUserAnAdmin() }.as_bool())
}

/// El identificador de la cuenta que usa Brisa.
pub fn account() -> Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        // Alineado para la estructura que escribe Windows al principio.
        let (mut buffer, mut n) = ([0u64; 32], 0);
        let read = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr() as _), size_of_val(&buffer) as u32, &mut n);
        let _ = CloseHandle(token);
        read?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*(buffer.as_ptr() as *const TOKEN_USER)).User.Sid, &mut text)?;
        let s = text.to_string();
        LocalFree(Some(HLOCAL(text.0 as _)));
        Ok(s?)
    }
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

/// Número, padre y nombre de cada proceso abierto.
fn processes() -> Vec<(u32, u32, String)> {
    let mut list = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return list };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            list.push((e.th32ProcessID, e.th32ParentProcessID, text(&e.szExeFile)));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    list
}

/// Los que se llaman así en la sesión de esta persona.
pub fn own_processes(exe: &str) -> Vec<u32> {
    let session = |id: u32| { let mut s = 0; unsafe { ProcessIdToSessionId(id, &mut s) }.ok().map(|()| s) };
    let mine = session(std::process::id());
    processes().into_iter().filter(|(id, _, name)| name.eq_ignore_ascii_case(exe) && session(*id) == mine).map(|p| p.0).collect()
}

/// Texto hasta el primer cero.
fn text(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}

/// Abierta desde una aplicación de la Store, Windows puede guardar los cambios en una copia aislada de esa aplicación.
pub fn inside_store_app() -> bool {
    let me = std::process::id();
    let parent = processes().into_iter().find(|p| p.0 == me).map(|p| p.1);
    parent.and_then(process_file).is_some_and(|f| f.to_lowercase().contains(r"\windowsapps\"))
}

pub fn is_running(exe: &str) -> bool {
    processes().iter().any(|p| p.2.eq_ignore_ascii_case(exe))
}

/// Ruta completa de los programas abiertos que Windows deja consultar.
pub fn running_files() -> Vec<String> {
    processes().into_iter().filter_map(|p| process_file(p.0)).collect()
}

pub fn process_file(id: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let (mut buffer, mut n) = (vec![0u16; 32768], 32768);
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        r.ok().map(|()| String::from_utf16_lossy(&buffer[..n as usize]))
    }
}

/// Sustituye las variables como %ProgramFiles%; deja igual las que no existen.
pub fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('%') {
        out += before;
        match after.split_once('%').and_then(|(name, tail)| Some((std::env::var(name).ok()?, tail))) {
            Some((value, tail)) => {
                out += &value;
                rest = tail;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

/// Cambia los nombres cortos como PROGRA~1 por los completos, en la parte de la ruta que existe.
pub fn long_path(path: &str) -> String {
    if !path.contains('~') {
        return path.to_string();
    }
    let mut end = path.len();
    loop {
        let mut buffer = vec![0u16; 32768];
        let n = unsafe { GetLongPathNameW(&HSTRING::from(&path[..end]), Some(&mut buffer)) } as usize;
        if n > 0 && n < buffer.len() {
            return String::from_utf16_lossy(&buffer[..n]) + &path[end..];
        }
        match path[..end].rfind('\\') {
            Some(i) if i > 2 => end = i,
            _ => return path.to_string(),
        }
    }
}

/// A dónde lleva un acceso directo.
pub fn shortcut_target(path: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buffer = [0u16; 1024];
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        Some(text(&buffer)).filter(|s| !s.is_empty())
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

/// Descripción y fabricante que declara un archivo; vacíos si no los tiene.
pub fn file_details(path: &str) -> (String, String) {
    const DESCRIPTION: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x0cef7d53_fa64_11d1_a203_0000f81fedee), pid: 3 };
    const COMPANY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xd5cdd502_2e9c_101b_9397_08002b2cf9ae), pid: 15 };
    // Una ruta de red podría dejar la lista esperando a un servidor apagado.
    if path.starts_with(r"\\") {
        return Default::default();
    }
    let Ok(item) = (unsafe { SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(path), None) }) else { return Default::default() };
    let get = |k: &PROPERTYKEY| unsafe { item.GetString(k).map(|p| take(p)) }.unwrap_or_default().trim().to_string();
    (get(&DESCRIPTION), get(&COMPANY))
}

/// La hora del reloj, como `9:05`.
pub fn clock() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{}:{:02}", t.wHour, t.wMinute)
}

/// La hora como la guarda Windows: décimas de microsegundo desde 1601.
pub fn file_time_now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    116_444_736_000_000_000 + (since.as_nanos() / 100) as u64
}

/// Los permisos normales de quien usa el equipo, tomados de un programa suyo que ya estaba abierto.
pub struct Person(HANDLE);
impl Person {
    /// Solo hace falta si Brisa es administrador, y solo sirve si ese programa no lo es.
    pub fn of_window(window: HWND) -> Option<Self> {
        if !is_admin() || window.is_invalid() {
            return None;
        }
        unsafe {
            let mut id = 0;
            GetWindowThreadProcessId(window, Some(&mut id));
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
            let mut token = HANDLE::default();
            let opened = OpenProcessToken(process, TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY, &mut token);
            let _ = CloseHandle(process);
            opened.ok()?;
            let (mut high, mut n, mut copy) = (TOKEN_ELEVATION::default(), 0, HANDLE::default());
            let read = GetTokenInformation(token, TokenElevation, Some(&raw mut high as _), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
            let copied = DuplicateTokenEx(token, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut copy);
            let _ = CloseHandle(token);
            copied.ok()?;
            let person = Self(copy);
            (read.is_ok() && high.TokenIsElevated == 0).then_some(person)
        }
    }
    pub fn open(&self, program: &Path) -> Result<()> {
        self.start(program, PROCESS_CREATION_FLAGS(0)).map(drop)
    }
    fn start(&self, program: &Path, how: PROCESS_CREATION_FLAGS) -> Result<Process> {
        let mut screen: Vec<u16> = r"winsta0\default".encode_utf16().chain([0]).collect();
        let start = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(screen.as_mut_ptr()), ..Default::default() };
        let mut made = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessWithTokenW(self.0, LOGON_WITH_PROFILE, &HSTRING::from(program), None, how, None, None, &start, &mut made)?;
            let _ = CloseHandle(made.hThread);
        }
        Ok(Process(made.hProcess))
    }
}
impl Drop for Person {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Un programa que abrió Brisa.
pub struct Process(HANDLE);
unsafe impl Send for Process {}
impl Process {
    pub fn is_open(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
    pub fn wait(&self) {
        unsafe { WaitForSingleObject(self.0, INFINITE) };
    }
    pub fn code(&self) -> Option<u32> {
        let mut code = 0;
        unsafe { GetExitCodeProcess(self.0, &mut code) }.ok().map(|()| code)
    }
}
/// Un proceso y todo lo que abre, aunque el primero se cierre enseguida.
pub struct Family {
    /// Los que ya estaban: Windows reutiliza los números, y uno viejo podría parecer hijo del nuevo.
    before: HashSet<(u32, u32)>,
    known: HashMap<u32, Option<(u32, String)>>,
}
/// Lo que un desinstalador puede dejar abierto a propósito, como una encuesta en el navegador.
const STRANGERS: [&str; 9] = ["explorer.exe", "conhost.exe", "msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "steam.exe"];

impl Family {
    /// Se llama antes de abrir el proceso.
    pub fn new() -> Self {
        Self { before: processes().into_iter().map(|p| (p.0, p.1)).collect(), known: HashMap::new() }
    }
    pub fn follow(&mut self, p: &Process) {
        let id = unsafe { GetProcessId(p.0) };
        if id != 0 {
            self.known.insert(id, None);
        }
    }
    /// Apunta los hijos nuevos y dice si queda alguno abierto. Hay que llamarla a menudo.
    pub fn is_open(&mut self) -> bool {
        self.look(&processes())
    }
    fn look(&mut self, now: &[(u32, u32, String)]) -> bool {
        // Un número conocido que ahora es de otro proceso deja de ser de la familia.
        for (id, parent, name) in now {
            if self.known.get(id).is_some_and(|k| k.as_ref().is_some_and(|k| (k.0, &k.1) != (*parent, name))) {
                self.known.remove(id);
            }
        }
        let mut open = false;
        loop {
            let mut grew = false;
            for (id, parent, name) in now {
                let stranger = self.before.contains(&(*id, *parent)) || STRANGERS.iter().any(|s| s.eq_ignore_ascii_case(name));
                match self.known.get(id) {
                    Some(Some(_)) => open = true,
                    Some(None) if stranger => { self.known.remove(id); }
                    Some(None) => { self.known.insert(*id, Some((*parent, name.clone()))); open = true; }
                    None if !stranger && self.known.contains_key(parent) => { self.known.insert(*id, Some((*parent, name.clone()))); grew = true; open = true; }
                    None => {}
                }
            }
            if !grew {
                return open;
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Abre un archivo, carpeta o `shell:` como lo haría el Explorador.
pub fn shell_open(file: &str, args: Option<&str>, verb: PCWSTR) -> Result<()> {
    start(file, args.unwrap_or_default(), verb).map(drop)
}

pub fn start(file: &str, args: &str, verb: PCWSTR) -> Result<Option<Process>> {
    let (file, args) = (HSTRING::from(file), HSTRING::from(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut i) }?;
    Ok(if i.hProcess.is_invalid() { None } else { Some(Process(i.hProcess)) })
}

/// La persona dijo que no al permiso de administrador.
pub const CANCELLED: HRESULT = HRESULT(0x8007_04C7_u32 as i32);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_whole_family() {
        let p = |id: u32, parent: u32, name: &str| (id, parent, name.to_string());
        let mut f = Family { before: [(9, 10)].into(), known: [(10, None)].into() };
        assert!(f.look(&[p(10, 1, "setup.exe"), p(9, 10, "viejo.exe")]));
        assert!(!f.known.contains_key(&9), "uno anterior no es hijo");
        assert!(f.look(&[p(12, 11, "un.exe"), p(11, 10, "copia.exe"), p(10, 1, "setup.exe")]), "en cualquier orden");
        assert!(f.look(&[p(12, 11, "un.exe")]), "sigue el nieto cuando los demás se cierran");
        assert!(f.look(&[p(13, 12, "fin.exe"), p(14, 13, "msedge.exe")]));
        assert!(!f.look(&[p(14, 13, "msedge.exe"), p(15, 14, "hijo.exe")]), "la encuesta en el navegador no cuenta");
        assert!(!f.look(&[p(12, 500, "otro.exe")]), "un número reutilizado no cuenta");
        assert!(!Family::new().is_open());
    }

    /// Como administrador, lo que se abre así no lo es. Sin escritorio, o sin ser administrador, no hay nada que mirar.
    #[test]
    fn opens_with_normal_rights() {
        use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, TerminateProcess};
        let Some(person) = Person::of_window(unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow() }) else {
            println!("sin nada que mirar");
            return;
        };
        // Parado antes de empezar: no llega a ejecutar nada.
        let p = person.start(&folders().system32.join("where.exe"), CREATE_SUSPENDED | CREATE_NO_WINDOW).unwrap();
        unsafe {
            let (mut token, mut high, mut n) = (HANDLE::default(), TOKEN_ELEVATION { TokenIsElevated: 9 }, 0);
            let read = OpenProcessToken(p.0, TOKEN_QUERY, &mut token).and_then(|()| GetTokenInformation(token, TokenElevation, Some(&raw mut high as _), size_of::<TOKEN_ELEVATION>() as u32, &mut n));
            let _ = CloseHandle(token);
            TerminateProcess(p.0, 0).unwrap();
            read.unwrap();
            assert_eq!(high.TokenIsElevated, 0);
        }
    }
}
