//! Los programas instalados, tal como Windows los tiene apuntados, y la forma de quitarlos.

use crate::{launch, sys, text::fold};
use regex_lite::Regex;
use std::{collections::HashSet, path::Path, sync::LazyLock};
use windows::{
    ApplicationModel::PackageSignatureKind,
    Management::Deployment::PackageManager,
    core::{Error, HSTRING, PCWSTR, Result},
};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

pub const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const VIEW_64: u32 = 0x100;
const VIEW_32: u32 = 0x200;
const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Desktop,
    /// Lo quita Windows Installer.
    Msi,
    Store,
}

#[derive(Clone, Debug, Default)]
pub struct Program {
    /// `colmena|clave` en el registro, o el nombre completo del paquete de la Store.
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub size: u64,
    pub source: Source,
    pub command: String,
    pub dir: String,
    pub icon: String,
    /// Su desinstalador ya no existe.
    pub orphan: bool,
}

pub fn hives() -> [(&'static str, &'static Key, u32); 3] {
    [("lm64", LOCAL_MACHINE, VIEW_64), ("lm32", LOCAL_MACHINE, VIEW_32), ("cu", CURRENT_USER, 0)]
}

fn text(k: &Key, name: &str) -> String {
    k.get_string(name).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Con `hidden` incluye componentes que Windows no muestra: sirven para no borrar carpetas compartidas.
pub fn read_all(hidden: bool) -> Vec<Program> {
    static GUID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\{[0-9A-Fa-f-]{36}\}$").unwrap());
    let (mut list, mut seen) = (Vec::new(), HashSet::new());
    for (hive, base, view) in hives() {
        let Ok(root) = base.options().read().access(view).open(UNINSTALL) else { continue };
        for key in root.keys().into_iter().flatten() {
            let Ok(k) = root.options().read().access(view).open(&key) else { continue };
            let number = |n: &str| k.get_u32(n).unwrap_or(0);
            let (name, command) = (text(&k, "DisplayName"), text(&k, "UninstallString"));
            if name.is_empty() || !hidden && (number("SystemComponent") == 1 || number("NoRemove") == 1 || !text(&k, "ParentKeyName").is_empty()) {
                continue;
            }
            let msi = number("WindowsInstaller") == 1 && GUID.is_match(&key);
            if command.is_empty() && !msi && !hidden {
                continue;
            }
            let version = text(&k, "DisplayVersion");
            if !hidden && !seen.insert(format!("{name}|{version}|{command}").to_lowercase()) {
                continue;
            }
            let mut p = Program {
                id: format!("{hive}|{key}"),
                publisher: text(&k, "Publisher"),
                size: u64::from(number("EstimatedSize")) * 1024,
                source: if msi { Source::Msi } else { Source::Desktop },
                command: if msi { key.clone() } else { command },
                dir: text(&k, "InstallLocation"),
                icon: icon_path(&text(&k, "DisplayIcon")),
                orphan: false,
                name,
                version,
            };
            p.orphan = !hidden && find(&p).is_none();
            list.push(p);
        }
    }
    list
}

/// Un error al leer cuenta como «sigue instalado»: solo se da por quitado lo que Windows confirma que no está.
pub fn still_installed(p: &Program) -> bool {
    let Some((hive, key)) = p.id.split_once('|') else { return true };
    let Some((_, base, view)) = hives().into_iter().find(|h| h.0 == hive) else { return true };
    match base.options().read().access(view).open(format!(r"{UNINSTALL}\{key}")) {
        Ok(k) => k.get_string("DisplayName").is_ok_and(|s| !s.trim().is_empty()),
        Err(e) => e.code().0 != NOT_FOUND,
    }
}

/// Quita el número de icono del final: `C:\x\app.exe,0`.
pub fn icon_path(source: &str) -> String {
    static INDEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",\s*-?\d+\s*$").unwrap());
    INDEX.replace(&sys::expand(source), "").trim_matches(['"', ' ']).to_string()
}

/// Separa el ejecutable de sus argumentos. Muchos programas guardan la ruta con espacios y sin comillas.
pub fn split(command: &str, exists: impl Fn(&str) -> bool) -> Option<(String, String)> {
    static EXE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(exe|cmd|bat|com)").unwrap());
    let command = sys::expand(command);
    let command = command.trim();
    let pair = |exe: &str, args: &str| Some((exe.to_string(), args.trim().to_string()));
    if let Some(rest) = command.strip_prefix('"') {
        let (exe, args) = rest.split_once('"')?;
        return if exe.is_empty() { None } else { pair(exe, args) };
    }
    for m in EXE.find_iter(command) {
        let (exe, args) = command.split_at(m.end());
        if (args.is_empty() || args.starts_with(char::is_whitespace)) && exists(exe) {
            return pair(exe, args);
        }
    }
    // Solo nombres sueltos como "MsiExec.exe": nunca un trozo de una ruta partida por un espacio.
    let (exe, args) = command.split_once(' ').unwrap_or((command, ""));
    if exe.is_empty() || exe.contains(['\\', '/']) { None } else { pair(exe, args) }
}

pub fn is_file(p: &str) -> bool {
    // Una ruta de red podría dejar la lista esperando a un servidor apagado.
    !p.starts_with(r"\\") && Path::new(p).is_file()
}

fn find(p: &Program) -> Option<(String, String)> {
    if p.source == Source::Msi {
        return Some((sys::folders().system32.join("msiexec.exe").to_string_lossy().into_owned(), format!("/x{}", p.command)));
    }
    split(&p.command, is_file).filter(|(exe, _)| !exe.contains('\\') || is_file(exe))
}

/// Abre el desinstalador del programa. Puede no haber proceso que esperar: a veces Windows se lo pasa a otro ya abierto.
/// Los que son una dirección, como `steam://`, abren una tienda que sigue abierta después: a esa no se la espera.
pub fn start_uninstaller(p: &Program) -> Result<(Option<sys::Process>, sys::Family)> {
    let (exe, args) = find(p).ok_or_else(|| Error::from_hresult(windows::core::HRESULT(NOT_FOUND)))?;
    let mut family = sys::Family::new();
    let process = sys::start(&exe, &args, PCWSTR::null())?;
    if let Some(process) = process.as_ref().filter(|_| !args.contains("://")) {
        family.follow(process);
    }
    Ok((process, family))
}

/// Otros que siguen instalados y se llaman igual con algo más detrás, como «Armoury Crate Service».
pub fn companions(p: &Program, all: &[Program]) -> Vec<String> {
    let name = fold(p.name.trim());
    let mut found: Vec<String> = all.iter().filter(|o| o.id != p.id && name.chars().count() > 3)
        .filter(|o| fold(&o.name).strip_prefix(name.as_str()).is_some_and(|r| !r.starts_with(char::is_alphanumeric)))
        .map(|o| o.name.clone()).collect();
    found.sort();
    found.dedup();
    found
}

/// Aplicaciones que Windows necesita o que cuesta recuperar si se quitan.
const KEEP: [&str; 7] = [
    "microsoft.windowsstore", "microsoft.desktopappinstaller", "microsoft.storepurchaseapp", "microsoft.sechealthui",
    "microsoft.windowsterminal", "microsoftwindows.", "microsoft.windows.",
];

/// Las de Microsoft Store que aparecen en el menú Inicio.
pub fn store() -> Result<Vec<Program>> {
    let menu = launch::read()?;
    let mut list = Vec::new();
    for package in PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())? {
        let read = || -> Result<Option<Program>> {
            let id = package.Id()?;
            let name = id.Name()?.to_string().to_lowercase();
            if package.IsFramework()? || package.IsResourcePackage()? || package.SignatureKind()? == PackageSignatureKind::System || KEEP.iter().any(|k| name.starts_with(k)) {
                return Ok(None);
            }
            let family = format!("{}!", id.FamilyName()?);
            let Some(app) = menu.iter().find(|a| a.id.starts_with(&family)) else { return Ok(None) };
            let v = id.Version()?;
            Ok(Some(Program {
                id: id.FullName()?.to_string(),
                name: app.name.clone(),
                publisher: package.PublisherDisplayName().map(|s| s.to_string()).unwrap_or_default(),
                version: format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision),
                source: Source::Store,
                dir: package.InstalledPath().map(|s| s.to_string()).unwrap_or_default(),
                icon: launch::shell_name(&app.id),
                ..Default::default()
            }))
        };
        // Un paquete dañado no debe esconder a los demás.
        if let Ok(Some(p)) = read() {
            list.push(p);
        }
    }
    Ok(list)
}

pub fn remove_store_app(p: &Program) -> Result<()> {
    let done = PackageManager::new()?.RemovePackageAsync(&HSTRING::from(&p.id))?.join()?;
    done.ExtendedErrorCode()?.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_companions() {
        let p = |id: &str, name: &str| Program { id: id.into(), name: name.into(), ..Default::default() };
        let all = [p("1", "Armoury Crate"), p("2", "ARMOURY CRATE Service"), p("3", "Armoury Crates"), p("4", "Git"), p("5", "Git Extra")];
        assert_eq!(companions(&all[0], &all), ["ARMOURY CRATE Service"]);
        assert!(companions(&all[3], &all).is_empty(), "un nombre tan corto coincide por casualidad");
    }

    #[test]
    fn splits_commands() {
        let there = |p: &str| p == r"C:\Program Files\Mi App\un.exe";
        let some = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(split(r#""C:\A b\u.exe" /S"#, there), some(r"C:\A b\u.exe", "/S"));
        assert_eq!(split(r"C:\Program Files\Mi App\un.exe /S /x=1", there), some(r"C:\Program Files\Mi App\un.exe", "/S /x=1"));
        assert_eq!(split("MsiExec.exe /X{12}", there), some("MsiExec.exe", "/X{12}"));
        assert_eq!(split(r"C:\Program Files\Otra\un.exe /S", there), None, "nunca ejecuta C:\\Program");
        assert_eq!(split(r#""C:\sin cierre"#, there), None);
        assert_eq!(split("", there), None);
        assert_eq!(icon_path(r#""C:\x\a.exe",-101"#), r#"C:\x\a.exe"#);
        assert_eq!(icon_path(r"C:\x,1\a.ico"), r"C:\x,1\a.ico");
    }

    #[test]
    fn reads_what_is_installed() {
        let (shown, all) = (read_all(false), read_all(true));
        assert!(!all.is_empty() && shown.len() <= all.len());
        assert!(all.iter().all(still_installed));
        assert!(!still_installed(&Program { id: "cu|no-existe-brisa".into(), ..Default::default() }));
        // Sin sesión de escritorio, como en algunos servidores de pruebas, la Store puede no responder.
        match store() {
            Ok(s) => println!("{} de escritorio, {} de la Store, {} sin desinstalador", shown.len(), s.len(), shown.iter().filter(|p| p.orphan).count()),
            Err(e) => println!("Store: {e}"),
        }
    }
}
