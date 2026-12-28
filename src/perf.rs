//! Uso y temperaturas del equipo. Solo lee lo que Windows y el controlador de la gráfica ofrecen a cualquier programa:
//! no instala controladores ni cambia ventiladores. Por eso no hay temperatura del procesador.

use std::{
    ffi::{CStr, c_char, c_void},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE},
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetLogicalDrives, OPEN_EXISTING},
        System::{
            IO::DeviceIoControl,
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
        },
    },
    core::{HSTRING, PCSTR, s, w},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub celsius: Option<i32>,
    /// Porcentajes.
    pub used: Option<u32>,
    pub fan: Option<u32>,
    pub watts: Option<u32>,
    pub memory: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    pub name: String,
    /// «C: D:»
    pub letters: String,
    pub celsius: Option<i32>,
    /// A partir de aquí, el propio disco pide que se le mire.
    pub warn: i32,
    /// Porcentaje del tiempo trabajando desde la lectura anterior.
    pub busy: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub cpu_name: String,
    /// De 0 a 1.
    pub cpu: f32,
    pub memory: (u64, u64),
    pub gpu: Option<Gpu>,
    pub drives: Vec<Drive>,
}

/// Guarda la lectura anterior: el uso es la diferencia entre dos.
pub struct Reader {
    cpu_name: String,
    times: (u64, u64),
    nvidia: Option<Nvidia>,
    disks: Vec<Disk>,
    cooled: Option<Instant>,
}

impl Reader {
    pub fn new() -> Self {
        let letters = letters();
        Self { cpu_name: cpu_name(), times: cpu_times(), nvidia: Nvidia::open(), disks: (0..16).filter_map(|n| Disk::open(n, &letters)).collect(), cooled: None }
    }

    pub fn read(&mut self) -> Sample {
        let now = cpu_times();
        let (idle, total) = (now.0.saturating_sub(self.times.0), now.1.saturating_sub(self.times.1));
        self.times = now;
        // La temperatura de un disco cambia despacio y preguntarla le da trabajo.
        let cool = self.cooled.is_none_or(|t| t.elapsed() > Duration::from_secs(10));
        if cool {
            self.cooled = Some(Instant::now());
        }
        Sample {
            cpu_name: self.cpu_name.clone(),
            cpu: if total == 0 { 0.0 } else { (1.0 - idle as f32 / total as f32).clamp(0.0, 1.0) },
            memory: memory(),
            gpu: self.nvidia.as_ref().and_then(Nvidia::read),
            drives: self.disks.iter_mut().map(|d| d.read(cool)).collect(),
        }
    }
}

// ---------- Procesador y memoria ----------

fn cpu_name() -> String {
    let name = windows_registry::LOCAL_MACHINE.open(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_string("ProcessorNameString")).unwrap_or_default();
    tidy(&name)
}

/// «AMD Ryzen 5 7600X 6-Core Processor» queda en «AMD Ryzen 5 7600X».
fn tidy(name: &str) -> String {
    let name = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let name = name.split(" @").next().unwrap_or_default();
    let words = name.split_whitespace().filter(|w| !["CPU", "Processor"].contains(w) && !w.ends_with("-Core"));
    words.collect::<Vec<_>>().join(" ")
}

/// Tiempo parado y tiempo total, de todos los núcleos.
fn cpu_times() -> (u64, u64) {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    let n = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    match unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) } {
        // El tiempo del sistema ya incluye el parado.
        Ok(()) => (n(idle), n(kernel) + n(user)),
        Err(_) => (0, 0),
    }
}

/// Usada y total, en bytes.
fn memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) => (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys),
        Err(_) => (0, 0),
    }
}

// ---------- Discos ----------

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Sin permiso de lectura ni de escritura: solo para preguntarle por sí mismo.
fn ask_only(path: &str) -> Option<Handle> {
    unsafe { CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(Handle)
}

fn control(h: &Handle, code: u32, input: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut n) = (vec![0u8; 2048], 0);
    let given = (!input.is_empty()).then_some(input.as_ptr() as *const c_void);
    unsafe { DeviceIoControl(h.0, code, given, input.len() as u32, Some(out.as_mut_ptr() as _), out.len() as u32, Some(&mut n), None) }.ok()?;
    out.truncate(n as usize);
    Some(out)
}

const QUERY_PROPERTY: u32 = 0x002D_1400;
const PERFORMANCE: u32 = 0x0007_0020;
const DISK_EXTENTS: u32 = 0x0056_0000;

fn property(h: &Handle, id: u32) -> Option<Vec<u8>> {
    let mut query = [0u8; 12];
    query[..4].copy_from_slice(&id.to_le_bytes());
    control(h, QUERY_PROPERTY, &query)
}
fn bytes<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at + N)?.try_into().ok()
}

/// Temperatura y aviso de `STORAGE_TEMPERATURE_DATA_DESCRIPTOR`.
fn heat(b: &[u8]) -> Option<(i32, i32)> {
    let short = |at| bytes(b, at).map(i16::from_le_bytes).map(i32::from);
    if u16::from_le_bytes(bytes(b, 12)?) == 0 {
        return None;
    }
    let (now, warn) = (short(26)?, short(10)?);
    // Los que no lo saben contestan con valores imposibles.
    (1..=120).contains(&now).then_some((now, if (40..=110).contains(&warn) { warn } else { 60 }))
}

fn model(b: &[u8]) -> Option<String> {
    let at = u32::from_le_bytes(bytes(b, 16)?) as usize;
    let text = b.get(at..).filter(|_| at > 0)?;
    let text = String::from_utf8_lossy(&text[..text.iter().position(|c| *c == 0)?]).split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// En qué disco está cada letra.
fn letters() -> Vec<(char, u32)> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask >> i & 1 == 1).filter_map(|i| {
        let c = (b'A' + i) as char;
        let out = control(&ask_only(&format!(r"\\.\{c}:"))?, DISK_EXTENTS, &[])?;
        Some((c, u32::from_le_bytes(bytes(&out, 8)?)))
    }).collect()
}

struct Disk {
    handle: Handle,
    now: Drive,
    /// Tiempo parado y hora de la lectura anterior.
    times: Option<(i64, i64)>,
}

impl Disk {
    fn open(n: u32, letters: &[(char, u32)]) -> Option<Self> {
        let handle = ask_only(&format!(r"\\.\PhysicalDrive{n}"))?;
        let name = property(&handle, 0).and_then(|b| model(&b))?;
        let letters = letters.iter().filter(|l| l.1 == n).map(|l| format!("{}:", l.0)).collect::<Vec<_>>().join(" ");
        Some(Self { handle, now: Drive { name, letters, warn: 60, ..Default::default() }, times: None })
    }

    fn read(&mut self, cool: bool) -> Drive {
        if cool {
            // 52 es el propio disco; 51, su controladora.
            let found = [52, 51].iter().find_map(|id| property(&self.handle, *id).and_then(|b| heat(&b)));
            self.now.celsius = found.map(|f| f.0);
            self.now.warn = found.map_or(60, |f| f.1);
        }
        let times = control(&self.handle, PERFORMANCE, &[]).and_then(|b| Some((i64::from_le_bytes(bytes(&b, 32)?), i64::from_le_bytes(bytes(&b, 56)?))));
        self.now.busy = match (self.times, times) {
            (Some(a), Some(b)) if b.1 > a.1 => Some((100.0 * (1.0 - (b.0 - a.0) as f64 / (b.1 - a.1) as f64)).round().clamp(0.0, 100.0) as u32),
            _ => None,
        };
        self.times = times;
        self.now.clone()
    }
}

// ---------- Gráfica ----------

type Device = *mut c_void;
type Ask<T> = unsafe extern "C" fn(Device, *mut T) -> i32;

/// La biblioteca que instala el controlador de NVIDIA. Se abre solo desde la carpeta del sistema.
struct Nvidia {
    device: Device,
    name: String,
    heat: Option<unsafe extern "C" fn(Device, u32, *mut u32) -> i32>,
    fan: Option<Ask<u32>>,
    power: Option<Ask<u32>>,
    usage: Option<Ask<[u32; 2]>>,
    memory: Option<Ask<[u64; 3]>>,
    close: Option<unsafe extern "C" fn() -> i32>,
}

impl Nvidia {
    fn open() -> Option<Self> {
        unsafe {
            let lib = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            // Cada función se pide por su nombre y con la firma que documenta NVIDIA.
            macro_rules! get {
                ($name:expr) => {{
                    let name: PCSTR = $name;
                    GetProcAddress(lib, name).map(|f| std::mem::transmute_copy(&f))
                }};
            }
            let init: Option<unsafe extern "C" fn() -> i32> = get!(s!("nvmlInit_v2"));
            let first: Option<unsafe extern "C" fn(u32, *mut Device) -> i32> = get!(s!("nvmlDeviceGetHandleByIndex_v2"));
            let called: Option<unsafe extern "C" fn(Device, *mut c_char, u32) -> i32> = get!(s!("nvmlDeviceGetName"));
            if init?() != 0 {
                return None;
            }
            let mut me = Self {
                device: std::ptr::null_mut(),
                name: String::new(),
                heat: get!(s!("nvmlDeviceGetTemperature")),
                fan: get!(s!("nvmlDeviceGetFanSpeed")),
                power: get!(s!("nvmlDeviceGetPowerUsage")),
                usage: get!(s!("nvmlDeviceGetUtilizationRates")),
                memory: get!(s!("nvmlDeviceGetMemoryInfo")),
                close: get!(s!("nvmlShutdown")),
            };
            let mut text = [0 as c_char; 97];
            if first?(0, &mut me.device) != 0 || called?(me.device, text.as_mut_ptr(), 96) != 0 {
                return None;
            }
            me.name = CStr::from_ptr(text.as_ptr()).to_string_lossy().into_owned();
            Some(me)
        }
    }

    fn read(&self) -> Option<Gpu> {
        fn get<T: Default>(device: Device, f: Option<Ask<T>>) -> Option<T> {
            let mut v = T::default();
            (unsafe { f?(device, &mut v) } == 0).then_some(v)
        }
        let celsius = self.heat.and_then(|f| {
            let mut v = 0;
            (unsafe { f(self.device, 0, &mut v) } == 0).then_some(v as i32)
        });
        Some(Gpu {
            name: self.name.replace("NVIDIA ", ""),
            celsius,
            used: get(self.device, self.usage).map(|u| u[0].min(100)),
            fan: get(self.device, self.fan),
            watts: get(self.device, self.power).map(|mw| (mw + 500) / 1000),
            // Total, libre y usada.
            memory: get(self.device, self.memory).map(|m| (m[2], m[0])),
        })
    }
}

impl Drop for Nvidia {
    fn drop(&mut self) {
        if let Some(f) = self.close {
            unsafe { f() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_names() {
        assert_eq!(tidy("AMD Ryzen 5 7600X 6-Core Processor             "), "AMD Ryzen 5 7600X");
        assert_eq!(tidy("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz"), "Intel Core i7-9700K");
    }

    #[test]
    fn ignores_impossible_temperatures() {
        let mut b = [0u8; 40];
        let mut set = |at: usize, v: i16| b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        set(10, 83);
        set(12, 1);
        set(26, 42);
        assert_eq!(heat(&b), Some((42, 83)));
        b[26..28].copy_from_slice(&i16::MIN.to_le_bytes());
        assert_eq!(heat(&b), None);
        b[26..28].copy_from_slice(&37i16.to_le_bytes());
        b[10..12].copy_from_slice(&i16::MIN.to_le_bytes());
        assert_eq!(heat(&b), Some((37, 60)), "sin aviso propio se usa uno prudente");
        assert_eq!(heat(&b[..20]), None);
        assert_eq!(model(&[0; 10]), None);
    }

    /// Con carga de verdad: el disco y el procesador tienen que subir.
    #[test]
    #[ignore]
    fn notices_work() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("brisa-carga-{}", std::process::id()));
        let mut r = Reader::new();
        r.read();
        std::thread::sleep(Duration::from_secs(1));
        let rest = r.read();
        let until = Instant::now() + Duration::from_secs(2);
        let burn: Vec<_> = (0..std::thread::available_parallelism().unwrap().get() / 2).map(|_| std::thread::spawn(move || while Instant::now() < until { std::hint::spin_loop() })).collect();
        let (mut f, block) = (std::fs::File::create(&path).unwrap(), vec![7u8; 4 << 20]);
        for _ in 0..60 {
            f.write_all(&block).unwrap();
            f.sync_data().unwrap();
        }
        burn.into_iter().for_each(|b| b.join().unwrap());
        let work = r.read();
        drop(f);
        std::fs::remove_file(&path).unwrap();
        let c = |s: &Sample| s.drives.iter().find(|d| d.letters.contains("C:")).unwrap().busy.unwrap();
        println!("procesador {:.2} -> {:.2}, disco C: {} -> {}", rest.cpu, work.cpu, c(&rest), c(&work));
        assert!(work.cpu > 0.4 && c(&work) > c(&rest));
    }

    #[test]
    fn reads_this_pc() {
        let mut r = Reader::new();
        r.read();
        std::thread::sleep(Duration::from_millis(600));
        let t = Instant::now();
        let s = r.read();
        println!("{} ms {s:#?}", t.elapsed().as_millis());
        assert!((0.0..=1.0).contains(&s.cpu) && s.memory.0 > 0 && s.memory.0 < s.memory.1 && !s.cpu_name.is_empty());
        assert!(s.drives.iter().any(|d| d.letters.contains("C:")));
    }
}
