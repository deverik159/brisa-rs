//! Reglas de limpieza. Todo lo que borra archivos pasa por `sweep`, y `sweep` solo acepta carpetas que
//! superan `is_safe_root`.

use crate::{sys, text::Lang};
use std::{
    fs::{self, Metadata},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const REPARSE_POINT: u32 = 0x400;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug)]
pub struct Target {
    pub root: PathBuf,
    /// Solo los archivos sueltos con este principio y final; `None` incluye todo, con subcarpetas.
    pub only: Option<(&'static str, &'static str)>,
    pub min_age: Duration,
    /// Cada elemento de primer nivel se borra entero o no se toca: si algo de dentro es reciente o está
    /// en uso, puede pertenecer a un programa abierto.
    pub whole: bool,
}

impl Target {
    fn all(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), only: None, min_age: Duration::ZERO, whole: false }
    }
    fn old(root: impl Into<PathBuf>) -> Self {
        Self { min_age: DAY, whole: true, ..Self::all(root) }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub bytes: u64,
    pub files: u64,
    pub skipped: u64,
}

impl Tally {
    fn add(&mut self, o: Tally) {
        self.bytes += o.bytes;
        self.files += o.files;
        self.skipped += o.skipped;
    }
}

fn parts(p: &Path) -> Vec<String> {
    p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect()
}

/// Última barrera: ninguna regla equivocada puede apuntar a una carpeta importante.
pub fn is_safe_root(path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return false;
    }
    let p = parts(path);
    // Unidad, raíz y al menos dos carpetas.
    if p.len() < 4 {
        return false;
    }
    let folders = sys::folders();
    // Ni una carpeta protegida ni ninguna que la contenga.
    let holds = |f: &PathBuf| parts(f).starts_with(&p);
    if folders.system.iter().chain(&folders.personal).any(holds) {
        return false;
    }
    !folders.personal.iter().any(|f| p.starts_with(&parts(f)))
}

pub fn is_link(m: &Metadata) -> bool {
    m.file_attributes() & REPARSE_POINT != 0
}

fn recent(m: &Metadata, age: Duration) -> bool {
    if age.is_zero() {
        return false;
    }
    let newest = m.modified().ok().max(m.created().ok());
    // Sin fecha, o con fecha futura, se trata como reciente.
    newest.and_then(|t| SystemTime::now().duration_since(t).ok()).is_none_or(|d| d < age)
}

fn in_use(path: &Path, m: &Metadata) -> bool {
    fs::OpenOptions::new().read(true).write(!m.permissions().readonly()).share_mode(0).open(path).is_err()
}

type Entry = (PathBuf, Metadata);

/// Reúne el contenido sin seguir nunca enlaces. Devuelve `false` si algo no se pudo leer o si aparece un
/// enlace: en modo «todo o nada» eso basta para dejar la carpeta intacta.
fn collect(dir: &Path, files: &mut Vec<Entry>, dirs: &mut Vec<Entry>) -> bool {
    let Ok(items) = fs::read_dir(dir) else { return false };
    let mut ok = true;
    for item in items {
        let Ok(item) = item else { ok = false; continue };
        let path = item.path();
        match fs::symlink_metadata(&path) {
            Ok(m) if is_link(&m) => ok = false,
            Ok(m) if m.is_dir() => {
                ok &= collect(&path, files, dirs);
                dirs.push((path, m));
            }
            Ok(m) => files.push((path, m)),
            Err(_) => ok = false,
        }
    }
    ok
}

fn take((path, m): &Entry, delete: bool, t: &mut Tally) {
    if delete {
        let mut perms = m.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)] // en Windows solo quita el atributo
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
        if fs::remove_file(path).is_err() {
            t.skipped += 1;
            return;
        }
    }
    t.bytes += m.len();
    t.files += 1;
}

/// Mide lo que se borraría y, con `delete`, lo borra.
pub fn sweep(target: &Target, delete: bool) -> Tally {
    let mut t = Tally::default();
    if !is_safe_root(&target.root) {
        return t;
    }
    match fs::symlink_metadata(&target.root) {
        Ok(m) if m.is_dir() && !is_link(&m) => {}
        _ => return t,
    }

    if target.whole {
        let Ok(items) = fs::read_dir(&target.root) else { return t };
        for path in items.flatten().map(|i| i.path()) {
            let Ok(m) = fs::symlink_metadata(&path) else { continue };
            if is_link(&m) {
                continue;
            }
            let (mut files, mut dirs) = (Vec::new(), Vec::new());
            if m.is_dir() {
                if !collect(&path, &mut files, &mut dirs) {
                    continue;
                }
                dirs.push((path, m));
            } else {
                files.push((path, m));
            }
            if files.iter().chain(&dirs).any(|(_, m)| recent(m, target.min_age)) {
                continue;
            }
            if delete && files.iter().any(|(p, m)| in_use(p, m)) {
                t.skipped += files.len() as u64;
                continue;
            }
            files.iter().for_each(|f| take(f, delete, &mut t));
            if delete {
                // `remove_dir` falla si queda algo dentro, que es justo lo que queremos.
                dirs.iter().for_each(|(p, _)| drop(fs::remove_dir(p)));
            }
        }
        return t;
    }

    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    if let Some((start, end)) = target.only {
        let Ok(items) = fs::read_dir(&target.root) else { return t };
        for path in items.flatten().map(|i| i.path()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            if let Ok(m) = fs::symlink_metadata(&path)
                && m.is_file() && !is_link(&m) && name.starts_with(start) && name.ends_with(end) {
                    files.push((path, m));
                }
        }
    } else {
        collect(&target.root, &mut files, &mut dirs);
    }
    files.iter().filter(|(_, m)| !recent(m, target.min_age)).for_each(|f| take(f, delete, &mut t));
    if delete {
        dirs.iter().for_each(|(p, _)| drop(fs::remove_dir(p)));
    }
    t
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Windows,
    Browsers,
    Apps,
    Developer,
}

impl Group {
    pub fn name(self, l: Lang) -> &'static str {
        match self {
            Group::Windows => "Windows",
            Group::Browsers => l.pick("Navegadores", "Browsers"),
            Group::Apps => l.pick("Aplicaciones", "Apps"),
            Group::Developer => l.pick("Desarrollo", "Developer"),
        }
    }
}

type Pair = (&'static str, &'static str);

#[derive(Clone, Debug)]
pub struct Category {
    pub group: Group,
    pub title: Pair,
    pub about: Pair,
    pub on: bool,
    pub admin: bool,
    /// Programa que debe estar cerrado: nombre visible y ejecutable.
    pub app: Option<Pair>,
    /// Servicio que se pausa mientras se limpia.
    pub service: Option<&'static str>,
    pub bin: bool,
    pub targets: Vec<Target>,
    pub found: Option<Tally>,
    pub blocked: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Done(Tally),
    /// El programa está abierto y no se tocó nada.
    AppOpen,
    /// Windows está usando el servicio.
    Busy,
}

impl Category {
    fn new(group: Group, title: Pair, about: Pair, on: bool, targets: Vec<Target>) -> Self {
        Self { group, title, about, on, admin: false, app: None, service: None, bin: false, targets, found: None, blocked: false }
    }
    fn admin(self) -> Self {
        Self { admin: true, ..self }
    }
    pub fn allowed(&self) -> bool {
        !self.admin || sys::is_admin()
    }
    fn exists(&self) -> bool {
        self.bin || (self.admin && !sys::is_admin()) || self.targets.iter().any(|t| t.root.is_dir())
    }
    fn app_open(&self) -> bool {
        self.app.is_some_and(|(_, exe)| sys::is_running(exe))
    }

    pub fn scan(&mut self) {
        if !self.allowed() {
            return;
        }
        let mut t = Tally::default();
        if self.bin {
            (t.bytes, t.files) = sys::recycle_bin();
        } else {
            self.targets.iter().for_each(|x| t.add(sweep(x, false)));
        }
        self.found = Some(t);
        self.blocked = self.app_open();
    }

    pub fn clean(&self) -> Outcome {
        let mut t = Tally::default();
        if !self.allowed() {
            return Outcome::Done(t);
        }
        if self.bin {
            let (bytes, files) = sys::recycle_bin();
            if files > 0 && sys::empty_recycle_bin() {
                t = Tally { bytes, files, skipped: 0 };
            }
            return Outcome::Done(t);
        }
        if self.app_open() {
            return Outcome::AppOpen;
        }
        let _paused = match self.service.map(sys::PausedService::new) {
            Some(Err(_)) => return Outcome::Busy,
            other => other,
        };
        self.targets.iter().for_each(|x| t.add(sweep(x, true)));
        Outcome::Done(t)
    }
}

const WEB: Pair = (
    "Copias temporales de páginas. Conserva contraseñas, historial y sesiones.",
    "Temporary copies of pages. Keeps passwords, history and sessions.",
);
const CACHE: Pair = ("Caché interna. Se vuelve a crear al abrir la aplicación.", "Internal cache. It is rebuilt when you open the app.");

fn chromium(name: &'static str, exe: &'static str, data: PathBuf) -> Category {
    let mut targets = Vec::new();
    let mut profiles = vec![data.clone()];
    if let Ok(items) = fs::read_dir(&data) {
        profiles.extend(items.flatten().map(|i| i.path()).filter(|p| p.join("Preferences").is_file()));
    }
    for p in profiles {
        for s in ["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache"] {
            targets.push(Target::all(p.join(s)));
        }
    }
    for s in ["ShaderCache", "GrShaderCache", "GraphiteDawnCache"] {
        targets.push(Target::all(data.join(s)));
    }
    Category { app: Some((name, exe)), ..Category::new(Group::Browsers, (name, name), WEB, true, targets) }
}

fn firefox(local: &Path) -> Category {
    let mut targets = Vec::new();
    if let Ok(items) = fs::read_dir(local.join(r"Mozilla\Firefox\Profiles")) {
        for p in items.flatten().map(|i| i.path()) {
            targets.extend(["cache2", "startupCache"].map(|s| Target::all(p.join(s))));
        }
    }
    Category { app: Some(("Firefox", "firefox.exe")), ..Category::new(Group::Browsers, ("Firefox", "Firefox"), WEB, true, targets) }
}

fn electron(name: &'static str, exe: &'static str, root: PathBuf, extra: &[&str]) -> Category {
    let targets = ["Cache", "Code Cache", "GPUCache"].iter().chain(extra).map(|s| Target::all(root.join(s))).collect();
    Category { app: Some((name, exe)), ..Category::new(Group::Apps, (name, name), CACHE, true, targets) }
}

/// Lo que se puede limpiar en este equipo.
pub fn catalogue() -> Vec<Category> {
    use Group::*;
    let f = sys::folders();
    let (l, r, w, p) = (&f.local, &f.roaming, &f.windows, &f.program_data);
    let all = |root: &Path, subs: &[&str]| subs.iter().map(|s| Target::all(root.join(s))).collect::<Vec<_>>();
    let thumbs = Target { only: Some(("thumbcache_", ".db")), ..Target::all(l.join(r"Microsoft\Windows\Explorer")) };

    let list = vec![
        Category::new(Windows, ("Archivos temporales", "Temporary files"),
            ("Restos de instaladores y programas con más de un día. Lo que está en uso no se toca.", "Leftovers from installers and apps, over a day old. Anything in use is left alone."),
            true, vec![Target::old(l.join("Temp"))]),
        Category::new(Windows, ("Caché de gráficos", "Graphics cache"),
            ("Sombreadores de DirectX y de tu tarjeta gráfica. Los juegos pueden tardar más la primera vez.", "DirectX and graphics card shaders. Games may take longer to load the first time."),
            true, all(l, &["D3DSCache", r"NVIDIA\DXCache", r"NVIDIA\GLCache", r"AMD\DxCache", r"AMD\GLCache"])),
        Category::new(Windows, ("Informes de error", "Error reports"),
            ("Volcados de memoria de programas que se cerraron de golpe.", "Memory dumps from apps that crashed."),
            true, all(l, &["CrashDumps", r"Microsoft\Windows\WER\ReportArchive", r"Microsoft\Windows\WER\ReportQueue"])),
        Category::new(Windows, ("Miniaturas", "Thumbnails"),
            ("Vistas previas de fotos y videos. Windows las genera de nuevo al abrir carpetas.", "Photo and video previews. Windows makes them again when you open a folder."),
            false, vec![thumbs]),
        Category { bin: true, ..Category::new(Windows, ("Papelera de reciclaje", "Recycle Bin"),
            ("Vacía la papelera de todas las unidades. Revísala antes: no se puede recuperar.", "Empties the bin on every drive. Check it first: this can't be undone."),
            false, vec![]) },
        Category::new(Windows, ("Temporales del sistema", "System temporary files"),
            ("Archivos que dejaron los servicios de Windows hace más de un día.", "Files Windows services left behind over a day ago."),
            true, vec![Target::old(w.join("Temp"))]).admin(),
        Category { service: Some("wuauserv"), ..Category::new(Windows, ("Descargas de Windows Update", "Windows Update downloads"),
            ("Instaladores ya descargados. Las actualizaciones siguen funcionando.", "Installers already downloaded. Updates keep working."),
            true, vec![Target::all(w.join(r"SoftwareDistribution\Download"))]).admin() },
        Category::new(Windows, ("Optimización de entrega", "Delivery Optimization"),
            ("Copias de actualizaciones que tu equipo guarda para compartir con otros.", "Update copies your PC keeps to share with others."),
            true, vec![Target::all(w.join(r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache"))]).admin(),
        Category::new(Windows, ("Errores del sistema", "System errors"),
            ("Informes y volcados de pantallazos azules. Consérvalos si investigas una falla.", "Blue screen reports and dumps. Keep them if you are looking into a crash."),
            false, [all(p, &[r"Microsoft\Windows\WER\ReportArchive", r"Microsoft\Windows\WER\ReportQueue"]), all(w, &["Minidump", "LiveKernelReports"])].concat()).admin(),
        chromium("Google Chrome", "chrome.exe", l.join(r"Google\Chrome\User Data")),
        chromium("Microsoft Edge", "msedge.exe", l.join(r"Microsoft\Edge\User Data")),
        chromium("Brave", "brave.exe", l.join(r"BraveSoftware\Brave-Browser\User Data")),
        chromium("Vivaldi", "vivaldi.exe", l.join(r"Vivaldi\User Data")),
        chromium("Opera", "opera.exe", l.join(r"Opera Software\Opera Stable")),
        firefox(l),
        electron("Discord", "Discord.exe", r.join("discord"), &[]),
        electron("Slack", "slack.exe", r.join("Slack"), &[]),
        electron("Visual Studio Code", "Code.exe", r.join("Code"), &["CachedData", "CachedExtensionVSIXs"]),
        electron("Microsoft Teams", "ms-teams.exe", l.join(r"Packages\MSTeams_8wekyb3d8bbwe\LocalCache\Microsoft\MSTeams\EBWebView\WV2Profile_tfw"), &[]),
        Category::new(Developer, ("npm", "npm"), ("Paquetes descargados. npm los baja otra vez cuando hagan falta.", "Downloaded packages. npm fetches them again when needed."), false, all(l, &[r"npm-cache\_cacache"])),
        Category::new(Developer, ("pip", "pip"), ("Paquetes de Python descargados.", "Downloaded Python packages."), false, all(l, &[r"pip\cache"])),
        Category::new(Developer, ("Yarn", "Yarn"), ("Paquetes descargados.", "Downloaded packages."), false, all(l, &[r"Yarn\Cache"])),
        Category::new(Developer, ("NuGet", "NuGet"), ("Respuestas del catálogo. No borra los paquetes instalados.", "Catalogue responses. Installed packages stay."), false, all(l, &[r"NuGet\v3-cache"])),
    ];
    list.into_iter().filter(Category::exists).collect()
}

/// Una regla que solo mira la carpeta indicada.
#[cfg(feature = "shots")]
pub fn sample(dir: PathBuf) -> Category {
    Category::new(Group::Windows, ("Prueba", "Test"), ("", ""), true, vec![Target::all(dir)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    struct Box_(PathBuf);
    impl Box_ {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("brisa-prueba-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn file(&self, rel: &str, days_old: u64) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"12345").unwrap();
            age(&p, days_old);
            p
        }
    }
    impl Drop for Box_ {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn age(p: &Path, days: u64) {
        use std::os::windows::fs::FileTimesExt;
        let t = SystemTime::now() - DAY * days as u32;
        // FILE_FLAG_BACKUP_SEMANTICS permite abrir también carpetas.
        let f = fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(p).unwrap();
        f.set_times(fs::FileTimes::new().set_modified(t).set_created(t)).unwrap();
    }

    #[test]
    fn rejects_important_folders() {
        let f = sys::folders();
        let mut bad = vec![PathBuf::from(r"C:\"), PathBuf::from(r"C:\Users"), PathBuf::from("Temp"), PathBuf::from(r"C:\Windows\Temp\..\System32"), PathBuf::new()];
        bad.extend(f.system.iter().cloned());
        bad.extend(f.personal.iter().cloned());
        bad.extend(f.personal.iter().map(|p| p.join("algo")));
        bad.push(PathBuf::from(f.windows.to_string_lossy().to_uppercase()));
        for p in bad {
            assert!(!is_safe_root(&p), "aceptó {}", p.display());
        }
        assert!(is_safe_root(&f.local.join("Temp")) && is_safe_root(&f.windows.join("Temp")));
    }

    #[test]
    fn every_rule_is_safe_and_scanning_deletes_nothing() {
        for c in catalogue() {
            for t in &c.targets {
                assert!(is_safe_root(&t.root), "{}", t.root.display());
            }
        }
        let b = Box_::new("medir");
        let f = b.file("a/b.txt", 3);
        assert_eq!(sweep(&Target::all(&b.0), false), Tally { bytes: 5, files: 1, skipped: 0 });
        assert!(f.exists());
    }

    #[test]
    fn whole_entries_are_all_or_nothing() {
        let b = Box_::new("entero");
        let old = b.file("viejo/x/1.tmp", 3);
        let (mixed_old, mixed_new) = (b.file("mezcla/1.tmp", 3), b.file("mezcla/2.tmp", 0));
        let open = b.file("abierto/1.tmp", 3);
        let sibling = b.file("abierto/2.tmp", 3);
        for d in ["viejo/x", "viejo", "abierto", "mezcla"] {
            age(&b.0.join(d), 3);
        }
        let held = File::open(&open).unwrap();
        let t = sweep(&Target::old(&b.0), true);
        drop(held);
        assert!(!old.exists() && !b.0.join("viejo").exists(), "borra lo viejo");
        assert!(mixed_old.exists() && mixed_new.exists(), "algo reciente protege toda la carpeta");
        assert!(open.exists() && sibling.exists(), "algo en uso protege toda la carpeta");
        assert_eq!(t, Tally { bytes: 5, files: 1, skipped: 2 });
    }

    #[test]
    fn never_follows_links() {
        let (b, outside) = (Box_::new("enlace"), Box_::new("fuera"));
        let precious = outside.file("importante.txt", 9);
        b.file("sub/basura.tmp", 9);
        let link = b.0.join("sub").join("enlace");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&outside.0).output().unwrap();
        assert!(made.status.success());
        sweep(&Target::all(&b.0), true);
        age(&b.0.join("sub"), 9);
        sweep(&Target::old(&b.0), true);
        assert!(precious.exists() && link.exists());
        // Tampoco si la propia raíz es un enlace.
        sweep(&Target::all(&link), true);
        assert!(precious.exists());
        fs::remove_dir(&link).unwrap();
    }

    #[test]
    fn pattern_and_readonly() {
        let b = Box_::new("patron");
        let (thumb, other, deep) = (b.file("thumbcache_96.db", 0), b.file("iconcache_96.db", 0), b.file("sub/thumbcache_1.db", 0));
        let mut p = fs::metadata(&thumb).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&thumb, p).unwrap();
        let t = sweep(&Target { only: Some(("thumbcache_", ".db")), ..Target::all(&b.0) }, true);
        assert!(!thumb.exists() && other.exists() && deep.exists());
        assert_eq!(t.files, 1);
    }
}
