//! Los drivers del equipo y los más nuevos que ofrecen Windows Update y el Catálogo de Microsoft.
//! Brisa nunca los baja de otra parte: un driver manda en el equipo entero, y ahí van firmados y con los aparatos para los que sirven.

use crate::{catalog, originals::sandbox, store, sys};
use std::{fs, os::windows::process::CommandExt, path::{Path, PathBuf}, process::Command};
use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::*,
            Properties::{DEVPKEY_Device_Class, DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_DriverDate, DEVPKEY_Device_DriverProvider, DEVPKEY_Device_DriverVersion, DEVPKEY_Device_CompatibleIds, DEVPKEY_Device_FriendlyName, DEVPKEY_Device_HardwareIds, DEVPKEY_Device_MatchingDeviceId, DEVPKEY_Device_ProblemCode, DEVPROPTYPE},
        },
        Foundation::{DEVPROPKEY, E_ACCESSDENIED, ERROR_NO_MORE_ITEMS, HLOCAL, LocalFree, VARIANT_FALSE},
        Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES},
        Storage::FileSystem::CreateDirectoryW,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            UpdateAgent::*,
        },
    },
    core::{BSTR, Error, HSTRING, Interface, PCWSTR, Result, w},
};

/// Un aparato con driver de su fabricante, o uno con problemas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub class: String,
    pub maker: String,
    pub version: String,
    /// Año, mes y día.
    pub date: Option<(i64, u32, u32)>,
    /// El código de error de Windows, o 0.
    pub problem: u32,
    /// Cómo se identifica ante Windows, del nombre más exacto al más general.
    pub ids: Vec<String>,
    /// Por cuál de ellos eligió Windows el driver que tiene.
    pub matched: String,
}

/// Un driver más nuevo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub title: String,
    pub maker: String,
    pub date: Option<(i64, u32, u32)>,
    /// El aparato, tal como lo nombra Windows Update.
    pub device: String,
    /// Lo que pesa, si es del Catálogo: ese lo descarga Brisa. Los demás los descarga Windows Update.
    pub size: Option<u64>,
}

/// Lo que contestaron los dos.
#[derive(Debug, Default)]
pub struct Found {
    pub offers: Vec<Offer>,
    /// Si Windows Update no respondió.
    pub windows: Option<Error>,
    /// Si el Catálogo no respondió, aunque sea para algún aparato.
    pub catalog: Option<store::Trouble>,
}

/// De días desde 1970 a año, mes y día.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

// ---------- Lo que hay en el equipo ----------

/// Windows los trae de serie y los actualiza él solo; enseñarlos taparía los demás.
fn worth_showing(d: &Device) -> bool {
    let own = d.maker.is_empty() || d.maker.to_lowercase().contains("microsoft");
    (d.problem != 0 || !own) && !["SoftwareComponent", "Extension", "SoftwareDevice"].contains(&d.class.as_str())
}

/// Solo lee; no necesita permisos ni internet.
pub fn devices() -> Vec<Device> {
    let mut list = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES) else { return list };
        for i in 0.. {
            let mut info = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, i, &mut info).is_err() {
                break;
            }
            let bytes = |key: &DEVPROPKEY| {
                let (mut kind, mut buf, mut n) = (DEVPROPTYPE::default(), [0u8; 4096], 0);
                SetupDiGetDevicePropertyW(set, &info, key, &mut kind, Some(&mut buf), Some(&mut n), 0).ok()?;
                Some(buf[..(n as usize).min(buf.len())].to_vec())
            };
            let text = |key: &DEVPROPKEY| {
                let wide: Vec<u16> = bytes(key).unwrap_or_default().as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
                String::from_utf16_lossy(&wide).trim().to_string()
            };
            let texts = |key| -> Vec<String> {
                let wide: Vec<u16> = bytes(key).unwrap_or_default().as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                wide.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
            };
            let mut ids = texts(&DEVPKEY_Device_HardwareIds);
            // El chip va entre los compatibles, junto a otros que solo dicen «una gráfica» o «un disco».
            ids.extend(texts(&DEVPKEY_Device_CompatibleIds).into_iter().filter(|i| i.contains("VEN_") && i.contains("DEV_")));
            // A los que nunca tuvieron driver, Windows no sabe ni cómo llamarlos.
            let name = [text(&DEVPKEY_Device_FriendlyName), text(&DEVPKEY_Device_DeviceDesc)].into_iter().find(|n| !n.is_empty()).or_else(|| ids.last().map(|i| i.trim_start_matches('*').to_string())).unwrap_or_default();
            let d = Device {
                class: text(&DEVPKEY_Device_Class),
                maker: text(&DEVPKEY_Device_DriverProvider),
                version: text(&DEVPKEY_Device_DriverVersion),
                // Décimas de microsegundo desde 1601.
                date: bytes(&DEVPKEY_Device_DriverDate).and_then(|b| b.try_into().ok()).map(|b| civil((i64::from_le_bytes(b) / 864_000_000_000) - 134_774)),
                problem: bytes(&DEVPKEY_Device_ProblemCode).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes),
                matched: text(&DEVPKEY_Device_MatchingDeviceId),
                ids,
                name,
            };
            // Varios aparatos iguales con el mismo driver son una sola línea.
            if !d.name.is_empty() && worth_showing(&d) && !list.contains(&d) {
                list.push(d);
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    let first = |d: &Device| (d.problem == 0, !d.class.eq_ignore_ascii_case("display"), d.class.clone(), d.name.to_lowercase());
    list.sort_by_key(first);
    list
}

/// El fabricante de la tarjeta gráfica y su página de drivers: ahí salen antes que en Windows Update.
pub fn page(d: &Device) -> Option<(&'static str, &'static str)> {
    let maker = d.maker.to_lowercase();
    if !d.class.eq_ignore_ascii_case("display") {
        return None;
    }
    [("nvidia", "NVIDIA", "https://www.nvidia.com/drivers/"), ("advanced micro", "AMD", "https://www.amd.com/support"), ("amd", "AMD", "https://www.amd.com/support"), ("intel", "Intel", "https://www.intel.com/content/www/us/en/support/detect.html")]
        .iter().find(|x| maker.contains(x.0)).map(|x| (x.1, x.2))
}

// ---------- Windows Update ----------

// Con `DeploymentAction=*` entran también los que Windows considera opcionales.
const WANTED: &str = "IsInstalled=0 and Type='Driver' and IsHidden=0 and DeploymentAction=*";

/// Alguien le pidió a Windows Update que no ofrezca drivers en este equipo.
pub fn blocked() -> bool {
    sandbox::prefix().is_none() && windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate").and_then(|k| k.get_u32("ExcludeWUDriversInQualityUpdate")).is_ok_and(|n| n == 1)
}

/// En las pruebas no se busca ni se instala nada.
fn pretend(done: Option<&[String]>) -> Vec<Offer> {
    use std::sync::Mutex;
    static DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut all = DONE.lock().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    all.extend(done.unwrap_or_default().iter().filter(|d| !d.ends_with('2')).cloned());
    let offer = |n: u32, name: &str, maker: &str| Offer { id: format!("00000000-0000-0000-0000-00000000000{n}"), name: name.into(), title: format!("{maker} - {name}"), maker: maker.into(), date: Some((2026, 11, n)), device: String::new(), size: (n != 2).then_some(1200 << 20) };
    [offer(1, "Tarjeta de red de prueba", "Fabricante Uno"), offer(2, "Audio que falla", "Fabricante Dos")].into_iter().filter(|o| !all.contains(&o.id)).collect()
}

fn session() -> Result<IUpdateSession> {
    let s: IUpdateSession = unsafe { CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER) }?;
    unsafe { s.SetClientApplicationID(&BSTR::from("Brisa")) }?;
    Ok(s)
}

fn search(s: &IUpdateSession) -> Result<Vec<IUpdate>> {
    unsafe {
        let found = s.CreateUpdateSearcher()?.Search(&BSTR::from(WANTED))?;
        if ![orcSucceeded, orcSucceededWithErrors].contains(&found.ResultCode()?) {
            return Err(Error::from_hresult(E_ACCESSDENIED));
        }
        let list = found.Updates()?;
        // También salen los que Microsoft pide quitar: esos no son una mejora.
        (0..list.Count()?).map(|i| list.get_Item(i)).filter(|u| u.as_ref().map_or(true, |u| u.DeploymentAction().is_ok_and(|a| a != daUninstallation))).collect()
    }
}

/// Pregunta a la vez a Windows Update y al Catálogo. Usa internet y puede tardar un minuto.
pub fn check() -> Found {
    if sandbox::prefix().is_some() {
        return Found { offers: pretend(None), ..Default::default() };
    }
    std::thread::scope(|t| {
        let more = t.spawn(|| { let all = devices(); let found = catalog::search(&all); (all, found) });
        let mut found = Found::default();
        match windows_update() {
            Ok(l) => found.offers = l,
            Err(e) => found.windows = Some(e),
        }
        let Ok((all, (extra, trouble))) = more.join() else { return found };
        found.catalog = trouble;
        for (i, x) in extra {
            let d = &all[i];
            // Si Windows Update ya tiene uno para ese aparato, manda el suyo. Y un mismo driver puede servir para varios.
            if found.offers.iter().any(|o| o.id == x.id || d.ids.iter().any(|h| h.eq_ignore_ascii_case(&o.device))) {
                continue;
            }
            // Al que no tiene driver, Windows lo llama «Controladora de red» o por su código.
            let named = d.problem == 0 || x.model.is_empty();
            let name = if named { d.name.clone() } else { x.model };
            found.offers.push(Offer { title: format!("{name} ({})", x.version), id: x.id, name, maker: x.maker, date: x.date, device: String::new(), size: Some(x.size) });
        }
        found
    })
}

fn windows_update() -> Result<Vec<Offer>> {
    let _com = sys::Com::new();
    let mut list = Vec::new();
    for u in search(&session()?)? {
        unsafe {
            let title = u.Title()?.to_string();
            let driver = u.cast::<IWindowsDriverUpdate>().ok();
            let text = |get: unsafe fn(&IWindowsDriverUpdate) -> Result<BSTR>| driver.as_ref().and_then(|d| get(d).ok()).map(|b| b.to_string()).unwrap_or_default();
            list.push(Offer {
                id: u.Identity()?.UpdateID()?.to_string().to_lowercase(),
                name: Some(text(|d| d.DriverModel())).filter(|n| !n.is_empty()).unwrap_or_else(|| title.clone()),
                maker: text(|d| d.DriverProvider()),
                // Días desde el 30 de diciembre de 1899.
                date: driver.as_ref().and_then(|d| d.DriverVerDate().ok()).filter(|d| *d > 0.0).map(|d| civil(d as i64 - 25_569)),
                device: text(|d| d.DriverHardwareID()),
                size: None,
                title,
            });
        }
    }
    Ok(list)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Alguno no se pudo instalar.
    pub failed: bool,
    pub reboot: bool,
    /// Windows prefirió quedarse con alguno de los que ya tenía.
    pub kept: bool,
    /// No se pudo crear el punto de restauración, así que no se tocó nada.
    pub unsafe_stop: bool,
}
impl Outcome {
    fn code(self) -> i32 {
        i32::from(self.failed) | i32::from(self.reboot) << 1 | i32::from(self.kept) << 2 | i32::from(self.unsafe_stop) << 3
    }
    fn of(code: u32) -> Option<Self> {
        (code < 16).then_some(Self { failed: code & 1 != 0, reboot: code & 2 != 0, kept: code & 4 != 0, unsafe_stop: code & 8 != 0 })
    }
    fn and(self, o: Self) -> Self {
        Self { failed: self.failed || o.failed, reboot: self.reboot || o.reboot, kept: self.kept || o.kept, unsafe_stop: self.unsafe_stop || o.unsafe_stop }
    }
}

pub const HELPER: &str = "--drivers";

fn valid(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() })
}

/// Dónde deja Brisa un driver del Catálogo hasta instalarlo.
pub fn package(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.cab"))
}

/// Instala los elegidos con un solo permiso de administrador: los de Windows Update y los ya descargados del Catálogo.
/// Sin `point` no intenta crear antes el punto de restauración.
pub fn install(offers: &[Offer], folder: &Path, point: bool) -> Result<Outcome> {
    if sandbox::prefix().is_some() {
        // La primera vez, como si la restauración estuviera apagada en el equipo.
        if point && offers.len() > 1 {
            return Ok(Outcome { unsafe_stop: true, ..Default::default() });
        }
        let ids: Vec<String> = offers.iter().map(|o| o.id.clone()).collect();
        pretend(Some(&ids));
        return Ok(Outcome { failed: ids.iter().any(|i| i.ends_with('2')), reboot: true, ..Default::default() });
    }
    let me = std::env::current_exe()?;
    let list: Vec<String> = offers.iter().map(|o| format!("{}{}", if o.size.is_some() { "c" } else { "w" }, o.id)).collect();
    // Siempre en otro proceso: el punto de restauración pide preparar COM antes que nada.
    let verb = if sys::is_admin() { PCWSTR::null() } else { w!("runas") };
    let arguments = format!("{HELPER} {}{} \"{}\"", if point { "+" } else { "-" }, list.join(","), folder.display());
    let p = sys::start(&me.to_string_lossy(), &arguments, verb)?.ok_or_else(|| Error::from_hresult(E_ACCESSDENIED))?;
    p.wait();
    p.code().and_then(Outcome::of).ok_or_else(|| Error::from_hresult(E_ACCESSDENIED))
}

/// Lo que se le pidió al proceso elevado: si crea el punto, los de Windows Update y los del Catálogo.
fn parse(argument: &str) -> Option<(bool, Vec<String>, Vec<String>)> {
    let point = match argument.get(..1)? { "+" => true, "-" => false, _ => return None };
    let (mut windows, mut packs) = (Vec::new(), Vec::new());
    for one in argument[1..].split(',') {
        let (kind, id) = (one.get(..1)?, one.get(1..)?);
        if !valid(id) {
            return None;
        }
        match kind { "w" => windows.push(id.to_string()), "c" => packs.push(id.to_string()), _ => return None }
    }
    Some((point, windows, packs))
}

/// El proceso elevado contesta con su código.
pub fn helper(argument: &str, folder: &str) -> i32 {
    let failed = Outcome { failed: true, ..Default::default() };
    let Some((point, windows, packs)) = parse(argument) else { return failed.code() };
    let _com = sys::Com::new();
    let point = if point {
        let Some(p) = restore::Point::new() else { return Outcome { unsafe_stop: true, ..Default::default() }.code() };
        Some(p)
    } else {
        None
    };
    let mut all = Outcome::default();
    if !windows.is_empty() {
        all = all.and(install_here(&windows).unwrap_or(failed));
    }
    for id in &packs {
        all = all.and(install_pack(id, Path::new(folder)).unwrap_or(failed));
    }
    drop(point);
    all.code()
}

/// Una carpeta que solo pueden tocar los administradores y Windows. Se borra al terminar.
struct Private(PathBuf);
impl Private {
    fn new() -> Result<Self> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let path = sys::folders().windows.join("Temp").join(format!("brisa-{}-{}", std::process::id(), sys::file_time_now()));
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"), SDDL_REVISION_1, &mut sd, None)?;
            let who = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
            let done = CreateDirectoryW(&HSTRING::from(path.as_path()), Some(&who));
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            done?;
        }
        Ok(Self(path))
    }
}
impl Drop for Private {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Los `.inf` de una carpeta y de las que tiene dentro.
fn infs(folder: &Path) -> Vec<PathBuf> {
    let mut list = Vec::new();
    for e in fs::read_dir(folder).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => list.extend(infs(&e.path())),
            Ok(t) if t.is_file() && e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("inf")) => list.push(e.path()),
            _ => {}
        }
    }
    list
}

/// Copia el archivo a `safe`, donde ya nadie puede cambiarlo, comprueba ahí la huella que da Microsoft y lo abre.
fn unpack(cab: &Path, sha: [u8; 32], safe: &Path) -> Result<PathBuf> {
    let bad = || Error::from_hresult(E_ACCESSDENIED);
    let (own, to) = (safe.join("driver.cab"), safe.join("driver"));
    fs::copy(cab, &own)?;
    if store::sha256_of(&mut fs::File::open(&own)?).map_err(|_| bad())? != sha {
        return Err(bad());
    }
    fs::create_dir_all(&to)?;
    const NO_WINDOW: u32 = 0x0800_0000;
    let done = Command::new(sys::folders().system32.join("expand.exe")).arg("-F:*").arg(&own).arg(&to).creation_flags(NO_WINDOW).output()?;
    if done.status.success() { Ok(to) } else { Err(bad()) }
}

fn install_pack(id: &str, folder: &Path) -> Result<Outcome> {
    let official = catalog::file(id).map_err(|_| Error::from_hresult(E_ACCESSDENIED))?;
    let safe = Private::new()?;
    let inside = unpack(&package(folder, id), official.sha, &safe.0)?;
    let (mut done, mut all) = (false, Outcome::default());
    for inf in infs(&inside) {
        let mut reboot = windows::core::BOOL::default();
        // Windows comprueba la firma y solo lo pone en los aparatos para los que es mejor que el que tienen.
        match unsafe { DiInstallDriverW(None, &HSTRING::from(inf.as_path()), DIINSTALLDRIVER_FLAGS(0), Some(&mut reboot)) } {
            Ok(()) => { done = true; all.reboot |= reboot.as_bool(); }
            Err(e) if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() => all.kept = true,
            Err(_) => all.failed = true,
        }
    }
    // Un paquete trae a veces drivers para otros aparatos: si uno entró, lo demás no es un problema.
    all.kept &= !done;
    all.failed |= !done && !all.kept;
    Ok(all)
}

/// Un punto de restauración de Windows alrededor de la instalación.
mod restore {
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, PSECURITY_DESCRIPTOR},
            System::{
                Com::{CoInitializeSecurity, EOAC_NONE, RPC_C_AUTHN_LEVEL_PKT_PRIVACY, RPC_C_IMP_LEVEL_IMPERSONATE},
                LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
                Restore::{BEGIN_SYSTEM_CHANGE, DEVICE_DRIVER_INSTALL, END_SYSTEM_CHANGE, RESTOREPOINTINFOW, STATEMGRSTATUS},
            },
        },
        core::{BOOL, s, w},
    };

    // Se busca al usarla: hay ediciones de Windows sin Restaurar sistema, y Brisa tiene que abrirse igual.
    type Set = unsafe extern "system" fn(*const RESTOREPOINTINFOW, *mut STATEMGRSTATUS) -> BOOL;

    pub struct Point(Set, i64);
    impl Point {
        /// `None` si está apagado en este equipo o Windows no pudo.
        pub fn new() -> Option<Self> {
            unsafe {
                // Windows llama de vuelta a quien pide el punto: hay que dejar entrar a sus servicios.
                let mut sd = PSECURITY_DESCRIPTOR::default();
                ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("O:BAG:BAD:(A;;0x3;;;LS)(A;;0x3;;;NS)(A;;0x3;;;PS)(A;;0x3;;;SY)(A;;0x3;;;BA)"), SDDL_REVISION_1, &mut sd, None).ok()?;
                let _ = CoInitializeSecurity(Some(sd), -1, None, None, RPC_C_AUTHN_LEVEL_PKT_PRIVACY, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE, None);
                let _ = LocalFree(Some(HLOCAL(sd.0)));
                let library = LoadLibraryExW(w!("srclient.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                let set: Set = std::mem::transmute(GetProcAddress(library, s!("SRSetRestorePointW"))?);
                let mut info = RESTOREPOINTINFOW { dwEventType: BEGIN_SYSTEM_CHANGE, dwRestorePtType: DEVICE_DRIVER_INSTALL, ..Default::default() };
                let mut name = [0u16; 256];
                for (to, c) in name.iter_mut().zip("Brisa: antes de instalar drivers".encode_utf16()) {
                    *to = c;
                }
                info.szDescription = name;
                let mut state = STATEMGRSTATUS::default();
                (set(&info, &mut state).as_bool() && { state.nStatus }.0 == 0).then_some(Self(set, state.llSequenceNumber))
            }
        }
    }
    impl Drop for Point {
        fn drop(&mut self) {
            let info = RESTOREPOINTINFOW { dwEventType: END_SYSTEM_CHANGE, dwRestorePtType: DEVICE_DRIVER_INSTALL, llSequenceNumber: self.1, ..Default::default() };
            let _ = unsafe { (self.0)(&info, &mut STATEMGRSTATUS::default()) };
        }
    }
}

/// Vuelve a preguntar a Windows Update y solo instala lo que él ofrece, así que nadie puede colar otra cosa.
fn install_here(ids: &[String]) -> Result<Outcome> {
    unsafe {
        let s = session()?;
        let list: IUpdateCollection = CoCreateInstance(&UpdateCollection, None, CLSCTX_INPROC_SERVER)?;
        for u in search(&s)? {
            let id = u.Identity()?.UpdateID()?.to_string().to_lowercase();
            if ids.contains(&id) {
                if u.EulaAccepted()? == VARIANT_FALSE {
                    u.AcceptEula()?;
                }
                list.Add(&u)?;
            }
        }
        if list.Count()? == 0 {
            return Ok(Outcome { failed: true, ..Default::default() });
        }
        let get = s.CreateUpdateDownloader()?;
        get.SetUpdates(&list)?;
        get.Download()?;
        let put = s.CreateUpdateInstaller()?;
        put.SetUpdates(&list)?;
        let done = put.Install()?;
        Ok(Outcome { failed: done.ResultCode()? != orcSucceeded || list.Count()? as usize != ids.len(), reboot: done.RebootRequired()?.as_bool(), ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(class: &str, maker: &str, problem: u32) -> Device {
        Device { name: "x".into(), class: class.into(), maker: maker.into(), version: "1".into(), date: None, problem, ids: vec![], matched: String::new() }
    }

    #[test]
    fn dates_and_ids() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_745), (2026, 10, 19));
        assert_eq!(civil(-1), (1969, 12, 31));
        assert_eq!(civil(19_782), (2024, 2, 29));
        assert!(valid("13639463-00db-4646-803d-528026140d88"));
        for bad in ["", "13639463-00db-4646-803d-528026140d8", "13639463-00db-4646-803d-528026140d8g", "13639463000db-4646-803d-528026140d88", "13639463-00db-4646-803d-528026140d88 --otra"] {
            assert!(!valid(bad), "{bad}");
        }
        for bad in ["", "+", "no-vale", "+x13639463-00db-4646-803d-528026140d88", "13639463-00db-4646-803d-528026140d88", "+w13639463-00db-4646-803d-528026140d88,", "+ñ"] {
            assert_eq!(helper(bad, "x"), 1, "{bad}");
        }
        let (a, b) = ("13639463-00db-4646-803d-528026140d88", "f184db24-8d1d-4ccc-89d5-c6e232547181");
        assert_eq!(parse(&format!("-w{a},c{b}")), Some((false, vec![a.into()], vec![b.into()])));
        for n in 0..16 {
            assert_eq!(Outcome::of(n).unwrap().code(), n as i32);
        }
        assert!(Outcome::of(16).is_none() && Outcome::of(0xC000_0005).is_none());
    }

    #[test]
    fn shows_what_matters() {
        assert!(worth_showing(&device("Net", "Realtek", 0)));
        assert!(!worth_showing(&device("Net", "Microsoft", 0)) && !worth_showing(&device("SoftwareComponent", "Intel", 0)));
        assert!(worth_showing(&device("USB", "", 28)), "sin driver");
        assert!(page(&device("Display", "NVIDIA", 0)).is_some() && page(&device("Media", "NVIDIA", 0)).is_none());
        assert_eq!(page(&device("Display", "Advanced Micro Devices, Inc.", 0)), page(&device("Display", "AMD", 0)));
    }

    /// Solo lee los de este equipo.
    #[test]
    fn reads_this_pc() {
        let start = std::time::Instant::now();
        let all = devices();
        println!("{} aparatos en {:?}", all.len(), start.elapsed());
        for d in &all {
            println!("{}\t{}\t{}\t{}\t{:?}\t{}\t{}\t{:?}", d.class, d.name, d.maker, d.version, d.date, d.problem, d.matched, d.ids);
        }
    }

    #[test]
    fn the_private_folder_goes_away() {
        // Solo un administrador puede crearla.
        let Ok(p) = Private::new() else { return };
        let path = p.0.clone();
        fs::create_dir(path.join("driver")).unwrap();
        fs::write(path.join("driver").join("Uno.INF"), "x").unwrap();
        fs::write(path.join("otro.txt"), "x").unwrap();
        assert_eq!(infs(&path), [path.join("driver").join("Uno.INF")]);
        drop(p);
        assert!(!path.exists());
    }

    /// Pregunta de verdad a Microsoft, baja el driver más pequeño y comprueba su huella, sin instalar nada:
    /// `cargo test real_drivers -- --ignored`
    #[test]
    #[ignore]
    fn real_drivers() {
        let start = std::time::Instant::now();
        let found = check();
        println!("{} drivers nuevos en {:?}; bloqueados: {}", found.offers.len(), start.elapsed(), blocked());
        for o in &found.offers {
            println!("  {o:?}");
            assert!(valid(&o.id));
        }
        assert!(found.windows.is_none() && found.catalog.is_none(), "{:?} {:?}", found.windows, found.catalog);
        let Some(small) = found.offers.iter().filter(|o| o.size.is_some_and(|s| s < 8 << 20)).min_by_key(|o| o.size) else { return };
        let dir = std::env::temp_dir().join(format!("brisa-drivers-{}", std::process::id()));
        fs::create_dir_all(dir.join("dentro")).unwrap();
        let cab = package(&dir, &small.id);
        assert_eq!(catalog::download(&small.id, &cab, |_, _| true), Ok(true));
        let sha = catalog::file(&small.id).unwrap().sha;
        let inside = unpack(&cab, sha, &dir.join("dentro")).unwrap();
        println!("  {}: {} .inf", small.name, infs(&inside).len());
        assert!(!infs(&inside).is_empty());
        // Con un solo byte cambiado, no se abre.
        let mut bytes = fs::read(&cab).unwrap();
        bytes[100] ^= 1;
        fs::write(&cab, bytes).unwrap();
        assert!(unpack(&cab, sha, &dir.join("dentro")).is_err());
        assert_eq!(catalog::download(&small.id, &cab, |_, _| false), Ok(false));
        assert!(!cab.exists(), "detenida, no deja nada");
        fs::remove_dir_all(dir).unwrap();
    }
}
