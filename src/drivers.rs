//! Los drivers del equipo y los más nuevos que ofrece Windows Update. Brisa nunca los baja de otra parte:
//! un driver manda en el equipo entero, y los de Microsoft están comprobados para ese aparato.

use crate::{originals::sandbox, sys};
use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::*,
            Properties::{DEVPKEY_Device_Class, DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_DriverDate, DEVPKEY_Device_DriverProvider, DEVPKEY_Device_DriverVersion, DEVPKEY_Device_FriendlyName, DEVPKEY_Device_ProblemCode, DEVPROPTYPE},
        },
        Foundation::{DEVPROPKEY, E_ACCESSDENIED, VARIANT_FALSE},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            UpdateAgent::*,
        },
    },
    core::{BSTR, Error, Interface, PCWSTR, Result, w},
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
}

/// Un driver más nuevo que ofrece Windows Update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub title: String,
    pub maker: String,
    pub date: Option<(i64, u32, u32)>,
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
                let (mut kind, mut buf, mut n) = (DEVPROPTYPE::default(), [0u8; 1024], 0);
                SetupDiGetDevicePropertyW(set, &info, key, &mut kind, Some(&mut buf), Some(&mut n), 0).ok()?;
                Some(buf[..(n as usize).min(buf.len())].to_vec())
            };
            let text = |key: &DEVPROPKEY| {
                let wide: Vec<u16> = bytes(key).unwrap_or_default().as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
                String::from_utf16_lossy(&wide).trim().to_string()
            };
            let name = Some(text(&DEVPKEY_Device_FriendlyName)).filter(|n| !n.is_empty()).unwrap_or_else(|| text(&DEVPKEY_Device_DeviceDesc));
            let d = Device {
                class: text(&DEVPKEY_Device_Class),
                maker: text(&DEVPKEY_Device_DriverProvider),
                version: text(&DEVPKEY_Device_DriverVersion),
                // Décimas de microsegundo desde 1601.
                date: bytes(&DEVPKEY_Device_DriverDate).and_then(|b| b.try_into().ok()).map(|b| civil((i64::from_le_bytes(b) / 864_000_000_000) - 134_774)),
                problem: bytes(&DEVPKEY_Device_ProblemCode).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes),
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

/// La página de drivers del fabricante de la tarjeta gráfica: ahí salen antes que en Windows Update.
pub fn page(d: &Device) -> Option<&'static str> {
    let maker = d.maker.to_lowercase();
    if !d.class.eq_ignore_ascii_case("display") {
        return None;
    }
    [("nvidia", "https://www.nvidia.com/drivers/"), ("advanced micro", "https://www.amd.com/support"), ("amd", "https://www.amd.com/support"), ("intel", "https://www.intel.com/content/www/us/en/support/detect.html")]
        .iter().find(|(m, _)| maker.contains(m)).map(|x| x.1)
}

// ---------- Windows Update ----------

const WANTED: &str = "IsInstalled=0 and Type='Driver' and IsHidden=0";

/// En las pruebas no se busca ni se instala nada.
fn pretend(done: Option<&[String]>) -> Vec<Offer> {
    use std::sync::Mutex;
    static DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut all = DONE.lock().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    all.extend(done.unwrap_or_default().iter().filter(|d| !d.ends_with('2')).cloned());
    let offer = |n: u32, name: &str, maker: &str| Offer { id: format!("00000000-0000-0000-0000-00000000000{n}"), name: name.into(), title: format!("{maker} - {name}"), maker: maker.into(), date: Some((2026, 11, n)) };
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
        (0..list.Count()?).map(|i| list.get_Item(i)).collect()
    }
}

/// Pregunta a Windows Update. Usa internet y puede tardar un minuto.
pub fn check() -> Result<Vec<Offer>> {
    if sandbox::prefix().is_some() {
        return Ok(pretend(None));
    }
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
                title,
            });
        }
    }
    Ok(list)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub all: bool,
    pub reboot: bool,
}

pub const HELPER: &str = "--drivers";

fn valid(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() })
}

/// Instala los elegidos con un solo permiso de administrador.
pub fn install(ids: &[String]) -> Result<Outcome> {
    if sandbox::prefix().is_some() {
        pretend(Some(ids));
        return Ok(Outcome { all: ids.iter().all(|i| !i.ends_with('2')), reboot: true });
    }
    if sys::is_admin() {
        return install_here(ids);
    }
    let me = std::env::current_exe()?;
    let p = sys::start(&me.to_string_lossy(), &format!("{HELPER} {}", ids.join(",")), w!("runas"))?.ok_or_else(|| Error::from_hresult(E_ACCESSDENIED))?;
    p.wait();
    match p.code() {
        Some(c @ 0..=3) => Ok(Outcome { all: c & 1 == 0, reboot: c & 2 != 0 }),
        _ => Err(Error::from_hresult(E_ACCESSDENIED)),
    }
}

/// El proceso elevado contesta con su código: 1 si algo falló y 2 si hace falta reiniciar.
pub fn helper(argument: &str) -> i32 {
    let ids: Vec<String> = argument.split(',').map(str::to_string).collect();
    if !ids.iter().all(|i| valid(i)) {
        return 1;
    }
    install_here(&ids).map_or(1, |o| i32::from(!o.all) + if o.reboot { 2 } else { 0 })
}

/// Vuelve a preguntar a Windows Update y solo instala lo que él ofrece, así que nadie puede colar otra cosa.
fn install_here(ids: &[String]) -> Result<Outcome> {
    let _com = sys::Com::new();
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
            return Ok(Outcome { all: false, reboot: false });
        }
        let get = s.CreateUpdateDownloader()?;
        get.SetUpdates(&list)?;
        get.Download()?;
        let put = s.CreateUpdateInstaller()?;
        put.SetUpdates(&list)?;
        let done = put.Install()?;
        Ok(Outcome { all: done.ResultCode()? == orcSucceeded && list.Count()? as usize == ids.len(), reboot: done.RebootRequired()?.as_bool() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(class: &str, maker: &str, problem: u32) -> Device {
        Device { name: "x".into(), class: class.into(), maker: maker.into(), version: "1".into(), date: None, problem }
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
        assert_eq!(helper("no-vale"), 1);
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
            println!("{}\t{}\t{}\t{}\t{:?}\t{}", d.class, d.name, d.maker, d.version, d.date, d.problem);
        }
    }

    /// Pregunta de verdad a Windows Update, sin instalar: `cargo test real_drivers -- --ignored`
    #[test]
    #[ignore]
    fn real_drivers() {
        let start = std::time::Instant::now();
        let all = check().unwrap();
        println!("{} drivers nuevos en {:?}", all.len(), start.elapsed());
        for o in &all {
            println!("{o:?}");
            assert!(valid(&o.id));
        }
    }
}
