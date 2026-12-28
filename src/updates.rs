//! Versiones nuevas con winget, el gestor de programas que ya trae Windows, y las de la propia Brisa.

use crate::{originals::sandbox, store, sys};
use regex_lite::Regex;
use std::{os::windows::process::CommandExt, process::Command};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub id: String,
    pub name: String,
    pub old: String,
    pub new: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// winget no está en este equipo.
    Missing,
    /// Lo que dijo winget.
    Said(String),
}

const NOTHING: i32 = 0x8A15_002B_u32 as i32;
const REBOOT: i32 = 0x8A15_0109_u32 as i32;

/// En las pruebas no se instala nada: contesta como lo haría winget.
fn pretend(args: &[&str]) -> (i32, String) {
    use std::sync::Mutex;
    static DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut done = DONE.lock().unwrap();
    if args[0] == "upgrade" && args[1] == "--id" {
        std::thread::sleep(std::time::Duration::from_millis(400));
        if args[2] == "Falla.Siempre" {
            return (0x8A15_0101_u32 as i32, String::new());
        }
        done.push(args[2].into());
        return (0, String::new());
    }
    if args[0] == "error" {
        return (0, "0x8a150101 : APPINSTALLER\nLa aplicación está en uso.\n".into());
    }
    let mut table = String::from("Nombre           Id                 Versión  Disponible Origen\n----------------------------------------------------------------\n");
    for (n, i, a, b) in [("Editor de Prueba", "Prueba.Editor", "1.0.2", "1.4.0"), ("Música Ñandú", "Prueba.Musica", "7.1", "7.2.1"), ("Programa abierto", "Falla.Siempre", "3.0", "3.1")] {
        if !done.iter().any(|d| d == i) {
            table += &format!("{n:<17}{i:<19}{a:<9}{b:<11}winget\n");
        }
    }
    (0, table)
}

fn run(args: &[&str]) -> Result<(i32, String), Trouble> {
    if sandbox::prefix().is_some() {
        return Ok(pretend(args));
    }
    const NO_WINDOW: u32 = 0x0800_0000;
    // El enlace que deja la Store; si no está, el que haya en la ruta del sistema.
    let alias = sys::folders().local.join(r"Microsoft\WindowsApps\winget.exe");
    let exe = if alias.symlink_metadata().is_ok() { alias } else { "winget.exe".into() };
    let out = Command::new(exe).args(args).creation_flags(NO_WINDOW).output().map_err(|_| Trouble::Missing)?;
    Ok((out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into()))
}

pub fn check() -> Result<Vec<Update>, Trouble> {
    let (code, text) = run(&["upgrade", "--source", "winget", "--disable-interactivity"])?;
    let list = parse(&text);
    if list.is_empty() && code != 0 && code != NOTHING { Err(explain(code)) } else { Ok(list) }
}

fn valid_id(id: &str) -> bool {
    id.starts_with(char::is_alphanumeric) && id.chars().all(|c| c.is_alphanumeric() || "._+-".contains(c))
}

/// La tabla está traducida al idioma de Windows, así que se lee por la posición de sus columnas.
fn parse(text: &str) -> Vec<Update> {
    // La animación de espera usa retornos de carro: vale lo último que quedó en cada línea.
    let lines: Vec<Vec<char>> = text.split('\n').map(|l| l.trim_end_matches('\r').rsplit('\r').next().unwrap_or_default().chars().collect()).collect();
    let rule = |l: &Vec<char>| l.len() >= 10 && l.iter().collect::<String>().trim_end().chars().all(|c| c == '-');
    let (mut list, mut at): (Vec<Update>, Vec<usize>) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        i += 1;
        if lines.get(i).is_some_and(rule) {
            at = (0..l.len()).filter(|&c| l[c] != ' ' && (c == 0 || l[c - 1] == ' ')).collect();
            if !(4..=5).contains(&at.len()) {
                at.clear();
            }
            i += 1;
            continue;
        }
        if at.is_empty() || l.len() <= at[3] || at[1..].iter().any(|&c| c < l.len() && l[c - 1] != ' ') {
            continue;
        }
        let col = |n: usize| l[at[n]..at.get(n + 1).map_or(l.len(), |e| l.len().min(*e))].iter().collect::<String>().trim().to_string();
        let u = Update { name: col(0), id: col(1), old: col(2), new: col(3) };
        // Un identificador recortado con «…» no serviría para actualizar.
        if valid_id(&u.id) && !u.new.is_empty() && !list.iter().any(|x| x.id == u.id) {
            list.push(u);
        }
    }
    list
}

/// Devuelve si hace falta reiniciar para terminar.
pub fn install(id: &str) -> Result<bool, Trouble> {
    if !valid_id(id) {
        return Err(Trouble::Said(id.into()));
    }
    let (code, _) = run(&["upgrade", "--id", id, "--exact", "--source", "winget", "--silent", "--disable-interactivity", "--accept-package-agreements"])?;
    match code {
        0 => Ok(false),
        REBOOT => Ok(true),
        c => Err(explain(c)),
    }
}

fn explain(code: i32) -> Trouble {
    let code = format!("0x{:08X}", code as u32);
    let text = run(&["error", &code, "--disable-interactivity"]).map(|r| r.1).unwrap_or_default();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    Trouble::Said(if lines.len() >= 2 { lines[lines.len() - 1].into() } else { format!("winget: {code}") })
}

// ---------- Brisa ----------

pub const PAGE: &str = "https://github.com/deverik159/brisa-rs/releases/latest";

type Version = (u32, u32, u32);
fn version(text: &str) -> Option<Version> {
    let mut n = text.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let v = (n.next()??, n.next()??, n.next()??);
    n.next().is_none().then_some(v)
}

/// La versión publicada, si es más nueva que esta. Solo pregunta: no descarga ni instala nada.
pub fn newer() -> Result<Option<String>, store::Trouble> {
    match store::fetch("https://api.github.com/repos/deverik159/brisa-rs/releases/latest", 1 << 20) {
        Ok(json) => Ok(newer_in(&String::from_utf8_lossy(&json), env!("CARGO_PKG_VERSION"))),
        // Todavía no hay ninguna publicada.
        Err(store::Trouble::Gone) => Ok(None),
        Err(e) => Err(e),
    }
}
fn newer_in(json: &str, mine: &str) -> Option<String> {
    let tag = Regex::new(r#""tag_name"\s*:\s*"v?(\d+\.\d+\.\d+)""#).ok()?.captures(json)?[1].to_string();
    (version(&tag)? > version(mine)?).then_some(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_table() {
        let text = "\r   - \r   \\ \r                                \rNombre              Id                     Versión    Disponible Origen\r\n-----------------------------------------------------------------------\r\nMúsica Ñandú        Ejemplo.Musica         1.0 (beta) 2.0        winget\r\nCortado             Ejemplo.MuyLargoQueNo… 1.0        2.0        winget\r\nGit                 Git.Git                2.44       2.45.1     winget\r\n2 actualizaciones disponibles.\r\n\r\nName Id Version Available\r\n-------------------------\r\n";
        let l = parse(text);
        assert_eq!(l.iter().map(|u| (u.name.as_str(), u.id.as_str(), u.old.as_str(), u.new.as_str())).collect::<Vec<_>>(), [("Música Ñandú", "Ejemplo.Musica", "1.0 (beta)", "2.0"), ("Git", "Git.Git", "2.44", "2.45.1")]);
        assert!(parse("No se encontró nada.").is_empty() && parse("").is_empty());
        for bad in ["", "-x", "a b", "a;b", "--all", "a\"b"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn knows_what_is_newer() {
        let json = |v: &str| format!(r#"{{"url":"x","tag_name": "v{v}","name":"y"}}"#);
        assert_eq!(newer_in(&json("0.10.0"), "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(newer_in(&json("0.3.0"), "0.3.0"), None);
        assert_eq!(newer_in("{}", "0.3.0"), None);
    }

    /// Pregunta de verdad a winget y a GitHub; no instala nada.
    #[test]
    #[ignore]
    fn real_check() {
        std::thread::scope(|t| {
            t.spawn(|| { let l = check().unwrap(); println!("{} actualizaciones: {}", l.len(), l.iter().map(|u| u.name.as_str()).collect::<Vec<_>>().join(", ")) });
            t.spawn(|| println!("Brisa: {:?}", newer()));
        });
    }
}
