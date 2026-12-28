//! Tareas, servicios y registros que siguen apuntando a un programa que ya no está. Solo cuenta lo que está roto:
//! su archivo tiene que haber desaparecido. Antes de quitar nada se guarda una copia que Windows sabe importar.

use crate::{
    leftovers::{Reason, full, inside},
    programs, startup, sys,
};
use regex_lite::Regex;
use std::{fs, io::ErrorKind, os::windows::process::CommandExt, path::Path, process::Command, sync::LazyLock};
use windows::{
    Win32::{
        Foundation::E_INVALIDARG,
        System::{Services::*, TaskScheduler::*, Variant::VARIANT},
    },
    core::{BSTR, Error, HSTRING, Interface, Result},
};
use windows_registry::LOCAL_MACHINE;

const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
const NOT_FOUND: [i32; 2] = [0x8007_0002_u32 as i32, 0x8007_0003_u32 as i32];

/// Como texto: `task|\ASUS\Tarea`, `service|Nombre` o `entry|lm32|{clave}`. Una ruta nunca lleva `|`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub id: String,
    pub reason: Reason,
    pub name: String,
    /// El archivo o la carpeta que ya no existe.
    pub target: String,
    /// Windows no lo enseña en su lista de programas.
    pub hidden: bool,
}

pub fn is_trace(id: &str) -> bool {
    ["task|", "service|", "entry|"].iter().any(|p| id.starts_with(p))
}

/// Un registro de esta persona o una tarea se pueden quitar a veces sin permiso; si no, se pide después.
pub fn needs_admin(id: &str) -> bool {
    !sys::is_admin() && (id.starts_with("service|") || id.starts_with("entry|lm"))
}

/// Si algo desapareció de verdad. Un disco desconectado, la red, un permiso negado o la carpeta de Windows no cuentan.
fn gone(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\"
        && Path::new(&path[..3]).is_dir()
        && !inside(path, &sys::folders().windows.to_string_lossy())
        && fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// El ejecutable de una orden, aunque ya no exista.
fn target(command: &str) -> String {
    static EXE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(.+?\.(?:exe|cmd|bat|com))(?:\s|$)").unwrap());
    let command = command.trim().trim_start_matches(r"\??\");
    if let Some((exe, _)) = programs::split(command, programs::is_file) {
        return full(&exe);
    }
    EXE.captures(command).map(|c| full(&c[1])).unwrap_or_default()
}

// ---------- Leer ----------

pub fn read() -> Vec<Trace> {
    let mut list = Vec::new();
    let _ = tasks(&mut list);
    for name in LOCAL_MACHINE.open(SERVICES).and_then(|k| k.keys().map(|k| k.collect::<Vec<_>>())).unwrap_or_default() {
        list.extend(service(&name));
    }
    for (hive, base, view) in programs::hives() {
        let keys = base.options().read().access(view).open(programs::UNINSTALL).and_then(|k| k.keys().map(|k| k.collect::<Vec<_>>()));
        list.extend(keys.unwrap_or_default().iter().filter_map(|k| entry(hive, k)));
    }
    list.retain(|t| !t.id.contains(['\n', '\r']));
    list
}

fn look(id: &str) -> Option<Trace> {
    let (kind, rest) = id.split_once('|')?;
    match kind {
        "task" => task(&startup::find_task(rest).ok()?).ok()?,
        "service" => service(rest),
        "entry" => rest.split_once('|').and_then(|(hive, key)| entry(hive, key)),
        _ => None,
    }
}

fn tasks(list: &mut Vec<Trace>) -> Result<()> {
    fn walk(folder: &ITaskFolder, list: &mut Vec<Trace>) -> Result<()> {
        unsafe {
            if folder.Path()?.to_string().eq_ignore_ascii_case(r"\Microsoft") {
                return Ok(());
            }
            let all = folder.GetTasks(TASK_ENUM_HIDDEN.0)?;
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
    walk(&unsafe { startup::scheduler()?.GetFolder(&BSTR::from(r"\"))? }, list)
}

/// Rota solo si nada de lo que abre existe ya.
fn task(t: &IRegisteredTask) -> Result<Option<Trace>> {
    unsafe {
        let path = t.Path()?.to_string();
        if inside(&path, r"\Microsoft") {
            return Ok(None);
        }
        let (actions, mut n, mut first) = (t.Definition()?.Actions()?, 0, String::new());
        actions.Count(&mut n)?;
        for i in 1..=n {
            let Ok(a) = actions.get_Item(i)?.cast::<IExecAction>() else { return Ok(None) };
            let mut exe = BSTR::new();
            a.Path(&mut exe)?;
            let file = full(&exe.to_string());
            if !gone(&file) {
                return Ok(None);
            }
            if first.is_empty() {
                first = file;
            }
        }
        Ok((n > 0).then(|| Trace { name: path.trim_start_matches('\\').into(), id: format!("task|{path}"), reason: Reason::Task, target: first, hidden: true }))
    }
}

/// Un servicio normal, no un controlador ni una plantilla, cuyo programa ya no existe y del que no depende otro.
fn service(name: &str) -> Option<Trace> {
    let all = LOCAL_MACHINE.open(SERVICES).ok()?;
    let k = all.open(name).ok()?;
    let kind = k.get_u32("Type").ok()?;
    if kind & 0x30 == 0 || kind & 0xCF != 0 || k.get_u32("DeleteFlag").is_ok_and(|d| d != 0) {
        return None;
    }
    let file = target(&k.get_string("ImagePath").ok()?);
    if !gone(&file) {
        return None;
    }
    let needed = all.keys().ok()?.any(|o| all.open(&o).and_then(|o| o.get_multi_string("DependOnService")).is_ok_and(|d| d.iter().any(|d| d.eq_ignore_ascii_case(name))));
    (!needed).then(|| Trace { id: format!("service|{name}"), reason: Reason::Service, name: name.into(), target: file, hidden: true })
}

/// Un programa apuntado en Windows sin desinstalador ni carpeta.
fn entry(hive: &str, key: &str) -> Option<Trace> {
    let (_, base, view) = programs::hives().into_iter().find(|h| h.0 == hive)?;
    if key.is_empty() || key.contains('\\') {
        return None;
    }
    let k = base.options().read().access(view).open(format!(r"{}\{key}", programs::UNINSTALL)).ok()?;
    let text = |n: &str| k.get_string(n).map(|s| s.trim().to_string()).unwrap_or_default();
    let number = |n: &str| k.get_u32(n).unwrap_or(0);
    let (name, command, dir) = (text("DisplayName"), text("UninstallString"), text("InstallLocation"));
    if number("WindowsInstaller") == 1 || command.is_empty() && dir.is_empty() {
        return None;
    }
    let (exe, dir) = ((!command.is_empty()).then(|| target(&command)), (!dir.is_empty()).then(|| full(&dir)));
    if [&exe, &dir].into_iter().flatten().any(|p| !gone(p)) {
        return None;
    }
    Some(Trace {
        id: format!("entry|{hive}|{key}"),
        reason: Reason::Entry,
        hidden: name.is_empty() || number("SystemComponent") == 1,
        name: if name.is_empty() { key.into() } else { name },
        target: dir.or(exe)?,
    })
}

pub fn exists(id: &str) -> bool {
    let missing = |e: &Error| NOT_FOUND.contains(&e.code().0);
    match id.split_once('|') {
        Some(("task", path)) => { let _com = sys::Com::new(); there(startup::find_task(path), missing) }
        // Windows lo termina de borrar al cerrar los programas que lo miraban.
        Some(("service", name)) => LOCAL_MACHINE.open(format!(r"{SERVICES}\{name}")).map(|k| k.get_u32("DeleteFlag").unwrap_or(0) == 0).unwrap_or_else(|e| !missing(&e)),
        Some(("entry", rest)) => rest.split_once('|').and_then(|(hive, key)| {
            let (_, base, view) = programs::hives().into_iter().find(|h| h.0 == hive)?;
            Some(there(base.options().read().access(view).open(format!(r"{}\{key}", programs::UNINSTALL)), missing))
        }).unwrap_or(false),
        _ => false,
    }
}

/// Existe, o no se pudo saber: solo se da por quitado lo que Windows confirma.
fn there<T>(found: Result<T>, missing: impl Fn(&Error) -> bool) -> bool {
    found.err().is_none_or(|e| !missing(&e))
}

// ---------- Copia ----------

/// Guarda cada pieza en su propio archivo y devuelve las que quedaron guardadas.
pub fn back_up(ids: &[String], dir: &Path) -> Vec<String> {
    let _com = sys::Com::new();
    if ids.is_empty() || fs::create_dir_all(dir).is_err() {
        return vec![];
    }
    ids.iter().enumerate().filter(|(i, id)| save(id, dir, i + 1).unwrap_or(false)).map(|p| p.1.clone()).collect()
}

fn save(id: &str, dir: &Path, n: usize) -> Result<bool> {
    let (kind, rest) = id.split_once('|').ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
    let safe: String = rest.chars().map(|c| if c.is_alphanumeric() || " ._-{}".contains(c) { c } else { '_' }).take(80).collect();
    let safe = safe.trim_matches(['_', ' ', '.']);
    if kind == "task" {
        let xml = unsafe { startup::find_task(rest)?.Xml()? }.to_string();
        let bytes: Vec<u8> = std::iter::once(0xFEFF).chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        fs::write(dir.join(format!("{n} {safe}.xml")), &bytes)?;
        return Ok(xml.contains("<Task"));
    }
    let key = match (kind, rest.split_once('|')) {
        ("service", _) => format!(r"HKLM\{SERVICES}\{rest}"),
        ("entry", Some(("lm64", key))) => format!(r"HKLM\{}\{key}", programs::UNINSTALL),
        // Con la ruta completa, para que al importarla vuelva al sitio de los de 32 bits.
        ("entry", Some(("lm32", key))) => format!(r"HKLM\{}\{key}", programs::UNINSTALL.replacen(r"SOFTWARE\", r"SOFTWARE\WOW6432Node\", 1)),
        ("entry", Some(("cu", key))) => format!(r"HKCU\{}\{key}", programs::UNINSTALL),
        _ => return Ok(false),
    };
    const NO_WINDOW: u32 = 0x0800_0000;
    let file = dir.join(format!("{n} {safe}.reg"));
    let ok = Command::new(sys::folders().system32.join("reg.exe")).args(["export", &key]).arg(&file).args(["/y", "/reg:64"]).creation_flags(NO_WINDOW).output()?.status.success();
    Ok(ok && fs::metadata(&file)?.len() > 40)
}

// ---------- Quitar ----------

/// Vuelve a comprobar que sigue rota: una lista manipulada no puede llevarse algo que funciona.
pub fn remove(id: &str) -> Result<()> {
    let _com = sys::Com::new();
    let bad = || Error::from_hresult(E_INVALIDARG);
    look(id).ok_or_else(bad)?;
    let (kind, rest) = id.split_once('|').ok_or_else(bad)?;
    match kind {
        "task" => unsafe { startup::scheduler()?.GetFolder(&BSTR::from(r"\"))?.DeleteTask(&BSTR::from(rest), 0) },
        "service" => unsafe {
            const DELETE: u32 = 0x1_0000;
            let manager = OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?;
            let result = OpenServiceW(manager, &HSTRING::from(rest), DELETE).and_then(|s| {
                let r = DeleteService(s);
                let _ = CloseServiceHandle(s);
                r
            });
            let _ = CloseServiceHandle(manager);
            result
        },
        _ => {
            let (hive, key) = rest.split_once('|').ok_or_else(bad)?;
            let (_, base, view) = programs::hives().into_iter().find(|h| h.0 == hive).ok_or_else(bad)?;
            base.options().read().write().access(view).open(programs::UNINSTALL)?.remove_tree(key)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_registry::CURRENT_USER;

    fn unique(what: &str) -> String {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        format!("BrisaPrueba-{what}-{t}")
    }
    /// Quita lo que cree la prueba, aunque falle.
    struct Clean(String, std::path::PathBuf);
    impl Drop for Clean {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(format!(r"{}\{}", programs::UNINSTALL, self.0));
            let _ = Command::new("schtasks").args(["/delete", "/tn", &self.0, "/f"]).output();
            let _ = fs::remove_dir_all(&self.1);
        }
    }

    #[test]
    fn only_what_is_really_gone() {
        let f = sys::folders();
        assert!(gone(r"C:\BrisaPrueba no existe\a.exe"));
        let free = (b'E'..=b'Z').map(|c| format!("{}:\\", c as char)).find(|d| !Path::new(d).is_dir()).unwrap();
        for bad in [format!(r"{free}juego\a.exe"), r"\\servidor\x\a.exe".into(), String::new(), "a.exe".into(), r"C:\".into(), f.windows.join("no-existe.exe").to_string_lossy().into(), f.system32.join("notepad.exe").to_string_lossy().into(), f.profile.to_string_lossy().into()] {
            assert!(!gone(&bad), "{bad}");
        }
        assert_eq!(target(r"C:\Nada De Esto\Mi App\s.exe -k uno"), r"C:\Nada De Esto\Mi App\s.exe");
        assert_eq!(target(r#""C:\Nada De Esto\s.exe" -k"#), r"C:\Nada De Esto\s.exe");
        assert_eq!(target(r"\??\C:\Nada\s.exe"), r"C:\Nada\s.exe");
        assert!(target("MsiExec.exe /X{1}").is_empty() && target(r"system32\drivers\x.sys").is_empty());
        assert!(service("Schedule").is_none() && service("Spooler").is_none() && look(r"task|\Microsoft\Windows\Defrag\ScheduledDefrag").is_none());
        assert!(remove("service|Spooler").is_err() && remove("algo").is_err() && exists("service|Spooler"));
    }

    #[test]
    fn saves_a_copy_and_removes_a_registry_entry() {
        let name = unique("registro");
        let c = Clean(name.clone(), std::env::temp_dir().join(&name));
        let k = CURRENT_USER.create(format!(r"{}\{name}", programs::UNINSTALL)).unwrap();
        let id = format!("entry|cu|{name}");
        k.set_string("InstallLocation", std::env::temp_dir().to_string_lossy()).unwrap();
        assert!(look(&id).is_none() && remove(&id).is_err() && exists(&id), "su carpeta existe");
        k.set_string("InstallLocation", r"C:\BrisaPrueba no existe\App").unwrap();
        k.set_string("UninstallString", r"C:\BrisaPrueba no existe\App\setup.exe /x").unwrap();
        assert!(read().iter().any(|t| t.id == id && t.hidden && t.target == r"C:\BrisaPrueba no existe\App"));
        assert_eq!(back_up(&[id.clone(), "entry|cu|no-existe-brisa".into()], &c.1), std::slice::from_ref(&id));
        remove(&id).unwrap();
        assert!(!exists(&id));
        let file = fs::read_dir(&c.1).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().contains("registro")).unwrap();
        assert!(Command::new("reg").arg("import").arg(file).output().unwrap().status.success());
        assert!(look(&id).is_some(), "la copia lo devuelve igual");
    }

    #[test]
    fn saves_a_copy_and_removes_a_task() {
        let name = unique("tarea");
        let c = Clean(name.clone(), std::env::temp_dir().join(&name));
        let run = |args: &[&str]| Command::new("schtasks").args(args).output().unwrap().status.success();
        let _com = sys::Com::new();
        let id = format!(r"task|\{name}");
        assert!(run(&["/create", "/tn", &name, "/tr", "whoami.exe", "/sc", "daily", "/st", "03:00", "/f"]));
        assert!(look(&id).is_none() && remove(&id).is_err(), "la tarea funciona");
        assert!(run(&["/create", "/tn", &name, "/tr", r"'C:\BrisaPrueba no existe\a.exe' /x", "/sc", "daily", "/st", "03:00", "/f"]));
        assert!(read().iter().any(|t| t.id == id && t.target == r"C:\BrisaPrueba no existe\a.exe"));
        assert_eq!(back_up(std::slice::from_ref(&id), &c.1), std::slice::from_ref(&id));
        remove(&id).unwrap();
        assert!(!exists(&id));
        let file = fs::read_dir(&c.1).unwrap().flatten().next().unwrap().path();
        assert!(run(&["/create", "/tn", &name, "/xml", &file.to_string_lossy(), "/f"]));
        assert!(look(&id).is_some(), "la copia la devuelve igual");
    }

    #[test]
    fn copies_a_service() {
        let c = Clean(unique("servicio"), std::env::temp_dir().join(unique("servicio")));
        assert_eq!(back_up(&["service|Spooler".into()], &c.1).len(), 1);
        let text = fs::read(fs::read_dir(&c.1).unwrap().flatten().next().unwrap().path()).unwrap();
        let text = String::from_utf16_lossy(&text.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>());
        assert!(text.contains(r"CurrentControlSet\Services\Spooler]") && text.contains("ImagePath"));
    }
}
