//! Qué programas tienen abiertos unos archivos. Lo pregunta al Administrador de reinicio de Windows, el mismo que usan
//! los instaladores; solo consulta, nunca cierra nada.

use crate::sys;
use std::{fs, path::Path};
use windows::{
    Win32::{Foundation::ERROR_MORE_DATA, System::RestartManager::*},
    core::{HSTRING, PCWSTR, PWSTR},
};

/// Archivos que se consultan como mucho; medir un juego entero tardaría demasiado.
const LIMIT: usize = 4000;

/// Los nombres, sin repetir, de quienes usan algo de estas rutas: «OBS Studio (obs64.exe)».
pub fn of(paths: &[String]) -> Vec<String> {
    let _com = sys::Com::new();
    let mut files = Vec::new();
    paths.iter().for_each(|p| collect(Path::new(p), &mut files));
    // Primero los programas y sus piezas, que son lo que más se queda abierto.
    let code = |f: &str| [".exe", ".dll", ".ocx", ".sys", ".ax"].iter().any(|e| f.to_lowercase().ends_with(e));
    files.sort_by_key(|f| !code(f));
    files.truncate(LIMIT);
    let mut names: Vec<String> = Vec::new();
    for (id, app, service) in files.chunks(500).flat_map(ask) {
        if id == std::process::id() {
            continue;
        }
        let path = sys::process_file(id).unwrap_or_default();
        let exe = path.rsplit('\\').next().unwrap_or_default();
        let described = sys::file_details(&path).0;
        let app = if app.is_empty() || app.eq_ignore_ascii_case(exe) && !described.is_empty() { described } else { app };
        let name = match (service.is_empty(), exe.is_empty() || app.eq_ignore_ascii_case(exe)) {
            (false, _) => format!("{} ({service})", if app.is_empty() { &service } else { &app }),
            (true, true) => if app.is_empty() { exe.to_string() } else { app },
            (true, false) => if app.is_empty() { exe.to_string() } else { format!("{app} ({exe})") },
        };
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn collect(path: &Path, out: &mut Vec<String>) {
    let Ok(m) = fs::symlink_metadata(path) else { return };
    if out.len() >= LIMIT * 10 || crate::clean::is_link(&m) {
        return;
    }
    if m.is_dir() {
        fs::read_dir(path).into_iter().flatten().flatten().for_each(|e| collect(&e.path(), out));
    } else {
        out.push(path.to_string_lossy().into_owned());
    }
}

/// Número de proceso, nombre y servicio.
fn ask(files: &[String]) -> Vec<(u32, String, String)> {
    let wide: Vec<HSTRING> = files.iter().map(HSTRING::from).collect();
    let list: Vec<PCWSTR> = wide.iter().map(|f| PCWSTR(f.as_ptr())).collect();
    let text = |s: &[u16]| String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]);
    let mut found = Vec::new();
    unsafe {
        let (mut session, mut key) = (0, [0u16; 64]);
        if RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).is_err() {
            return found;
        }
        if RmRegisterResources(session, Some(&list), None, None).is_ok() {
            let mut room = 16;
            // Entre una pregunta y la siguiente puede aparecer otro más.
            for _ in 0..5 {
                let (mut needed, mut n, mut why) = (0, room, 0);
                let mut info = vec![RM_PROCESS_INFO::default(); room as usize];
                let r = RmGetList(session, &mut needed, &mut n, Some(info.as_mut_ptr()), &mut why);
                if r == ERROR_MORE_DATA {
                    room = needed + 8;
                    continue;
                }
                if r.is_ok() {
                    found = info[..n as usize].iter().map(|i| (i.Process.dwProcessId, text(&i.strAppName), text(&i.strServiceShortName))).collect();
                }
                break;
            }
        }
        let _ = RmEndSession(session);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, process::{Command, Stdio}};

    #[test]
    fn names_who_has_a_file_open() {
        let dir = std::env::temp_dir().join(format!("brisa-ocupado-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        let (file, all) = (dir.join("sub").join("registro.log"), [dir.to_string_lossy().into_owned()]);
        fs::write(dir.join("libre.txt"), "x").unwrap();
        assert!(of(&all).is_empty());
        // Otro proceso lo deja abierto hasta que se le cierra la entrada.
        let mut other = Command::new("cmd").args(["/d", "/c", "sort"]).stdin(Stdio::piped()).stdout(fs::File::create(&file).unwrap()).spawn().unwrap();
        let _ = other.stdin.as_mut().unwrap().write_all(b"a\r\n");
        std::thread::sleep(std::time::Duration::from_millis(700));
        let names = of(&all);
        drop(other.stdin.take());
        other.wait().unwrap();
        assert!(names.iter().any(|n| n.contains("cmd.exe") || n.contains("sort.exe")), "{names:?}");
        assert!(of(&all).is_empty(), "al cerrarse deja de salir");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// `BRISA_MIRA=C:\carpeta cargo test holders::tests::real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real() {
        let path = std::env::var("BRISA_MIRA").unwrap_or_default();
        let t = std::time::Instant::now();
        println!("{path}: {:?} en {} ms", of(std::slice::from_ref(&path)), t.elapsed().as_millis());
    }
}
