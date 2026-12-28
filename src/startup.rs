//! Lo que se abre al iniciar sesión, y cómo apagarlo sin borrarlo: Brisa cambia las mismas marcas que el
//! Administrador de tareas, así que cualquiera de los dos puede volver a encenderlo.

use crate::{launch, programs, sys};
use regex_lite::Regex;
use std::{fs, path::Path, sync::LazyLock};
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, E_INVALIDARG, VARIANT_BOOL},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            TaskScheduler::*,
            Variant::VARIANT,
        },
    },
    core::{BSTR, Error, Interface, Result, w},
};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
const VIEW_64: u32 = 0x100;
const VIEW_32: u32 = 0x200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Run,
    /// El registro de los programas de 32 bits.
    Run32,
    Folder,
    Task,
    Store,
}

impl Place {
    const ALL: [(Place, &'static str); 5] = [(Place::Run, "run"), (Place::Run32, "run32"), (Place::Folder, "folder"), (Place::Task, "task"), (Place::Store, "store")];
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Place::Run | Place::Run32 => ("Registro", "Registry"),
            Place::Folder => ("Carpeta de Inicio", "Startup folder"),
            Place::Task => ("Tarea programada", "Scheduled task"),
            Place::Store => ("Microsoft Store", "Microsoft Store"),
        }
    }
    /// Subclave donde Windows guarda si está encendido.
    fn approved(self) -> &'static str {
        match self {
            Place::Run => "Run",
            Place::Run32 => "Run32",
            _ => "StartupFolder",
        }
    }
}

/// Dónde está apuntado un programa. Como texto: `run|lm|Discord`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Id {
    pub place: Place,
    /// Vale para todos los usuarios del equipo, así que cambiarlo pide permiso de administrador.
    pub shared: bool,
    pub name: String,
}

impl Id {
    fn new(place: Place, shared: bool, name: impl Into<String>) -> Self {
        Self { place, shared, name: name.into() }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.splitn(3, '|');
        let place = parts.next()?;
        let shared = match parts.next()? { "lm" => true, "cu" => false, _ => return None };
        let name = parts.next().filter(|n| !n.is_empty())?;
        Some(Self::new(Place::ALL.iter().find(|p| p.1 == place)?.0, shared, name))
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let place = Place::ALL.iter().find(|p| p.0 == self.place).map_or("", |p| p.1);
        write!(f, "{place}|{}|{}", if self.shared { "lm" } else { "cu" }, self.name)
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: Id,
    pub name: String,
    pub maker: String,
    pub path: String,
    pub icon: String,
    pub on: bool,
    /// Lo decide la organización que administra el equipo.
    pub locked: bool,
    /// Apunta a un archivo que ya no existe.
    pub missing: bool,
}

/// Los programas de la Store y del Escritorio pueden ser enlaces especiales que `is_file` no reconoce.
fn there(path: &str) -> bool {
    path.starts_with(r"\\") || fs::symlink_metadata(path).is_ok()
}

/// Programas que solo sirven para abrir otra cosa: su nombre no dice nada.
fn is_host(exe: &str) -> bool {
    let stem = exe.rsplit('\\').next().unwrap_or(exe).to_lowercase();
    ["rundll32", "cmd", "powershell", "pwsh", "wscript", "cscript", "mshta", "conhost", "explorer", "msiexec", "regsvr32", "java", "javaw", "python", "pythonw", "node"].contains(&stem.trim_end_matches(".exe"))
}

/// Un nombre que se entienda: «Discord» en vez de «Update», y nada de códigos.
fn label(name: &str, exe: &str, args: &str, description: &str) -> String {
    static STARTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)--processStart[ =]"?([^" ]+?)(\.exe)?("|\s|$)"#).unwrap());
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[_-]?\{?[0-9A-Fa-f]{8,}[0-9A-Fa-f-]*\}?$|^com\.").unwrap());
    if let Some(c) = STARTS.captures(args) {
        return c[1].to_string();
    }
    let windows = sys::folders().windows.to_string_lossy().to_lowercase();
    let unclear = CODE.is_match(name) || exe.to_lowercase().starts_with(&windows);
    if unclear && !description.is_empty() && !is_host(exe) {
        return description.to_string();
    }
    let clean = name.trim_start_matches("electron.app.");
    if clean.is_empty() { name.to_string() } else { clean.to_string() }
}

/// Completa las órdenes que solo dicen el nombre del archivo.
fn locate(exe: &str, folder: &str) -> String {
    if exe.contains('\\') {
        return exe.to_string();
    }
    let f = sys::folders();
    let file = if exe.contains('.') { exe.to_string() } else { format!("{exe}.exe") };
    let near = Some(folder).filter(|d| !d.is_empty()).map(|d| Path::new(d).join(&file));
    near.into_iter().chain([f.system32.join(&file), f.windows.join(&file)]).find(|p| p.is_file()).map_or(exe.to_string(), |p| p.to_string_lossy().into_owned())
}

fn item(id: Id, name: &str, command: &str, folder: &str, on: bool) -> Item {
    // Sin comillas y con una ruta que ya no existe, se enseña la orden tal cual.
    let (exe, args) = programs::split(command, there).unwrap_or_else(|| (sys::expand(command), String::new()));
    let path = locate(&exe, &sys::expand(folder));
    let (description, maker) = sys::file_details(&path);
    // Algunos fabricantes se olvidan de rellenarlo.
    let maker = if maker.starts_with("TODO") { String::new() } else { maker };
    Item { name: label(name, &path, &args, &description), maker, missing: path.contains('\\') && !there(&path), icon: path.clone(), path, on, locked: false, id }
}

fn base(shared: bool) -> &'static Key {
    if shared { LOCAL_MACHINE } else { CURRENT_USER }
}

/// El primer byte dice si está encendido: par, sí; impar, no. Sin marca, está encendido.
fn is_on(mark: Option<&[u8]>) -> bool {
    mark.and_then(|b| b.first()).is_none_or(|b| b & 1 == 0)
}

fn mark(old: Option<&[u8]>, on: bool, now: u64) -> [u8; 12] {
    let mut m = [0; 12];
    let first = old.and_then(|b| b.first().copied()).filter(|b| (2..=7).contains(b)).unwrap_or(2);
    m[0] = if on { first & !1 } else { first | 1 };
    if !on {
        m[4..].copy_from_slice(&now.to_le_bytes());
    }
    m
}

pub fn read() -> Vec<Item> {
    let mut list = Vec::new();
    // La lista del menú Inicio da el nombre y el icono de las aplicaciones de la Store.
    let menu = launch::read().unwrap_or_default();
    let _com = sys::Com::new();

    for (place, shared, view) in [(Place::Run, false, 0), (Place::Run, true, VIEW_64), (Place::Run32, true, VIEW_32)] {
        let Ok(k) = base(shared).options().read().access(view).open(RUN) else { continue };
        for (name, _) in k.values().into_iter().flatten() {
            let command = k.get_string(&name).unwrap_or_default();
            if !name.is_empty() && !command.trim().is_empty() {
                let id = Id::new(place, shared, name.as_str());
                let on = state(&id).unwrap_or(true);
                list.push(item(id, &name, &command, "", on));
            }
        }
    }

    for (shared, dir) in [(false, &sys::folders().startup), (true, &sys::folders().shared_startup)] {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let (file, path) = (e.file_name().to_string_lossy().into_owned(), e.path().to_string_lossy().into_owned());
            if file.eq_ignore_ascii_case("desktop.ini") || e.path().is_dir() {
                continue;
            }
            let target = if file.to_lowercase().ends_with(".lnk") { sys::shortcut_target(&path).unwrap_or_else(|| path.clone()) } else { path };
            let id = Id::new(Place::Folder, shared, file.as_str());
            let on = state(&id).unwrap_or(true);
            let name = file.rsplit_once('.').map_or(file.as_str(), |p| p.0);
            list.push(Item { name: name.to_string(), ..item(id, name, &format!("\"{target}\""), "", on) });
        }
    }

    // Sin tareas programadas la página sigue siendo útil.
    let _ = tasks(&mut list);

    if let Ok(root) = CURRENT_USER.open(PACKAGES) {
        for family in root.keys().into_iter().flatten() {
            let Some(app) = menu.iter().find(|a| a.id.split('!').next() == Some(&family)) else { continue };
            let Ok(package) = root.open(&family) else { continue };
            for task in package.keys().into_iter().flatten() {
                let Ok(state) = package.open(&task).and_then(|k| k.get_u32("State")) else { continue };
                list.push(Item {
                    id: Id::new(Place::Store, false, format!(r"{family}\{task}")),
                    name: app.name.clone(),
                    maker: String::new(),
                    path: String::new(),
                    icon: launch::shell_name(&app.id),
                    on: state == 2 || state == 4,
                    locked: state == 3 || state == 4,
                    missing: false,
                });
            }
        }
    }
    list
}

pub fn scheduler() -> Result<ITaskService> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let none = VARIANT::default();
        s.Connect(&none, &none, &none, &none)?;
        Ok(s)
    }
}

fn tasks(list: &mut Vec<Item>) -> Result<()> {
    fn walk(folder: &ITaskFolder, list: &mut Vec<Item>) -> Result<()> {
        unsafe {
            // Las de Windows no se enseñan: apagarlas puede romper algo.
            if folder.Path()?.to_string().eq_ignore_ascii_case(r"\Microsoft") {
                return Ok(());
            }
            let all = folder.GetTasks(0)?;
            for i in 1..=all.Count()? {
                if let Ok(Some(t)) = all.get_Item(&VARIANT::from(i)).and_then(|t| task(&t)) {
                    list.push(t);
                }
            }
            let inner = folder.GetFolders(0)?;
            for i in 1..=inner.Count()? {
                let _ = inner.get_Item(&VARIANT::from(i)).and_then(|f| walk(&f, list));
            }
        }
        Ok(())
    }
    walk(&unsafe { scheduler()?.GetFolder(&BSTR::from(r"\"))? }, list)
}

/// Solo las que se abren al iniciar sesión o al encender el equipo.
fn task(t: &IRegisteredTask) -> Result<Option<Item>> {
    unsafe {
        let d = t.Definition()?;
        let (triggers, mut n, mut starts) = (d.Triggers()?, 0, false);
        triggers.Count(&mut n)?;
        for i in 1..=n {
            let mut kind = TASK_TRIGGER_TYPE2::default();
            triggers.get_Item(i)?.Type(&mut kind)?;
            starts |= kind == TASK_TRIGGER_LOGON || kind == TASK_TRIGGER_BOOT;
        }
        if !starts {
            return Ok(None);
        }
        let Ok(action) = d.Actions()?.get_Item(1)?.cast::<IExecAction>() else { return Ok(None) };
        let (mut exe, mut args, mut folder) = (BSTR::new(), BSTR::new(), BSTR::new());
        action.Path(&mut exe)?;
        action.Arguments(&mut args)?;
        action.WorkingDirectory(&mut folder)?;
        let command = format!("\"{}\" {args}", exe.to_string().trim_matches(['"', ' ']));
        let id = Id::new(Place::Task, true, t.Path()?.to_string());
        Ok(Some(item(id, &t.Name()?.to_string(), &command, folder.to_string().trim_matches('"'), t.Enabled()?.as_bool())))
    }
}

/// Si está encendido ahora mismo.
pub fn state(id: &Id) -> Result<bool> {
    match id.place {
        Place::Run | Place::Run32 | Place::Folder => {
            let k = base(id.shared).options().read().access(VIEW_64).open(format!(r"{APPROVED}\{}", id.place.approved()));
            Ok(is_on(k.and_then(|k| k.get_value(&id.name)).ok().as_deref()))
        }
        Place::Task => unsafe { Ok(find_task(&id.name)?.Enabled()?.as_bool()) },
        Place::Store => CURRENT_USER.open(format!(r"{PACKAGES}\{}", id.name))?.get_u32("State").map(|s| s == 2 || s == 4),
    }
}

pub fn find_task(path: &str) -> Result<IRegisteredTask> {
    unsafe { scheduler()?.GetFolder(&BSTR::from(r"\"))?.GetTask(&BSTR::from(path)) }
}

pub fn set(id: &Id, on: bool) -> Result<()> {
    let _com = sys::Com::new();
    match id.place {
        Place::Run | Place::Run32 | Place::Folder => {
            let k = base(id.shared).options().read().write().access(VIEW_64).create().open(format!(r"{APPROVED}\{}", id.place.approved()))?;
            let old = k.get_value(&id.name).ok();
            k.set_bytes(&id.name, Type::Bytes, &mark(old.as_deref(), on, sys::file_time_now()))
        }
        Place::Task => unsafe { find_task(&id.name)?.SetEnabled(VARIANT_BOOL::from(on)) },
        Place::Store => {
            let k = CURRENT_USER.options().read().write().open(format!(r"{PACKAGES}\{}", id.name))?;
            if k.get_u32("State")? > 2 {
                return Err(Error::from_hresult(E_ACCESSDENIED));
            }
            if on {
                k.set_u32("UserEnabledStartupOnce", 1)?;
            }
            k.set_u32("State", if on { 2 } else { 1 })
        }
    }
}

pub const HELPER: &str = "--startup";

/// Pide permiso de administrador para cambiar uno solo, en otro proceso que solo hace esto.
pub fn set_elevated(id: &Id, on: bool) -> Result<()> {
    let me = std::env::current_exe()?;
    // En hexadecimal, un nombre raro no puede convertirse en otro argumento.
    let hex: String = id.to_string().bytes().map(|b| format!("{b:02x}")).collect();
    if let Some(p) = sys::start(&me.to_string_lossy(), &format!("{HELPER} {} {hex}", if on { "on" } else { "off" }), w!("runas"))? {
        p.wait();
    }
    Ok(())
}

/// El trabajo del proceso elevado: solo cambia lo que de verdad está en la lista.
pub fn helper(on: &str, hex: &str) -> Result<()> {
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect();
    let id = bytes.and_then(|b| String::from_utf8(b).ok()).and_then(|s| Id::parse(&s));
    match (id, on) {
        (Some(id), "on" | "off") if id.shared && read().iter().any(|i| i.id == id) => set(&id, on == "on"),
        _ => Err(Error::from_hresult(E_INVALIDARG)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(what: &str) -> String {
        format!("BrisaPrueba-{what}-{}", sys::file_time_now())
    }

    #[test]
    fn marks_like_windows_does() {
        assert!(is_on(None) && is_on(Some(&[])) && is_on(Some(&[2, 0])) && is_on(Some(&[6])));
        assert!(!is_on(Some(&[3, 0])) && !is_on(Some(&[7])));
        assert_eq!(mark(None, false, 0x01dd5d17_9b65be8e), [3, 0, 0, 0, 0x8e, 0xbe, 0x65, 0x9b, 0x17, 0x5d, 0xdd, 1]);
        assert_eq!(mark(Some(&[7, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1]), true, 9), [6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(mark(Some(&[6]), false, 0)[0], 7);
    }

    #[test]
    fn names_that_people_understand() {
        let edge = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        assert_eq!(label("Discord", r"C:\x\Update.exe", r#"--processStart Discord.exe --process-start-args "-m""#, "Update"), "Discord");
        assert_eq!(label("MicrosoftEdgeAutoLaunch_3409B873FBB8F1547AC88F2EBF0F571B", edge, "--x", "Microsoft Edge"), "Microsoft Edge");
        assert_eq!(label("electron.app.Twinkle Tray", r"C:\x\t.exe", "", "Twinkle"), "Twinkle Tray");
        assert_eq!(label("Steam", r"C:\x\steam.exe", "-silent", "Steam Client Bootstrapper"), "Steam");
        let host = sys::folders().system32.join("rundll32.exe");
        assert_eq!(label("Mi panel", &host.to_string_lossy(), "x.dll,a", "Proceso de Windows"), "Mi panel");
    }

    #[test]
    fn ids_survive_the_trip() {
        for s in ["run|cu|Steam", "run32|lm|a|b", r"task|lm|\ASUS\x", "folder|cu|Año \"1\".lnk"] {
            assert_eq!(Id::parse(s).unwrap().to_string(), s);
        }
        for bad in ["", "run", "run|xx|a", "otro|cu|a", "run|cu|"] {
            assert!(Id::parse(bad).is_none(), "{bad}");
        }
        // El proceso elevado rechaza lo que no está en la lista, lo propio de la persona y lo que no entiende.
        let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
        for bad in [hex("run|lm|no-existe-brisa"), hex("run|cu|Steam"), "zz".into(), "abc".into(), String::new(), "ñ".into()] {
            assert!(helper("off", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn switches_and_comes_back() {
        struct Clean(Vec<(String, String)>, String);
        impl Drop for Clean {
            fn drop(&mut self) {
                for (key, name) in &self.0 {
                    let _ = CURRENT_USER.options().read().write().open(key).and_then(|k| k.remove_value(name));
                }
                let _ = CURRENT_USER.remove_tree(format!(r"{PACKAGES}\{}", self.1));
            }
        }
        let (run, folder, store) = (unique("registro"), unique("carpeta"), unique("tienda"));
        let _clean = Clean(vec![(RUN.into(), run.clone()), (format!(r"{APPROVED}\Run"), run.clone()), (format!(r"{APPROVED}\StartupFolder"), folder.clone())], store.clone());
        let nothing = sys::folders().system32.join("whoami.exe");
        CURRENT_USER.create(RUN).unwrap().set_string(&run, format!("\"{}\"", nothing.display())).unwrap();
        CURRENT_USER.create(format!(r"{PACKAGES}\{store}\t")).unwrap().set_u32("State", 0).unwrap();

        let ids = [Id::new(Place::Run, false, run.as_str()), Id::new(Place::Folder, false, folder), Id::new(Place::Store, false, format!(r"{store}\t"))];
        for id in &ids {
            for on in [false, true, false] {
                set(id, on).unwrap();
                assert_eq!(state(id).unwrap(), on, "{id}");
            }
        }
        let mine = read().into_iter().find(|i| i.id == ids[0]).expect("aparece en la lista");
        assert!(!mine.on && !mine.missing && Path::new(&mine.path).is_file());
        assert!(CURRENT_USER.open(RUN).unwrap().get_string(&run).is_ok(), "apagar no borra nada");
    }

    #[test]
    fn switches_a_task() {
        let name = unique("tarea");
        let run = |args: &[&str]| std::process::Command::new("schtasks").args(args).output().unwrap().status.success();
        assert!(run(&["/create", "/tn", &name, "/tr", "whoami.exe", "/sc", "daily", "/st", "03:00", "/f"]));
        let id = Id::new(Place::Task, true, format!(r"\{name}"));
        let got: Vec<bool> = [false, true].map(|on| set(&id, on).is_ok() && { let _com = sys::Com::new(); state(&id).is_ok_and(|s| s == on) }).into();
        assert!(run(&["/delete", "/tn", &name, "/f"]));
        assert_eq!(got, [true, true]);
    }

    #[test]
    fn reads_this_pc_and_asks_before_touching_what_is_shared() {
        for i in read() {
            println!("{} {} | {} | {:?} | {}{}", if i.on { "[x]" } else { "[ ]" }, i.name, i.maker, i.id.place, i.path, if i.missing { " (no existe)" } else { "" });
        }
        if !sys::is_admin() {
            let e = set(&Id::new(Place::Run, true, "no-existe-brisa"), false).unwrap_err();
            assert_eq!(e.code(), E_ACCESSDENIED);
        }
    }
}
