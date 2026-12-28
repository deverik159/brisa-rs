//! Lo que un programa deja al desinstalarse: buscarlo, revisarlo archivo por archivo y mandarlo a la papelera.

use crate::{
    clean, holders,
    programs::{self, Program, Source},
    sys,
    text::fold,
    traces::{self, Trace},
};
use regex_lite::Regex;
use std::{
    collections::HashSet,
    fs,
    io::Write,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::LazyLock,
};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::Shell::{FO_DELETE, SHFILEOPSTRUCTW, SHFileOperationW},
    },
    core::{PCWSTR, Result, w},
};

macro_rules! re {
    ($s:expr) => {{
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).expect("expresión válida"));
        &*R
    }};
}

// ---------- Árbol ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Off,
    On,
    Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Program,
    Data,
    Shortcut,
    Task,
    Service,
    Entry,
}

impl Reason {
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Reason::Program => ("Carpeta del programa", "Program folder"),
            Reason::Data => ("Datos y configuración", "Data and settings"),
            Reason::Shortcut => ("Acceso directo roto", "Broken shortcut"),
            Reason::Task => ("Tarea programada que abre algo que ya no existe", "Scheduled task that opens something that is gone"),
            Reason::Service => ("Servicio de Windows cuyo programa ya no existe", "Windows service whose program is gone"),
            Reason::Entry => ("Registro de un programa que ya no está", "Registry entry of a program that is gone"),
        }
    }
}

/// Un archivo o una carpeta. Lo de dentro se lee al desplegarla.
#[derive(Clone, Debug)]
pub struct Node {
    pub path: String,
    pub size: u64,
    pub folder: bool,
    pub can_open: bool,
    pub open: bool,
    pub children: Option<Vec<Node>>,
    /// Solo en los elementos de primer nivel.
    pub reason: Option<Reason>,
    pub in_use: bool,
    /// Los programas que lo tienen abierto.
    pub users: Vec<String>,
    /// Una tarea, un servicio o un registro: `path` es su identificador.
    pub trace: Option<Trace>,
    on: bool,
}

impl Node {
    fn new(path: &Path, on: bool) -> Option<Node> {
        let m = fs::symlink_metadata(path).ok()?;
        let link = clean::is_link(&m);
        // Un enlace no se despliega ni se mide: lo que hay detrás no pertenece al programa.
        Some(Node {
            path: path.to_string_lossy().into_owned(),
            size: if link { 0 } else if m.is_dir() { measure(path) } else { m.len() },
            folder: m.is_dir(),
            can_open: m.is_dir() && !link && fs::read_dir(path).is_ok_and(|mut d| d.next().is_some()),
            open: false,
            children: None,
            reason: None,
            in_use: false,
            users: vec![],
            trace: None,
            on,
        })
    }

    /// Siempre llega sin marcar.
    fn of(t: &Trace) -> Node {
        Node { path: t.id.clone(), size: 0, folder: false, can_open: false, open: false, children: None, reason: Some(t.reason), in_use: false, users: vec![], trace: Some(t.clone()), on: false }
    }

    pub fn name(&self) -> &str {
        if let Some(t) = &self.trace { &t.name } else if self.reason.is_some() { &self.path } else { leaf(&self.path) }
    }

    /// Lo que hay dentro de una carpeta: primero las carpetas, por orden alfabético.
    pub fn read(path: &str) -> Vec<Node> {
        let mut list: Vec<Node> = fs::read_dir(path).into_iter().flatten().flatten().filter_map(|e| Node::new(&e.path(), false)).collect();
        list.sort_by_cached_key(|n| (!n.folder, fold(n.name())));
        list
    }

    /// Lo recién leído hereda la casilla de su carpeta.
    pub fn fill(&mut self, mut children: Vec<Node>) {
        let on = self.on;
        children.iter_mut().for_each(|c| c.set(on));
        self.children = Some(children);
    }

    pub fn check(&self) -> Check {
        match self.children.as_deref() {
            None | Some([]) => if self.on { Check::On } else { Check::Off },
            Some(c) if c.iter().all(|c| c.check() == Check::On) => Check::On,
            Some(c) if c.iter().all(|c| c.check() == Check::Off) => Check::Off,
            _ => Check::Part,
        }
    }

    pub fn set(&mut self, on: bool) {
        self.on = on;
        self.children.iter_mut().flatten().for_each(|c| c.set(on));
    }

    /// Lo marcado: la carpeta completa solo si todo su contenido lo está.
    pub fn chosen<'a>(&'a self, out: &mut Vec<&'a Node>) {
        match self.check() {
            Check::On => out.push(self),
            Check::Off => {}
            Check::Part => self.children.iter().flatten().for_each(|c| c.chosen(out)),
        }
    }

    pub fn at<'a>(list: &'a mut [Node], path: &str) -> Option<&'a mut Node> {
        for n in list {
            if n.path == path {
                return Some(n);
            }
            if inside(path, &n.path) {
                return Node::at(n.children.as_deref_mut()?, path);
            }
        }
        None
    }
}

/// Lo que ocupa la carpeta de un programa, si es solo suya.
pub fn own_size(p: &Program, all: &[Program]) -> u64 {
    let dir = full(&p.dir);
    let shared = all.iter().any(|o| o.id != p.id && inside(&full(&o.dir), &dir));
    if shared || p.source != Source::Store && !is_safe(&dir) { 0 } else { measure(Path::new(&dir)) }
}

fn measure(dir: &Path) -> u64 {
    let mut total = 0;
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if let Ok(m) = e.metadata()
            && !clean::is_link(&m)
        {
            total += if m.is_dir() { measure(&e.path()) } else { m.len() };
        }
    }
    total
}

// ---------- Nombres ----------

const GENERIC: [&str; 66] = [
    "microsoft", "windows", "program", "programs", "programfiles", "commonfiles", "packages", "packagecache", "temp", "cache", "data",
    "setup", "install", "installer", "uninstall", "uninstaller", "unins000", "update", "updater", "launcher", "client", "server", "service",
    "application", "applications", "main", "start", "helper", "tools", "driver", "drivers", "game", "games", "common", "system", "users",
    "public", "default", "local", "roaming", "desktop", "documents", "downloads", "msiexec", "rundll32", "steam", "steamapps", "icon", "logo",
    "library", "resources", "config", "settings", "startmenu", "history", "crashdumps", "comms", "publishers", "connecteddevicesplatform",
    "bin", "lib", "app", "apps", "plugins", "locales", "assets",
];

/// «7-Zip 24.08 (x64)» y «7zip» son el mismo nombre.
fn norm(s: &str) -> String {
    let s = fold(s);
    let s = re!(r"\([^)]*\)").replace_all(&s, " ");
    let s = re!(r"\bv?\d+(\.\d+)+\S*|\b(x64|x86|64-?bits?|32-?bits?|version)\b").replace_all(&s, " ");
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn company(s: &str) -> String {
    norm(&re!(r"(?i)\b(inc|llc|ltd|limited|corp|corporation|company|co|gmbh|s\.?a|s\.?l|b\.?v|pbc|technologies|software|foundation|team|staff|the)\b\.?").replace_all(s, " "))
}

/// La carpeta de un fabricante suele llevar solo su marca: «ASUS» es de «ASUSTeK Computer Inc.».
fn is_maker(folder: &str, maker: &str) -> bool {
    let n = folder.chars().count();
    n >= 3 && folder == maker || n >= 4 && maker.starts_with(folder) && !GENERIC.contains(&folder)
}

fn names(p: &Program) -> HashSet<String> {
    let (name, maker) = (norm(&p.name), company(&p.publisher));
    let mut set = HashSet::new();
    if maker.chars().count() >= 3
        && let Some(rest) = name.strip_prefix(&maker)
    {
        set.insert(rest.to_string());
    }
    set.insert(name);
    set.extend(install_folders(p).iter().map(|d| norm(leaf(d))));
    if let Some(stem) = leaf(&p.icon).to_lowercase().strip_suffix(".exe") {
        set.insert(norm(stem));
    }
    set.retain(|n| n.chars().count() >= 4 && !GENERIC.contains(&n.as_str()) && !["unins", "setup"].iter().any(|s| n.starts_with(s)));
    set
}

// ---------- Rutas ----------

fn leaf(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// Ruta completa y sin nombres cortos (`PROGRA~1`), o vacía si no lo es.
pub fn full(p: &str) -> String {
    let p = sys::expand(p);
    let p = p.trim_matches(['"', ' ']);
    if !Path::new(p).is_absolute() {
        return String::new();
    }
    let Ok(p) = std::path::absolute(p) else { return String::new() };
    sys::long_path(&p.to_string_lossy()).trim_end_matches('\\').to_string()
}

pub fn inside(path: &str, folder: &str) -> bool {
    !folder.is_empty() && format!("{path}\\").to_lowercase().starts_with(&format!("{folder}\\").to_lowercase())
}

/// Carpetas que el propio programa declaró en Windows.
fn install_folders(p: &Program) -> Vec<String> {
    let declared = full(&p.dir);
    if !declared.is_empty() {
        return vec![declared];
    }
    let mut files = vec![p.icon.clone()];
    // «steam.exe steam://uninstall/…» señala a Steam, no al juego.
    if p.source == Source::Desktop && !p.command.contains("://") {
        files.extend(programs::split(&p.command, programs::is_file).map(|c| c.0));
    }
    let mut found: Vec<String> = Vec::new();
    for f in files.iter().map(|f| full(f)).filter(|f| leaf(f).contains('.')) {
        if let Some((dir, _)) = f.rsplit_once('\\')
            && !found.iter().any(|d| d.eq_ignore_ascii_case(dir))
        {
            found.push(dir.to_string());
        }
    }
    found
}

fn forbidden(path: &str) -> bool {
    !clean::is_safe_root(Path::new(path))
        || inside(path, &sys::folders().windows.to_string_lossy())
        || path.split('\\').any(|x| ["common files", "package cache", "installshield installation information", "$recycle.bin", "system volume information"].contains(&x.to_lowercase().as_str()))
}

/// Si una carpeta se puede proponer. Descarta las del sistema, las personales y las que comparten muchos programas.
pub fn is_safe(path: &str) -> bool {
    if forbidden(path) {
        return false;
    }
    let profile = sys::folders().profile.to_string_lossy();
    let own = ["Downloads", "OneDrive", "Documents", "Desktop", "Pictures", "Videos", "Music", "Contacts", "Favorites", "Links", "Searches", "Saved Games", "AppData"];
    if own.iter().any(|d| path.eq_ignore_ascii_case(&format!(r"{profile}\{d}"))) {
        return false;
    }
    let name = norm(leaf(path));
    !name.is_empty() && !["microsoft", "windows", "packages", "programs", "commonfiles", "packagecache", "temp", "steamapps", "common"].contains(&name.as_str())
}

/// Dentro de una carpeta que se puede proponer, cualquier nombre vale; por ejemplo, una subcarpeta `2.1.0`.
fn allowed(path: &str) -> bool {
    let link = path.to_lowercase().ends_with(".lnk") && Path::new(path).is_file();
    link || !forbidden(path) && Path::new(path).ancestors().any(|a| is_safe(&a.to_string_lossy()))
}

// ---------- Búsqueda ----------

#[derive(Default)]
pub struct Scanner {
    /// Aquí solo hay programas.
    pub program_bases: Vec<String>,
    /// Aquí puede haber datos de la persona.
    pub data_bases: Vec<String>,
    pub shortcut_bases: Vec<String>,
    pub others: Vec<Program>,
    pub running: Vec<String>,
    pub traces: Vec<Trace>,
}

struct Hit {
    path: String,
    reason: Reason,
    sure: bool,
}

impl Scanner {
    pub fn for_this_pc(removed: &Program) -> Self {
        let f = sys::folders();
        let text = |p: &Path| p.to_string_lossy().into_owned();
        Self {
            program_bases: f.programs.iter().map(|p| text(p)).chain([text(&f.local.join("Programs"))]).collect(),
            data_bases: vec![text(&f.roaming), text(&f.local), text(&f.profile.join(r"AppData\LocalLow")), text(&f.program_data)],
            shortcut_bases: f.shortcuts.iter().map(|p| text(p)).chain([text(&f.roaming.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"))]).collect(),
            others: programs::read_all(true).into_iter().filter(|o| o.id != removed.id).collect(),
            running: sys::running_files(),
            traces: { let _com = sys::Com::new(); traces::read() },
        }
    }

    pub fn scan(&self, p: &Program) -> Vec<Node> {
        let mut hits = Vec::new();
        if p.source == Source::Store {
            let id: Vec<&str> = p.id.split('_').collect();
            for b in &self.data_bases {
                self.add(&mut hits, &format!(r"{b}\Packages\{}_{}", id[0], id[id.len() - 1]), Reason::Data, false);
            }
        } else {
            let mut mine = names(p);
            let (maker, name) = (company(&p.publisher), norm(&p.name));
            let only_one = !self.others.iter().any(|o| company(&o.publisher) == maker);
            let folders = install_folders(p);
            for d in &folders {
                // Solo se marca sola si su nombre confirma que es de este programa.
                let parts: Vec<&str> = d.split('\\').collect();
                let last = norm(parts[parts.len() - 1]);
                let up = if parts.len() > 3 { norm(parts[parts.len() - 2]) } else { String::new() };
                let long = |s: &str| s.chars().count() >= 4;
                let sure = [&last, &up].iter().any(|x| long(x) && !GENERIC.contains(&x.as_str()) && **x != maker && (name.contains(x.as_str()) || long(&name) && x.contains(&name)))
                    || last == maker && only_one && name.contains(&last);
                self.add(&mut hits, d, Reason::Program, sure);
            }
            let taken: HashSet<String> = self.others.iter().flat_map(names).collect();
            mine.retain(|n| !taken.contains(n) && (*n != maker || only_one));
            for b in &self.program_bases {
                self.matching(&mut hits, b, &mine, &maker, Reason::Program, true);
                self.relatives(&mut hits, b, &name, &maker, &taken, Reason::Program);
            }
            for b in &self.data_bases {
                self.matching(&mut hits, b, &mine, &maker, Reason::Data, false);
                self.relatives(&mut hits, b, &name, &maker, &taken, Reason::Data);
            }
            self.shortcuts(&mut hits, &folders.into_iter().filter(|f| is_safe(f)).collect::<Vec<_>>());
        }

        // Si una carpeta ya está dentro de otra, basta con la de fuera; y cada una, una sola vez.
        hits.sort_by_key(|h| !h.sure);
        let mut nodes: Vec<Node> = Vec::new();
        for h in &hits {
            let inner = hits.iter().any(|o| !o.path.eq_ignore_ascii_case(&h.path) && inside(&h.path, &o.path));
            if inner || nodes.iter().any(|n| n.path.eq_ignore_ascii_case(&h.path)) {
                continue;
            }
            let users = holders::of(std::slice::from_ref(&h.path));
            let in_use = !users.is_empty() || self.running.iter().any(|r| inside(r, &h.path));
            if let Some(n) = Node::new(Path::new(&h.path), h.sure && !in_use) {
                nodes.push(Node { reason: Some(h.reason), in_use, users, ..n });
            }
        }
        nodes.extend(self.broken(p).into_iter().map(Node::of));
        nodes.sort_by_key(|n| (!n.on, n.trace.is_some(), std::cmp::Reverse(n.size)));
        nodes
    }

    /// Lo que quedó roto en Windows y vivía en la carpeta del programa, o en la de su fabricante.
    fn broken(&self, p: &Program) -> Vec<&Trace> {
        let maker = company(&p.publisher);
        let folders: Vec<String> = install_folders(p).into_iter().filter(|f| is_safe(f)).collect();
        let taken: HashSet<String> = self.others.iter().flat_map(names).collect();
        let mine: HashSet<String> = names(p).into_iter().filter(|n| !taken.contains(n)).collect();
        let others: Vec<String> = self.others.iter().map(|o| full(&o.dir)).filter(|d| !d.is_empty() && exists(d)).collect();
        let is_mine = |t: &Trace| {
            if t.reason == Reason::Entry && t.id == format!("entry|{}", p.id) {
                return true;
            }
            // Los que Windows enseña ya salen en la lista de programas.
            if !t.hidden || others.iter().any(|d| inside(&t.target, d)) {
                return false;
            }
            if folders.iter().any(|f| inside(&t.target, f)) {
                return true;
            }
            let Some(base) = self.program_bases.iter().chain(&self.data_bases).filter(|b| inside(&t.target, b)).max_by_key(|b| b.len()) else { return false };
            let parts: Vec<String> = t.target[base.len()..].split('\\').filter(|s| !s.is_empty()).map(norm).collect();
            parts.first().is_some_and(|f| is_maker(f, &maker)) || parts.iter().any(|n| mine.contains(n))
        };
        self.traces.iter().filter(|t| is_mine(t)).collect()
    }

    fn add(&self, hits: &mut Vec<Hit>, path: &str, reason: Reason, sure: bool) {
        let path = full(path);
        let real = |p: &str| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !clean::is_link(&m));
        if path.is_empty() || !is_safe(&path) || !real(&path) || self.program_bases.iter().chain(&self.data_bases).any(|b| inside(b, &path)) {
            return;
        }
        // Otro programa instalado vive aquí dentro.
        let lives = |o: &Program| {
            let exe = if o.source == Source::Desktop { programs::split(&o.command, programs::is_file).map(|c| c.0) } else { None };
            [full(&o.dir), full(&o.icon), full(&exe.unwrap_or_default())].iter().any(|e| inside(e, &path))
        };
        if !self.others.iter().any(lives) {
            hits.push(Hit { path, reason, sure });
        }
    }

    /// Coincidencia exacta del nombre, nunca parcial: «Code» no debe arrastrar «CodeBlocks».
    fn matching(&self, hits: &mut Vec<Hit>, root: &str, names: &HashSet<String>, maker: &str, reason: Reason, sure: bool) {
        for d in subfolders(root) {
            let n = norm(leaf(&d));
            if names.contains(&n) {
                self.add(hits, &d, reason, sure);
            } else if is_maker(&n, maker) {
                subfolders(&d).iter().filter(|s| names.contains(&norm(leaf(s)))).for_each(|s| self.add(hits, s, reason, sure));
            }
        }
    }

    /// En la carpeta del fabricante, lo que empieza por el nombre del programa, como «Armoury Crate Rollback».
    /// Puede ser de otra cosa, así que nunca llega marcado.
    fn relatives(&self, hits: &mut Vec<Hit>, root: &str, name: &str, maker: &str, taken: &HashSet<String>, reason: Reason) {
        if name.chars().count() < 6 || GENERIC.contains(&name) || name == maker {
            return;
        }
        for d in subfolders(root).iter().filter(|d| is_maker(&norm(leaf(d)), maker)) {
            for s in subfolders(d) {
                let n = norm(leaf(&s));
                if n != name && n.starts_with(name) && !taken.iter().any(|t| t != name && n.starts_with(t.as_str()) && t.starts_with(name)) {
                    self.add(hits, &s, reason, false);
                }
            }
        }
    }

    /// Accesos directos que apuntan a la carpeta del programa y ya no llevan a ningún sitio.
    fn shortcuts(&self, hits: &mut Vec<Hit>, folders: &[String]) {
        if folders.is_empty() {
            return;
        }
        let _com = sys::Com::new();
        let mut links = Vec::new();
        self.shortcut_bases.iter().for_each(|b| find_links(b, &mut links));
        for path in links {
            let target = full(&sys::shortcut_target(&path).unwrap_or_default());
            if folders.iter().any(|f| inside(&target, f)) && fs::symlink_metadata(&target).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                hits.push(Hit { path, reason: Reason::Shortcut, sure: true });
            }
        }
    }
}

/// Subcarpetas de verdad, sin enlaces.
fn subfolders(dir: &str) -> Vec<String> {
    let real = |e: &fs::DirEntry| e.metadata().is_ok_and(|m| m.is_dir() && !clean::is_link(&m));
    fs::read_dir(dir).into_iter().flatten().flatten().filter(real).map(|e| e.path().to_string_lossy().into_owned()).collect()
}

fn find_links(dir: &str, out: &mut Vec<String>) {
    let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path().to_string_lossy().into_owned());
    out.extend(files.filter(|f| f.to_lowercase().ends_with(".lnk")));
    subfolders(dir).iter().for_each(|d| find_links(d, out));
}

// ---------- Papelera ----------

pub fn exists(path: &str) -> bool {
    if traces::is_trace(path) {
        return traces::exists(path);
    }
    fs::symlink_metadata(path).is_ok()
}

fn send(paths: &[&String]) {
    // Con deshacer, sin preguntas, sin ventanas; pero Windows avisa si algo no cabe en la papelera.
    const FLAGS: u16 = 0x40 | 0x10 | 0x4 | 0x400 | 0x4000;
    let mut list: Vec<u16> = paths.iter().flat_map(|p| p.encode_utf16().chain([0])).collect();
    list.push(0);
    let mut op = SHFILEOPSTRUCTW { hwnd: HWND::default(), wFunc: FO_DELETE, pFrom: PCWSTR(list.as_ptr()), fFlags: FLAGS, ..Default::default() };
    unsafe { SHFileOperationW(&mut op) };
}

/// Manda a la papelera lo que está permitido y devuelve lo que no se pudo quitar.
pub fn recycle(paths: &[String]) -> Vec<String> {
    let _com = sys::Com::new();
    paths.iter().filter(|p| traces::is_trace(p)).for_each(|p| { let _ = traces::remove(p); });
    let todo: Vec<&String> = paths.iter().filter(|p| !traces::is_trace(p) && exists(p) && allowed(p)).collect();
    todo.chunks(100).for_each(send);
    // Un archivo bloqueado puede detener el lote: el resto se intenta de uno en uno.
    todo.into_iter().filter(|p| exists(p)).for_each(|p| send(&[p]));
    paths.iter().filter(|p| exists(p)).cloned().collect()
}

pub fn needs_admin(path: &str) -> bool {
    if traces::is_trace(path) {
        return traces::needs_admin(path);
    }
    let f = sys::folders();
    !sys::is_admin() && f.programs.iter().chain([&f.program_data]).chain(&f.shared_shortcuts).any(|d| inside(path, &d.to_string_lossy()))
}

pub const HELPER: &str = "--recycle";

/// Crea un archivo que, mientras siga abierto aquí, los demás solo pueden leer: nadie puede cambiar la lista entre el
/// permiso y el borrado.
fn hold(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new().write(true).create_new(true).share_mode(1).open(path)
}

/// Pide permiso una sola vez y repite el trabajo en otro proceso, elevado, que solo hace esto.
pub fn recycle_elevated(paths: &[String]) -> Result<()> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let list = std::env::temp_dir().join(format!("brisa-{}-{stamp}.txt", std::process::id()));
    let mut file = hold(&list)?;
    let result = (|| {
        file.write_all(paths.join("\n").as_bytes())?;
        let me = std::env::current_exe()?;
        if let Some(p) = sys::start(&me.to_string_lossy(), &format!("{HELPER} \"{}\"", list.display()), w!("runas"))? {
            p.wait();
        }
        Ok(())
    })();
    drop(file);
    let _ = fs::remove_file(&list);
    result
}

/// El trabajo del proceso elevado.
pub fn helper(list: &str) {
    if let Ok(s) = fs::read_to_string(list) {
        recycle(&s.lines().map(str::to_string).collect::<Vec<_>>());
    }
}

pub fn reveal(path: &str) -> Result<()> {
    let explorer = sys::folders().windows.join("explorer.exe");
    sys::shell_open(&explorer.to_string_lossy(), Some(&format!("/select,\"{path}\"")), PCWSTR::null())
}

/// Borra de la papelera lo que dejó una prueba, reconocido por su nombre único. Devuelve cuántos elementos había.
#[cfg(any(test, feature = "shots"))]
pub fn purge_test_items(tag: &str) -> usize {
    assert!(tag.len() > 20);
    let wide: Vec<u8> = tag.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let drive = std::env::temp_dir().to_string_lossy()[..3].to_string();
    let mut n = 0;
    for bin in fs::read_dir(format!("{drive}$Recycle.Bin")).into_iter().flatten().flatten() {
        for info in fs::read_dir(bin.path()).into_iter().flatten().flatten() {
            let name = info.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else { continue };
            if !fs::read(info.path()).is_ok_and(|b| b.windows(wide.len()).any(|w| w == wide)) {
                continue;
            }
            let data = bin.path().join(format!("$R{rest}"));
            let _ = if data.is_dir() { fs::remove_dir_all(&data) } else { fs::remove_file(&data) };
            let _ = fs::remove_file(info.path());
            n += 1;
        }
    }
    n
}

#[cfg(test)]
pub fn make_shortcut(path: &str, target: &str) {
    use windows::{Win32::{System::Com::*, UI::Shell::{IShellLinkW, ShellLink}}, core::{HSTRING, Interface}};
    let _com = sys::Com::new();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target)).unwrap();
        link.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(path), true).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sandbox(String);
    impl Sandbox {
        fn new(what: &str) -> Self {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("brisa-prueba-{what}-{}-{t}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(full(&dir.to_string_lossy()))
        }
        fn at(&self, rel: &str) -> String {
            format!(r"{}\{rel}", self.0)
        }
        fn make(&self, rel: &str, size: usize) -> String {
            let p = self.at(rel);
            fs::create_dir_all(Path::new(&p).parent().unwrap()).unwrap();
            fs::write(&p, vec![1; size]).unwrap();
            p
        }
        fn tag(&self) -> &str {
            leaf(&self.0)
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            purge_test_items(self.tag());
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn program(name: &str, maker: &str, dir: &str) -> Program {
        Program { id: name.into(), name: name.into(), publisher: maker.into(), dir: dir.into(), ..Default::default() }
    }

    #[test]
    fn compares_names() {
        assert_eq!(norm("7-Zip 24.08 (x64)"), "7zip");
        assert!(norm("Edición Música versión 2.1").starts_with("edicionmusica"));
        assert_eq!(company("Acme Software, Inc."), "acme");
        assert!(names(&program("Setup", "", "")).is_empty(), "un nombre genérico no identifica a nadie");
    }

    #[test]
    fn never_proposes_important_folders() {
        let f = sys::folders();
        let (local, roaming, profile, windows) = (f.local.display(), f.roaming.display(), f.profile.display(), f.windows.display());
        for bad in [
            format!(r"{local}\Packages"), format!(r"{local}\Programs"), format!(r"{local}\Temp"), format!(r"{roaming}\Microsoft"), format!(r"{profile}\Downloads"),
            format!(r"{profile}\Downloads\Juego"), format!(r"{profile}\OneDrive"), format!(r"{}\Common Files", f.programs[0].display()), format!(r"{}\Common Files\X", f.programs[0].display()),
            format!(r"{windows}\Temp\x"), r"D:\Juegos".into(), format!(r"{}\Partidas", f.personal[0].display()), f.programs[0].display().to_string(), String::new(), "relativa".into(),
            format!(r"{}\Acme\..\..", f.programs[0].display()),
        ] {
            assert!(!is_safe(&bad), "propuso {bad}");
            assert!(!allowed(&bad), "permitió {bad}");
        }
        assert!(allowed(&format!(r"{local}\Acme\2.1.0")) && allowed(&format!(r"{local}\Acme\Temp")));
    }

    #[test]
    fn finds_reviews_and_recycles() {
        let b = Sandbox::new("restos");
        b.make(r"pf\Acme\Foto Lab\app.exe", 100);
        b.make(r"pf\Acme\Otro Acme\o.exe", 100);
        b.make(r"data\Foto Lab\ajustes.ini", 10);
        let photo = b.make(r"data\Foto Lab\sub\foto.dat", 20);
        b.make(r"data\Foto Laboratorio\x", 10);
        b.make(r"data\Acme\FotoLab\y", 10);
        b.make(r"data\Acme\Otro\z", 10);
        fs::create_dir_all(b.at("menu")).unwrap();
        for (name, target) in [("roto", r"pf\Acme\Foto Lab\borrado.exe"), ("vivo", r"pf\Acme\Foto Lab\app.exe"), ("ajeno", r"pf\Nada\n.exe")] {
            make_shortcut(&b.at(&format!(r"menu\{name}.lnk")), &b.at(target));
        }
        let mut s = Scanner {
            program_bases: vec![b.at("pf")],
            data_bases: vec![b.at("data")],
            shortcut_bases: vec![b.at("menu")],
            others: vec![program("Otro Acme", "Acme Inc.", &b.at(r"pf\Acme\Otro Acme"))],
            running: vec![],
            traces: vec![],
        };
        let p = program("Acme Foto Lab 3.2 (x64)", "Acme Inc.", &b.at(r"pf\Acme\Foto Lab"));
        let mut got = s.scan(&p);
        let mut found: Vec<(&str, Check)> = got.iter().map(|n| (&n.path[b.0.len() + 1..], n.check())).collect();
        found.sort_by_key(|f| f.0);
        assert_eq!(found, [(r"data\Acme\FotoLab", Check::Off), (r"data\Foto Lab", Check::Off), (r"menu\roto.lnk", Check::On), (r"pf\Acme\Foto Lab", Check::On)]);

        assert!(s.scan(&program("Suite", "Acme Inc.", &b.at(r"pf\Acme"))).iter().all(|n| !n.folder), "no propone una carpeta donde vive otro programa");
        s.running = vec![b.at(r"pf\Acme\Foto Lab\app.exe")];
        assert!(s.scan(&p).iter().any(|n| n.in_use && n.check() == Check::Off), "lo que está en uso no se marca solo");

        let data = b.at(r"data\Foto Lab");
        let children = Node::read(&data);
        assert!(children.len() == 2 && children[0].folder);
        let n = Node::at(&mut got, &data).unwrap();
        n.fill(children);
        let file = format!(r"{data}\ajustes.ini");
        Node::at(&mut got, &file).unwrap().set(true);
        let n = Node::at(&mut got, &data).unwrap();
        assert_eq!(n.check(), Check::Part);
        let mut chosen = Vec::new();
        n.chosen(&mut chosen);
        assert_eq!(chosen.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), [file.as_str()]);
        assert!(recycle(std::slice::from_ref(&file)).is_empty());
        assert!(!exists(&file) && exists(&photo), "quita solo el archivo marcado");
        let n = Node::at(&mut got, &data).unwrap();
        n.set(true);
        assert_eq!(n.check(), Check::On);

        // Una lista manipulada no puede llevarse nada que no esté permitido.
        let shared = b.make(r"Common Files\Otro\x.dll", 5);
        let list = b.make("lista.txt", 0);
        fs::write(&list, &shared).unwrap();
        helper(&list);
        assert!(exists(&shared));
        assert_eq!(purge_test_items(b.tag()), 1, "lo quitado estaba en la papelera");
    }

    #[test]
    fn finds_what_stays_broken_in_windows() {
        let b = Sandbox::new("rastros");
        b.make(r"pf\ASUS\Otra Cosa\o.exe", 5);
        b.make(r"data\ASUS\ARMOURY CRATE One Package\a.zip", 5);
        b.make(r"data\ASUS\Armoury Crate Service\a.log", 5);
        b.make(r"data\ASUS\Dip\a.xml", 5);
        b.make(r"data\Otra\Armoury Crate Rollback\a", 5);
        let t = |id: &str, reason, target: &str, hidden| Trace { id: id.into(), reason, name: id.into(), target: b.at(target), hidden };
        let s = Scanner {
            program_bases: vec![b.at("pf")],
            data_bases: vec![b.at("data")],
            others: vec![program("Otra Cosa", "ASUSTeK Computer Inc.", &b.at(r"pf\ASUS\Otra Cosa")), program("Armoury Crate Service", "ASUSTeK Computer Inc.", "")],
            traces: vec![
                t("task|a", Reason::Task, r"pf\ASUS\ArmouryDevice\dll\a.exe", true),
                t("service|b", Reason::Service, r"pf\Armoury Crate\s.exe", true),
                t("entry|lm32|c", Reason::Entry, r"pf\ASUS\ArmouryDevice", true),
                t("entry|lm32|visible", Reason::Entry, r"pf\ASUS\Visible", false),
                t("task|de otro programa", Reason::Task, r"pf\ASUS\Otra Cosa\x.exe", true),
                t("task|de otra marca", Reason::Task, r"pf\Acme\x.exe", true),
                t("task|de fuera", Reason::Task, r"ASUS\x.exe", true),
            ],
            ..Default::default()
        };
        let got = s.scan(&program("ARMOURY CRATE", "ASUSTeK COMPUTER INC.", ""));
        assert!(got.iter().all(|n| n.check() == Check::Off), "nada de esto llega marcado");
        let mut found: Vec<&str> = got.iter().map(|n| n.path.strip_prefix(&b.0).unwrap_or(&n.path)).collect();
        found.sort();
        assert_eq!(found, [r"\data\ASUS\ARMOURY CRATE One Package", "entry|lm32|c", "service|b", "task|a"]);
        assert!(!is_maker("micro", "microsoft") || GENERIC.contains(&"microsoft"));
        assert!(is_maker("asus", "asustekcomputer") && !is_maker("asu", "asustekcomputer") && !is_maker("windows", "windowsx"));
    }

    #[test]
    fn the_list_for_the_administrator_cannot_be_changed() {
        let b = Sandbox::new("lista");
        let path = b.at("lista.txt");
        let mut f = hold(Path::new(&path)).unwrap();
        f.write_all(b"original").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "original", "el otro proceso puede leerla");
        assert!(fs::write(&path, "otra").is_err() && fs::remove_file(&path).is_err() && fs::rename(&path, b.at("x")).is_err());
        assert!(hold(Path::new(&path)).is_err(), "no reutiliza un archivo que ya existía");
    }

    #[test]
    fn does_not_follow_links() {
        let b = Sandbox::new("enlace");
        let outside = b.make(r"fuera\importante.txt", 5000);
        b.make(r"pf\Foto Lab\a", 10);
        let link = b.at(r"pf\Foto Lab\enlace");
        let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &link, &b.at("fuera")]).output().unwrap().status.success();
        assert!(ok);
        let s = Scanner { program_bases: vec![b.at("pf")], ..Default::default() };
        let got = s.scan(&program("Foto Lab", "", ""));
        assert!(got.len() == 1 && got[0].size == 10);
        assert!(recycle(&[got[0].path.clone()]).is_empty());
        assert!(exists(&outside), "lo que hay detrás del enlace sigue en su sitio");
    }

    /// Enseña, sin tocar nada, qué se propondría para cada programa de este equipo.
    #[test]
    #[ignore]
    fn audit() {
        let _com = sys::Com::new();
        traces::read().iter().for_each(|t| println!("ROTO {} -> {}", t.id, t.target));
        for p in programs::read_all(false) {
            println!("# {} | {}", p.name, p.publisher);
            for n in Scanner::for_this_pc(&p).scan(&p) {
                println!("   {} {} ({:?}, {} KB)", if n.check() == Check::On { "[x]" } else { "[ ]" }, n.path, n.reason.unwrap(), n.size / 1024);
            }
        }
    }
}
