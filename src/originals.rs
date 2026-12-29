//! Los valores que había antes de que Brisa cambiara algo, y el registro de Windows con esa copia siempre por delante.

use std::{collections::BTreeMap, fs, io, path::{Path, PathBuf}};
use windows::{Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND}, core::{Error, Result}};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type, USERS};

const VIEW_64: u32 = 0x0100;

// ---------- Copia de los originales ----------

/// Un archivo de texto con una línea por ajuste cambiado. Se guarda antes de tocar nada.
pub struct Originals {
    file: PathBuf,
    data: BTreeMap<String, String>,
}

fn escape(s: &str) -> String {
    s.replace('%', "%25").replace('\t', "%09").replace('\n', "%0A").replace('\r', "%0D")
}
fn unescape(s: &str) -> String {
    s.replace("%0D", "\r").replace("%0A", "\n").replace("%09", "\t").replace("%25", "%")
}

impl Originals {
    pub fn open(home: &Path, page: &str) -> Self {
        let file = home.join(format!("originals-{page}.txt"));
        let text = fs::read_to_string(&file).unwrap_or_default();
        Self { data: text.lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| (unescape(k), unescape(v))).collect(), file }
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.data.get(key).map(String::as_str)
    }
    pub fn has(&self, key: &str) -> bool {
        self.data.contains_key(key)
    }
    pub fn keys(&self, prefix: &str) -> Vec<String> {
        self.data.keys().filter(|k| k.starts_with(prefix)).cloned().collect()
    }
    /// Solo la primera vez: lo que se guarda es lo que había antes de Brisa.
    pub fn keep(&mut self, key: &str, value: impl FnOnce() -> Result<String>) -> Result<()> {
        if !self.has(key) {
            self.set(key, value()?)?;
        }
        Ok(())
    }
    pub fn set(&mut self, key: &str, value: String) -> Result<()> {
        self.data.insert(key.into(), value);
        self.flush()
    }
    pub fn forget(&mut self, key: &str) -> Result<()> {
        if self.data.remove(key).is_some() { self.flush() } else { Ok(()) }
    }
    fn flush(&self) -> Result<()> {
        let text: String = self.data.iter().map(|(k, v)| format!("{}\t{}\n", escape(k), escape(v))).collect();
        write_whole(&self.file, text.as_bytes())
    }
}

/// Escribe en un archivo aparte y lo cambia de golpe: nunca queda a medias.
pub fn write_whole(file: &Path, data: &[u8]) -> Result<()> {
    let write = || -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut name = file.as_os_str().to_owned();
        name.push(".tmp");
        fs::write(&name, data)?;
        fs::rename(&name, file)
    };
    Ok(write()?)
}

// ---------- Registro ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    User,
    Machine,
}

/// Las pruebas escriben en una rama inventada, nunca en los ajustes de verdad.
#[cfg(any(test, feature = "shots"))]
pub mod sandbox {
    use std::cell::RefCell;
    use std::sync::OnceLock;
    pub static ALL: OnceLock<String> = OnceLock::new();
    thread_local! { static MINE: RefCell<Option<String>> = const { RefCell::new(None) } }
    pub fn prefix() -> Option<String> {
        MINE.with(|m| m.borrow().clone()).or_else(|| ALL.get().cloned())
    }
    /// Mientras viva, este hilo usa la rama inventada; al terminar la borra.
    pub struct Branch(pub String);
    impl Branch {
        #[cfg(test)]
        pub fn new(what: &str) -> Self {
            let s = format!(r"Software\BrisaPrueba\{what}-{}", std::process::id());
            MINE.with(|m| *m.borrow_mut() = Some(s.clone()));
            Self(s)
        }
        #[cfg(feature = "shots")]
        pub fn for_all() -> Self {
            let s = format!(r"Software\BrisaPrueba\recorrido-{}", std::process::id());
            Self(ALL.get_or_init(|| s).clone())
        }
    }
    impl Drop for Branch {
        fn drop(&mut self) {
            let _ = windows_registry::CURRENT_USER.remove_tree(&self.0);
            // Solo si ya no la usa otra prueba.
            let parent = r"Software\BrisaPrueba";
            if windows_registry::CURRENT_USER.open(parent).is_ok_and(|k| k.keys().is_ok_and(|mut k| k.next().is_none())) {
                let _ = windows_registry::CURRENT_USER.remove_tree(parent);
            }
        }
    }
}
#[cfg(not(any(test, feature = "shots")))]
pub mod sandbox {
    pub fn prefix() -> Option<String> {
        None
    }
}

/// La cuenta cuyos ajustes se cambian, si no es la del propio proceso.
static ACCOUNT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub fn act_for(sid: &str) {
    let _ = ACCOUNT.set(sid.to_string());
}

/// Un valor concreto del registro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub hive: Hive,
    pub path: String,
    pub name: String,
}

pub fn spot(hive: Hive, path: impl Into<String>, name: &str) -> Spot {
    Spot { hive, path: path.into(), name: name.into() }
}

fn missing(e: &Error) -> bool {
    e.code() == ERROR_FILE_NOT_FOUND.to_hresult() || e.code() == ERROR_PATH_NOT_FOUND.to_hresult()
}

fn number(t: Type) -> u32 {
    match t {
        Type::String => 1,
        Type::ExpandString => 2,
        Type::Bytes => 3,
        Type::U32 => 4,
        Type::MultiString => 7,
        Type::U64 => 11,
        Type::Other(n) => n,
    }
}
fn kind(n: u32) -> Type {
    match n {
        1 => Type::String,
        2 => Type::ExpandString,
        3 => Type::Bytes,
        4 => Type::U32,
        7 => Type::MultiString,
        11 => Type::U64,
        n => Type::Other(n),
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 == 1 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect()
}

pub const ABSENT: &str = "absent";

impl Spot {
    fn place(&self) -> (&'static Key, String) {
        if let Some(p) = sandbox::prefix() {
            return (CURRENT_USER, format!(r"{p}\{}{}", if self.hive == Hive::Machine { r"Equipo\" } else { "" }, self.path));
        }
        match (self.hive, ACCOUNT.get()) {
            (Hive::Machine, _) => (LOCAL_MACHINE, self.path.clone()),
            (Hive::User, None) => (CURRENT_USER, self.path.clone()),
            (Hive::User, Some(sid)) => (USERS, format!(r"{sid}\{}", self.path)),
        }
    }
    fn write(&self) -> Result<Key> {
        // Una prueba sin rama inventada no puede cambiar nada.
        #[cfg(test)]
        assert!(sandbox::prefix().is_some(), "prueba sin rama propia");
        let (base, path) = self.place();
        base.options().read().write().access(VIEW_64).create().open(path)
    }
    fn read<T>(&self, get: impl FnOnce(&Key, &str) -> Result<T>) -> Result<Option<T>> {
        let (base, path) = self.place();
        match base.options().read().access(VIEW_64).open(path).and_then(|k| get(&k, &self.name)) {
            Ok(v) => Ok(Some(v)),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub fn number(&self) -> Result<Option<u32>> {
        // Un valor de otro tipo cuenta como distinto, no como error.
        self.read(|k, n| k.get_value(n)).map(|v| v.filter(|v| v.ty() == Type::U32).and_then(|v| v.as_ref().try_into().ok().map(u32::from_le_bytes)))
    }
    #[cfg(test)]
    pub fn text(&self) -> Option<String> {
        self.read(|k, n| k.get_string(n)).ok().flatten()
    }
    pub fn set_number(&self, v: u32) -> Result<()> {
        self.write()?.set_u32(&self.name, v)
    }
    /// Como texto que admite variables, igual que lo guarda Windows en cursores e iconos.
    pub fn set_path(&self, v: &str) -> Result<()> {
        self.write()?.set_expand_string(&self.name, v)
    }
    pub fn set_text(&self, v: &str) -> Result<()> {
        self.write()?.set_string(&self.name, v)
    }
    /// Lo que hay ahora, con su tipo exacto.
    pub fn capture(&self) -> Result<String> {
        Ok(self.read(|k, n| k.get_value(n))?.map_or(ABSENT.into(), |v| format!("{}:{}", number(v.ty()), hex(&v))))
    }
    pub fn restore(&self, saved: &str) -> Result<()> {
        if let Some((t, bytes)) = saved.split_once(':')
            && let (Ok(t), Some(bytes)) = (t.parse(), unhex(bytes)) {
                return self.write()?.set_bytes(&self.name, kind(t), &bytes);
            }
        if self.read(|k, n| k.get_value(n))?.is_some() {
            self.write()?.remove_value(&self.name)?;
        }
        self.drop_empty_icon()
    }
    /// Una clave `DefaultIcon` vacía no es lo mismo que ninguna: Windows enseña una hoja en blanco.
    fn drop_empty_icon(&self) -> Result<()> {
        let (base, path) = self.place();
        let Some(owner) = path.strip_suffix(r"\DefaultIcon") else { return Ok(()) };
        for path in [path.as_str(), owner] {
            let empty = match base.options().read().access(VIEW_64).open(path) {
                Ok(k) => k.values()?.next().is_none() && k.keys()?.next().is_none(),
                Err(e) if missing(&e) => continue,
                Err(e) => return Err(e),
            };
            if !empty {
                break;
            }
            base.remove_tree(path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn originals_survive() {
        let home = std::env::temp_dir().join(format!("brisa-originales-{}", std::process::id()));
        let mut o = Originals::open(&home, "x");
        o.keep("a\tb|50%", || Ok("uno\ndos%0A".into())).unwrap();
        o.keep("a\tb|50%", || panic!("ya estaba guardado")).unwrap();
        o.set("a|2", "x".into()).unwrap();
        let mut o = Originals::open(&home, "x");
        assert_eq!(o.get("a\tb|50%"), Some("uno\ndos%0A"));
        assert_eq!(o.keys("a|"), ["a|2"]);
        o.forget("a|2").unwrap();
        assert!(!Originals::open(&home, "x").has("a|2"));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn registry_comes_back_exactly() {
        let _b = sandbox::Branch::new("registro");
        let s = |n| spot(Hive::Machine, r"Una\Clave", n);
        assert_eq!(s("nada").capture().unwrap(), ABSENT);
        s("nada").restore(ABSENT).unwrap();
        s("texto").set_text("hola").unwrap();
        s("ruta").set_path(r"%SystemRoot%\x").unwrap();
        s("numero").set_number(7).unwrap();
        s("bytes").write().unwrap().set_bytes("bytes", Type::Bytes, &[1, 2, 255]).unwrap();
        for n in ["texto", "ruta", "numero", "bytes", "nada"] {
            let old = s(n).capture().unwrap();
            s(n).set_number(99).unwrap();
            assert_eq!(s(n).number().unwrap(), Some(99));
            s(n).restore(&old).unwrap();
            assert_eq!(s(n).capture().unwrap(), old, "{n}");
        }
        // El icono de un disco: al quitarlo no queda una clave vacía, pero lo de los demás no se toca.
        let icon = |d: &str| spot(Hive::Machine, format!(r"Discos\{d}\DefaultIcon"), "");
        let there = |path: &str| CURRENT_USER.open(format!(r"{}\Equipo\{path}", sandbox::prefix().unwrap())).is_ok();
        icon("C").set_text("x").unwrap();
        icon("D").set_text("x").unwrap();
        spot(Hive::Machine, r"Discos\D\DefaultLabel", "").set_text("Juegos").unwrap();
        icon("C").restore(ABSENT).unwrap();
        icon("D").restore(ABSENT).unwrap();
        icon("E").restore(ABSENT).unwrap();
        assert!(!there(r"Discos\C") && !there(r"Discos\D\DefaultIcon") && there(r"Discos\D\DefaultLabel"));
        // También si la clave ya estaba vacía.
        icon("C").set_text("x").unwrap();
        icon("C").write().unwrap().remove_value("").unwrap();
        icon("C").restore(ABSENT).unwrap();
        assert!(!there(r"Discos\C"));
        assert_eq!(s("texto").number().unwrap(), None);
        assert_eq!(s("texto").text().as_deref(), Some("hola"));
        assert_eq!(unhex("0g"), None);
        assert_eq!(unhex("ñ"), None);
    }
}
