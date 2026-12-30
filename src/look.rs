//! Fondos, punteros, iconos y colores de Windows. Todo guarda antes cómo estaba y se puede recuperar.

use crate::{
    art::{self, Rgb},
    desktop::{self, failure},
    launch::{self, Icon as Pixels},
    originals::{ABSENT, Hive, Originals, Spot, hex, sandbox, spot, unhex},
    store, sys,
    text::fold,
};
use regex_lite::Regex;
use std::{collections::BTreeMap, fs, os::windows::fs::MetadataExt, path::{Path, PathBuf}};
use windows::{
    Win32::{Foundation::E_ACCESSDENIED, Storage::FileSystem::FILE_ATTRIBUTE_READONLY},
    core::Result,
};

type Two = (&'static str, &'static str);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Wallpaper,
    Cursors,
    Icons,
}
impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Kind::Wallpaper => "wallpaper",
            Kind::Cursors => "cursors",
            Kind::Icons => "icons",
        }
    }
}

/// Algo que se puede elegir en Personalizar.
#[derive(Clone)]
pub struct Look {
    pub id: String,
    pub name: (String, String),
    /// Para qué sirve cada archivo; en los fondos, solo la imagen.
    pub files: BTreeMap<String, String>,
    /// El degradado del juego, para los accesos directos.
    pub tint: Option<(Rgb, Rgb)>,
    pub previews: Vec<Pixels>,
}

fn named(n: Two) -> (String, String) {
    (n.0.into(), n.1.into())
}
fn same(n: &str) -> (String, String) {
    (n.into(), n.into())
}
fn norm(s: &str) -> String {
    fold(s).chars().filter(char::is_ascii_alphanumeric).collect()
}
fn matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern).is_ok_and(|r| r.is_match(text))
}
/// Nombre de archivo sin extensión.
fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into()
}
fn has_extension(p: &Path, any: &[&str]) -> bool {
    p.extension().is_some_and(|e| any.iter().any(|a| e.eq_ignore_ascii_case(a)))
}
/// Los archivos de una carpeta, por orden.
fn files(dir: &Path, any: &[&str]) -> Vec<PathBuf> {
    let mut list: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && has_extension(p, any)).collect();
    list.sort();
    list
}
fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut list: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    list.sort();
    list
}

/// Escribe en el registro guardando antes lo que había.
fn write(store: &mut Originals, area: &str, s: &Spot, set: impl FnOnce(&Spot) -> Result<()>) -> Result<()> {
    let hive = if s.hive == Hive::User { "cu" } else { "lm" };
    store.keep(&format!("{area}|{hive}|{}|{}", s.path, s.name), || s.capture())?;
    set(s)
}
fn restore_area(store: &mut Originals, area: &str) -> Result<()> {
    for key in store.keys(&format!("{area}|")) {
        let p: Vec<&str> = key.splitn(4, '|').collect();
        let hive = if p[1] == "cu" { Hive::User } else { Hive::Machine };
        spot(hive, p[2], p[3]).restore(store.get(&key).unwrap_or_default())?;
        store.forget(&key)?;
    }
    Ok(())
}
/// Olvida lo guardado que coincide con lo que hay: no queda nada que recuperar.
fn settle(store: &mut Originals, area: &str) -> Result<()> {
    for key in store.keys(&format!("{area}|")) {
        let p: Vec<&str> = key.splitn(4, '|').collect();
        let now = spot(if p[1] == "cu" { Hive::User } else { Hive::Machine }, p[2], p[3]).capture()?;
        if store.get(&key) == Some(now.as_str()) {
            store.forget(&key)?;
        }
    }
    Ok(())
}
pub fn changed(store: &Originals, kind: Kind) -> bool {
    let areas: &[&str] = match kind {
        Kind::Wallpaper => &["wallpaper"],
        Kind::Cursors => &["cursors"],
        Kind::Icons => &["icons", "pc", "folders", "shortcuts", "earlier"],
    };
    areas.iter().any(|a| !store.keys(&format!("{a}|")).is_empty())
}
pub fn colours_changed(store: &Originals) -> bool {
    !store.keys("colours|").is_empty()
}

// ---------- Fondo ----------

const WALLPAPER: &str = "wallpaper|all";
const FILE: &str = "file";

/// Las fotos que trae Windows. Entre ellas guarda alguna miniatura, que a pantalla completa se vería pixelada.
/// En algunos equipos las grandes van aparte, en «4K», con su tamaño en el nombre: «img0_3840x2160».
fn windows_photos(web: &Path, screen: (u32, u32)) -> Vec<PathBuf> {
    let good = |f: &PathBuf| art::size(f).is_some_and(|s| art::fills(s, screen));
    folders(&web.join("Wallpaper")).iter().flat_map(|dir| {
        let large = files(&web.join(r"4K\Wallpaper").join(dir.file_name().unwrap_or_default()), &["jpg"]);
        files(dir, &["jpg"]).into_iter().filter_map(move |f| {
            if good(&f) {
                return Some(f);
            }
            let name = format!("{}_", stem(&f));
            large.iter().filter(|l| stem(l).starts_with(&name) && good(l)).max_by_key(|l| art::size(l).map(|s| s.0)).cloned()
        }).take(4)
    }).collect()
}

pub fn wallpapers(home: &Path, mut each: impl FnMut(Look)) {
    for s in &art::SCENES {
        let previews = art::wallpaper(s, 640, 360).into_iter().collect();
        each(Look { id: format!("scene:{}", s.id), name: named(s.name), files: BTreeMap::new(), tint: None, previews });
    }
    let mut photos: Vec<(PathBuf, (String, String))> = files(&store::photos_dir(home), &["jpg"]).into_iter().map(|f| {
        // El final del nombre solo distingue unas fotos de otras.
        let name = stem(&f);
        let name = name.rsplit_once(' ').filter(|(_, end)| end.len() == 8 && unhex(end).is_some()).map_or(name.clone(), |(n, _)| n.to_string());
        (f, same(&name))
    }).collect();
    if sandbox::prefix().is_none() {
        photos.extend(windows_photos(&sys::folders().windows.join("Web"), desktop::largest_screen()).into_iter().map(|f| (f, same("Windows"))));
    }
    photos.truncate(40);
    // Las fotos son grandes: se reducen varias a la vez y se entregan en orden.
    for group in photos.chunks(4) {
        let small: Vec<_> = std::thread::scope(|t| {
            let all: Vec<_> = group.iter().map(|(f, _)| t.spawn(move || fs::read(f).ok().and_then(|d| art::picture(&d, 640)))).collect();
            all.into_iter().map(|t| t.join().ok().flatten()).collect()
        });
        for ((f, name), small) in group.iter().zip(small) {
            if let Some(p) = small {
                let file = f.to_string_lossy().to_string();
                each(Look { id: format!("photo:{file}"), name: name.clone(), files: [(FILE.into(), file)].into(), tint: None, previews: vec![p] });
            }
        }
    }
}

pub fn set_wallpaper(home: &Path, store: &mut Originals, look: &Look) -> Result<()> {
    let file = match look.id.strip_prefix("scene:") {
        Some(id) => {
            let s = art::SCENES.iter().find(|s| s.id == id).ok_or_else(|| failure("?"))?;
            let file = home.join("wallpapers").join(format!("{id}.png"));
            if !file.is_file() {
                art::save_png(&art::wallpaper(s, 3840, 2160).ok_or_else(|| failure("?"))?, &file)?;
            }
            file.to_string_lossy().into()
        }
        None => look.files[FILE].clone(),
    };
    use_picture(store, &file)
}
pub fn use_picture(store: &mut Originals, file: &str) -> Result<()> {
    store.keep(WALLPAPER, desktop::capture_wallpaper)?;
    desktop::set_wallpaper(file)
}
pub fn set_position(store: &mut Originals, position: i32) -> Result<()> {
    store.keep(WALLPAPER, desktop::capture_wallpaper)?;
    desktop::set_position(position)
}
/// Devuelve las imágenes que ya no existen y no se pudieron recuperar.
pub fn restore_wallpaper(store: &mut Originals) -> Result<Vec<String>> {
    let Some(saved) = store.get(WALLPAPER).map(str::to_string) else { return Ok(vec![]) };
    let gone = desktop::restore_wallpaper(&saved)?;
    store.forget(WALLPAPER)?;
    Ok(gone)
}

// ---------- Punteros ----------

const CURSOR_KEY: &str = r"Control Panel\Cursors";
/// En el orden en que los guarda Windows en sus combinaciones.
pub const ROLES: [&str; 17] = [
    "Arrow", "Help", "AppStarting", "Wait", "Crosshair", "IBeam", "NWPen", "No", "SizeNS", "SizeWE", "SizeNWSE", "SizeNESW", "SizeAll", "UpArrow", "Hand", "Pin", "Person",
];

/// Para qué sirve un puntero, por el nombre que le puso su autor.
fn cursor_role(name: &str) -> Option<&'static str> {
    const WORDS: [(&str, &str); 17] = [
        ("nwse|dgn1|diagonal.*1", "SizeNWSE"), ("nesw|dgn2|diagonal.*2", "SizeNESW"), ("help|ayuda", "Help"), ("appstart|work|background|segundoplano", "AppStarting"),
        ("busy|wait|ocupado|espera", "Wait"), ("cross|precision|cruz", "Crosshair"), ("beam|text", "IBeam"), ("handwrit|nwpen|^pen$|lapiz|escritura", "NWPen"),
        ("unavail|nodisponible|forbid|notallowed|prohib|^no$", "No"), ("vert|sizens|^ns$", "SizeNS"), ("horiz|horz|sizewe|^ew$|^we$", "SizeWE"), ("move|sizeall|mover", "SizeAll"),
        ("alter|uparrow|^up$", "UpArrow"), ("link|hand|vinculo|enlace|mano", "Hand"), ("^pin$|location|ubicacion", "Pin"), ("person", "Person"),
        ("arrow|normal|pointer|flecha|default|select", "Arrow"),
    ];
    let n = norm(name);
    WORDS.iter().find(|(p, _)| matches(p, &n)).map(|w| w.1)
}

type Map = BTreeMap<String, String>;

/// Lo que un juego no incluye se completa con los punteros normales de Windows.
fn complete(mut map: Map) -> Map {
    const NORMAL: [(&str, &str); 15] = [
        ("Arrow", "arrow.cur"), ("Help", "helpsel.cur"), ("AppStarting", "working.ani"), ("Wait", "busy.ani"), ("NWPen", "pen.cur"), ("No", "unavail.cur"), ("SizeNS", "ns.cur"), ("SizeWE", "ew.cur"),
        ("SizeNWSE", "nwse.cur"), ("SizeNESW", "nesw.cur"), ("SizeAll", "move.cur"), ("UpArrow", "up.cur"), ("Hand", "link.cur"), ("Pin", "pin.cur"), ("Person", "person.cur"),
    ];
    for (role, file) in NORMAL {
        let path = sys::folders().windows.join("Cursors").join(format!("aero_{file}"));
        if !map.contains_key(role) && path.is_file() {
            map.insert(role.into(), path.to_string_lossy().into());
        }
    }
    map
}

fn cursor_look(id: String, name: (String, String), map: Map) -> Look {
    let shown = complete(map.clone());
    let previews = ["Arrow", "Hand", "SizeAll"].iter().filter_map(|r| shown.get(*r)).filter_map(|f| art::cursor_preview(f, 48)).collect();
    Look { id, name, files: map, tint: None, previews }
}

pub fn cursors(home: &Path, mut each: impl FnMut(Look)) {
    const DRAWN: [(&str, Two, u32); 6] = [
        ("cobre", ("Cobre", "Copper"), 0xc96f3b), ("menta", ("Menta", "Mint"), 0x2fbf8f), ("oceano", ("Océano", "Ocean"), 0x2f86e0),
        ("violeta", ("Violeta", "Violet"), 0x7f5af0), ("coral", ("Coral", "Coral"), 0xf0644b), ("noche", ("Noche", "Night"), 0x16191c),
    ];
    for (id, name, colour) in DRAWN {
        if let Ok(set) = art::save_cursors(rgb(colour), &home.join("cursors").join(id)) {
            let map = set.into_iter().map(|(r, f)| (r.to_string(), f.to_string_lossy().into())).collect();
            each(cursor_look(format!("drawn:{id}"), named(name), complete(map)));
        }
    }
    for (id, name, dir) in packs(home, "cursor", "mine-cursors") {
        each(cursor_look(id, name, complete(by_name(&dir, &["cur", "ani"]))));
    }
    const SCHEMES: [(&str, Two); 6] = [
        ("Windows Aero", ("Windows clásico", "Windows classic")), ("Windows Aero L", ("Windows grande", "Windows large")), ("Windows Black", ("Negro", "Black")),
        ("Windows Black (large)", ("Negro grande", "Black, large")), ("Windows Inverted", ("Invertido", "Inverted")), ("Windows Inverted (large)", ("Invertido grande", "Inverted, large")),
    ];
    for (scheme, name) in SCHEMES {
        if let Ok(list) = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Control Panel\Cursors\Schemes").and_then(|k| k.get_string(scheme)) {
            let map = ROLES.iter().zip(list.split(',')).map(|(r, f)| (r.to_string(), f.trim().to_string())).filter(|(_, f)| !f.is_empty()).collect();
            each(cursor_look(format!("scheme:{scheme}"), named(name), map));
        }
    }
}

fn rgb(c: u32) -> Rgb {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// Lo instalado desde la tienda y lo que trajo la persona: identificador, nombre y carpeta.
fn packs(home: &Path, kind: &str, mine: &str) -> Vec<(String, (String, String), PathBuf)> {
    let shop = store::packs().into_iter().filter(|p| p.kind == kind).map(|p| (format!("pack:{}", p.id), p.name.clone(), store::pack_dir(home, &p.id)));
    let own = folders(&home.join(mine)).into_iter().map(|d| { let n = d.file_name().unwrap_or_default().to_string_lossy().to_string(); (format!("mine:{n}"), same(&n), d) });
    shop.filter(|p| p.2.is_dir()).chain(own).collect()
}
/// En estas carpetas cada archivo se llama como la función que cumple.
fn by_name(dir: &Path, any: &[&str]) -> Map {
    files(dir, any).into_iter().map(|f| (stem(&f), f.to_string_lossy().into())).collect()
}

pub fn set_cursors(store: &mut Originals, look: &Look) -> Result<()> {
    let at = |n: &str| spot(Hive::User, CURSOR_KEY, n);
    for role in ROLES {
        write(store, "cursors", &at(role), |s| s.set_path(look.files.get(role).map_or("", String::as_str)))?;
    }
    write(store, "cursors", &at(""), |s| s.set_text(&format!("Brisa: {}", look.name.0)))?;
    write(store, "cursors", &at("Scheme Source"), |s| s.set_number(1))?;
    desktop::reload_cursors();
    Ok(())
}
pub fn restore_cursors(store: &mut Originals) -> Result<()> {
    let r = restore_area(store, "cursors");
    desktop::reload_cursors();
    r
}

/// Los punteros con los que viene Windows, haya lo que haya ahora. Lo que tenía la persona se puede seguir recuperando.
pub fn windows_cursors(store: &mut Originals) -> Result<()> {
    let factory = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Control Panel\Cursors\Default").ok();
    let normal = complete(Map::new());
    let get = |n: &str| factory.as_ref().and_then(|k| k.get_string(n).ok());
    for role in ROLES {
        let file = get(role).unwrap_or_else(|| normal.get(role).cloned().unwrap_or_default());
        write(store, "cursors", &spot(Hive::User, CURSOR_KEY, role), |s| s.set_path(&file))?;
    }
    write(store, "cursors", &spot(Hive::User, CURSOR_KEY, ""), |s| s.set_text(&get("").unwrap_or_else(|| "Windows Default".into())))?;
    // 2: una combinación del sistema.
    write(store, "cursors", &spot(Hive::User, CURSOR_KEY, "Scheme Source"), |s| s.set_number(2))?;
    settle(store, "cursors")?;
    desktop::reload_cursors();
    Ok(())
}

/// Copia un juego descargado, para que siga funcionando aunque se borre la descarga.
/// Su `.inf` solo se lee como texto; nunca se ejecuta.
pub fn import_cursors(home: &Path, folder: &Path) -> Result<String> {
    let mut map: BTreeMap<&str, PathBuf> = BTreeMap::new();
    let line = Regex::new(r#"(?im)^\s*([\w ]+?)\s*=\s*"?([^"\r\n]+?\.(?:cur|ani))"?\s*$"#).expect("expresión válida");
    for inf in files(folder, &["inf"]) {
        let text = fs::read(inf).unwrap_or_default();
        for m in line.captures_iter(&String::from_utf8_lossy(&text)) {
            let role = if m[1].trim().eq_ignore_ascii_case("hand") { Some("NWPen") } else { cursor_role(&m[1]) };
            // Solo el nombre: un .inf no puede señalar fuera de su carpeta.
            let file = Path::new(&m[2]).file_name().map(|n| folder.join(n)).filter(|f| f.is_file());
            if let (Some(role), Some(file)) = (role, file) {
                map.entry(role).or_insert(file);
            }
        }
    }
    let mut loose = files(folder, &["cur", "ani"]);
    loose.sort_by_key(|f| f.as_os_str().len());
    for f in loose {
        if !map.values().any(|v| *v == f) && let Some(role) = cursor_role(&stem(&f)) {
            map.entry(role).or_insert(f);
        }
    }
    if !map.contains_key("Arrow") {
        return Err(failure("arrow"));
    }
    copy_pack(&home.join("mine-cursors"), folder, &map)
}

fn copy_pack(to: &Path, folder: &Path, map: &BTreeMap<&str, PathBuf>) -> Result<String> {
    let name = folder.file_name().map_or("Pack".into(), |n| n.to_string_lossy().to_string());
    let dir = to.join(&name);
    fs::create_dir_all(&dir)?;
    for (role, file) in map {
        fs::copy(file, dir.join(role).with_extension(file.extension().unwrap_or_default().to_ascii_lowercase()))?;
    }
    Ok(format!("mine:{name}"))
}

// ---------- Iconos ----------

const CLASSES: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID";
const EXPLORER: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer";
const BIN: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";
const SYSTEM_ICONS: [(&str, &str); 3] = [
    ("Equipo", "{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), ("Usuario", "{59031a47-3f72-44a7-89c5-5595fe6b30ee}"), ("Red", "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}"),
];
/// Las carpetas personales en el panel izquierdo del Explorador: ahí Windows no mira su `desktop.ini`, sino estas clases.
/// Casi todas tienen dos, la de este equipo y la que puede seguir a la cuenta.
const PANEL: &str = r"Software\Classes\CLSID";
const PANEL_ICONS: [(&str, &str); 11] = [
    ("Escritorio", "{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}"),
    ("Descargas", "{088E3905-0323-4B02-9826-5D99428E115F}"), ("Descargas", "{374DE290-123F-4565-9164-39C4925E467B}"),
    ("Documentos", "{D3162B92-9365-467A-956B-92703ACA08AF}"), ("Documentos", "{A8CDFF1C-4878-43BE-B5FD-F8091C1C60D0}"),
    ("Imagenes", "{24AD3AD4-A569-4530-98E1-AB02F9417AA8}"), ("Imagenes", "{3ADD1653-EB32-4CB0-BBD7-DFA0ABB5ACCA}"),
    ("Musica", "{3DFDF296-DBEC-4FB4-81D1-6A3438BCF4DE}"), ("Musica", "{1CF1260C-4DD0-4EBB-811F-33C572699FDE}"),
    ("Videos", "{F86FA3AB-70D2-4FC7-9C99-FCBF05467F3A}"), ("Videos", "{A0953C92-50DC-43BF-BE83-3742FED03C9C}"),
];
fn panel_icon(class: &str) -> Spot {
    spot(Hive::User, format!(r"{PANEL}\{class}\DefaultIcon"), "")
}

fn icon_role(name: &str) -> Option<&'static str> {
    let n = norm(name);
    if matches("recycle|papelera|trash|^bin", &n) {
        return Some(if matches("full|llena", &n) { "Llena" } else { "Vacia" });
    }
    const WORDS: [(&str, &str); 11] = [
        ("network|^red$|globe", "Red"), ("user|usuario|personal", "Usuario"), ("computer|thispc|^pc$|equipo|mypc", "Equipo"), ("download|descarga", "Descargas"), ("document", "Documentos"),
        ("picture|image|imagen|photo|foto", "Imagenes"), ("music", "Musica"), ("video|movie", "Videos"), ("desktop|escritorio", "Escritorio"), ("drive|disk|disco|hdd|ssd", "Disco"),
        ("folder|carpeta|directory", "Carpeta"),
    ];
    WORDS.iter().find(|(p, _)| matches(p, &n)).map(|w| w.1)
}

fn icon_look(id: String, name: (String, String), files: Map, tint: Option<(Rgb, Rgb)>) -> Look {
    let shown: Vec<String> = ["Equipo", "Carpeta", "Llena", "Descargas", "Musica", "Documentos"].iter().filter_map(|k| files.get(*k)).take(3).cloned().collect();
    let mut previews = Vec::new();
    launch::load_icons(shown, |_, i| previews.push(i));
    Look { id, name, files, tint, previews }
}

pub fn icons(home: &Path, mut each: impl FnMut(Look)) {
    const DRAWN: [(&str, Two, u32, u32); 2] = [
        ("menta", ("Menta", "Mint"), 0x3ccb9a, 0x0b7f5c), ("grafito", ("Grafito", "Graphite"), 0x8a959e, 0x4a545c),
    ];
    for (id, name, a, b) in DRAWN {
        let tint = (rgb(a), rgb(b));
        if let Ok(set) = art::save_icons(tint, &home.join("icons").join(id)) {
            each(icon_look(format!("drawn:{id}"), named(name), set.into_iter().map(|(r, f)| (r.to_string(), f.to_string_lossy().into())).collect(), Some(tint)));
        }
    }
    for (id, name, dir) in packs(home, "icono", "mine-icons") {
        each(icon_look(id, name, by_name(&dir, &["ico"]), None));
    }
}

pub fn import_icons(home: &Path, folder: &Path) -> Result<String> {
    let mut all = files(folder, &["ico"]);
    all.sort_by_key(|f| f.as_os_str().len());
    let mut map = BTreeMap::new();
    for f in all {
        if let Some(role) = icon_role(&stem(&f)) {
            map.entry(role).or_insert(f);
        }
    }
    if map.is_empty() {
        return Err(failure("icons"));
    }
    copy_pack(&home.join("mine-icons"), folder, &map)
}

/// Hasta dónde llega un cambio de iconos, además del escritorio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub folders: bool,
    pub shortcuts: bool,
    /// Carpetas y discos para todos los usuarios; pide administrador.
    pub pc: bool,
}

fn my_folders(home: &Path) -> Vec<(&'static str, PathBuf)> {
    if sandbox::prefix().is_some() {
        return folders(&home.join("caja")).into_iter().filter_map(|d| Some((icon_role(&stem(&d))?, d))).collect();
    }
    sys::icon_folders()
}
fn shortcut_dirs(home: &Path) -> Vec<PathBuf> {
    if sandbox::prefix().is_some() { vec![home.join("caja").join("Escritorio")] } else { sys::desktops() }
}

/// Devuelve cuántos accesos directos son de todos los usuarios y no se pudieron cambiar.
pub fn set_icons(home: &Path, store: &mut Originals, look: &Look, scope: Scope) -> Result<usize> {
    let _com = sys::Com::new();
    let get = |k: &str| look.files.get(k).map(String::as_str);
    let value = |f: &str| format!("{f},0");
    for (role, class) in SYSTEM_ICONS {
        if let Some(f) = get(role) {
            write(store, "icons", &spot(Hive::User, format!(r"{CLASSES}\{class}\DefaultIcon"), ""), |s| s.set_path(&value(f)))?;
        }
    }
    if let (Some(empty), Some(full)) = (get("Vacia").or(get("Llena")), get("Llena").or(get("Vacia"))) {
        let at = |n: &str| spot(Hive::User, format!(r"{CLASSES}\{BIN}\DefaultIcon"), n);
        write(store, "icons", &at("empty"), |s| s.set_path(&value(empty)))?;
        write(store, "icons", &at("full"), |s| s.set_path(&value(full)))?;
        write(store, "icons", &at(""), |s| s.set_path(&value(if sys::recycle_bin().1 > 0 { full } else { empty })))?;
    }
    if scope.folders {
        for (role, dir) in my_folders(home) {
            if let Some(icon) = get(role).or(get("Carpeta")) && dir.is_dir() {
                set_folder(store, &dir, &value(icon))?;
            }
        }
        for (role, class) in PANEL_ICONS {
            if let Some(icon) = get(role).or(get("Carpeta")) {
                write(store, "icons", &panel_icon(class), |s| s.set_path(&value(icon)))?;
            }
        }
    }
    let denied = match look.tint {
        Some(tint) if scope.shortcuts => set_shortcuts(home, store, look, tint)?,
        _ => 0,
    };
    if scope.pc {
        if let Some(f) = get("Carpeta") {
            for n in ["3", "4"] {
                write(store, "pc", &spot(Hive::Machine, format!(r"{EXPLORER}\Shell Icons"), n), |s| s.set_text(&value(f)))?;
            }
        }
        if let Some(f) = get("Disco") {
            for d in sys::disks() {
                write(store, "pc", &spot(Hive::Machine, format!(r"{EXPLORER}\DriveIcons\{}\DefaultIcon", d.letter), ""), |s| s.set_text(f))?;
            }
        }
    }
    desktop::refresh_icons(home);
    Ok(denied)
}

const NO_FILE: &str = "-";

fn set_folder(store: &mut Originals, dir: &Path, icon: &str) -> Result<()> {
    let ini = dir.join("desktop.ini");
    let old = fs::metadata(dir)?.file_attributes();
    let read_only = old & FILE_ATTRIBUTE_READONLY.0 != 0;
    store.keep(&format!("folders|{}", dir.display()), || {
        let text = match fs::read(&ini) {
            Ok(b) => hex(&b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => NO_FILE.into(),
            Err(e) => return Err(e.into()),
        };
        Ok(format!("{}{text}", u8::from(read_only)))
    })?;
    desktop::set_folder_icon(&ini, icon)?;
    // Windows solo lee desktop.ini en carpetas con este atributo; no impide escribir en ellas.
    if !read_only {
        desktop::set_attributes(dir, old | FILE_ATTRIBUTE_READONLY.0);
    }
    Ok(())
}

fn restore_folder(dir: &Path, saved: &str) -> Result<()> {
    if !dir.is_dir() || saved.is_empty() {
        return Ok(());
    }
    let (read_only, text) = saved.split_at(1);
    let ini = dir.join("desktop.ini");
    match (text, unhex(text)) {
        (NO_FILE, _) if ini.exists() => {
            desktop::set_attributes(&ini, 0x80);
            fs::remove_file(&ini)?;
        }
        (_, Some(bytes)) => desktop::write_keeping_attributes(&ini, &bytes)?,
        _ => {}
    }
    if read_only == "0" {
        desktop::set_attributes(dir, fs::metadata(dir)?.file_attributes() & !FILE_ATTRIBUTE_READONLY.0);
    }
    Ok(())
}

fn ours(home: &Path, file: &Path) -> Result<bool> {
    Ok(desktop::shortcut_icon(file)?.to_lowercase().starts_with(&format!(r"{}\", home.display()).to_lowercase()))
}

fn set_shortcuts(home: &Path, store: &mut Originals, look: &Look, tint: (Rgb, Rgb)) -> Result<usize> {
    let (dir, originals) = (home.join("shortcuts").join(look.id.replace(':', "-")), home.join("shortcuts").join("originals"));
    let mut denied = 0;
    for f in shortcut_dirs(home).iter().flat_map(|d| files(d, &["lnk", "url"])).filter(|f| desktop::is_shortcut(f)) {
        let mut one = || -> Result<()> {
            let code = hex(&store::sha256(f.to_string_lossy().to_lowercase().as_bytes())[..6]);
            let (png, ico, key) = (originals.join(&code).with_extension("png"), dir.join(&code).with_extension("ico"), format!("shortcuts|{}", f.display()));
            if !ours(home, &f)? {
                // La primera vez, o el programa se reinstaló y el acceso directo es nuevo.
                fs::OpenOptions::new().write(true).open(&f)?;
                let mut icon = None;
                launch::load_icons(vec![f.to_string_lossy().into()], |_, i| icon = Some(i));
                let Some(icon) = icon else { return Ok(()) };
                art::save_png(&art::plain(&icon), &png)?;
                store.set(&key, hex(&fs::read(&f)?))?;
            }
            let Some(app) = fs::read(&png).ok().and_then(|d| art::picture(&d, 512)) else { return Ok(()) };
            art::save_app(&app, tint, &ico)?;
            desktop::set_shortcut_icon(&f, &ico.to_string_lossy())
        };
        // Uno que falle no impide cambiar los demás.
        if let Err(e) = one() && e.code() == E_ACCESSDENIED {
            denied += 1;
        }
    }
    Ok(denied)
}

/// Los iconos que comparten todos los usuarios. Se enseña con su nombre en cada idioma.
pub const SHARED: &str = "*";

/// Devuelve lo que no se pudo recuperar sin ser administrador.
pub fn restore_icons(home: &Path, store: &mut Originals) -> Result<Vec<String>> {
    let _com = sys::Com::new();
    let mut failed = restore_own_icons(home, store)?;
    restore_shared_icons(store, &mut failed)?;
    desktop::refresh_icons(home);
    Ok(failed)
}

/// Lo que es de esta cuenta y sus accesos directos.
fn restore_own_icons(home: &Path, store: &mut Originals) -> Result<Vec<String>> {
    let mut failed = Vec::new();
    restore_area(store, "icons")?;
    for key in store.keys("folders|") {
        let dir = &key["folders|".len()..];
        match restore_folder(Path::new(dir), store.get(&key).unwrap_or_default()) {
            Ok(()) => store.forget(&key)?,
            Err(_) => failed.push(dir.to_string()),
        }
    }
    for key in store.keys("shortcuts|") {
        let f = Path::new(&key["shortcuts|".len()..]);
        // Si ya no lleva nuestro icono, alguien lo cambió después: se respeta.
        let result = if f.is_file() {
            ours(home, f).and_then(|mine| match unhex(store.get(&key).unwrap_or_default()) {
                Some(bytes) if mine => Ok(fs::write(f, bytes)?),
                _ => Ok(()),
            })
        } else {
            Ok(())
        };
        match result {
            Ok(()) => store.forget(&key)?,
            Err(_) => failed.push(f.display().to_string()),
        }
    }
    Ok(failed)
}

/// Lo de todos los usuarios y lo que venía de la primera Brisa.
fn restore_shared_icons(store: &mut Originals, failed: &mut Vec<String>) -> Result<()> {
    for key in store.keys("earlier|") {
        let f = Path::new(&key["earlier|".len()..]);
        // Solo si sigue tal como lo dejó Brisa.
        let (sum, bytes) = store.get(&key).and_then(|v| v.split_once(':')).unwrap_or_default();
        let result = match (fs::read(f), unhex(bytes)) {
            (Ok(now), Some(bytes)) if hex(&store::sha256(&now)) == sum => fs::write(f, bytes),
            _ => Ok(()),
        };
        match result {
            Ok(()) => store.forget(&key)?,
            Err(_) => failed.push(f.display().to_string()),
        }
    }
    if !store.keys("pc|").is_empty() && restore_area(store, "pc").is_err() {
        failed.push(SHARED.into());
    }
    Ok(())
}

/// Los iconos de Windows que lleva cada carpeta personal, por su número en `imageres.dll`.
const FOLDER_ICONS: [(&str, i32); 6] = [("Escritorio", -183), ("Documentos", -112), ("Descargas", -184), ("Imagenes", -113), ("Musica", -108), ("Videos", -189)];

/// Si la carpeta lleva un icono que no es de Windows.
fn has_foreign_icon(dir: &Path) -> bool {
    let bytes = fs::read(dir.join("desktop.ini")).unwrap_or_default();
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        String::from_utf16_lossy(&bytes[2..].as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(&bytes).into()
    };
    text.to_lowercase().lines().filter_map(|l| l.split_once('=')).any(|(k, v)| ["iconresource", "iconfile"].contains(&k.trim()) && !v.trim().is_empty() && !v.contains(r"\system32\"))
}

/// La carpeta de la primera Brisa, la que no es de Rust.
fn earlier_home(home: &Path) -> PathBuf {
    if sandbox::prefix().is_some() { home.join("anterior") } else { sys::folders().local.join("Brisa") }
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let v = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|b| *b == c)?;
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

/// Quita de los accesos directos los iconos que les puso la primera Brisa. Ella guardó cómo eran: se lee, sin cambiarlo.
/// Si no lo guardó, vuelven a llevar el icono de su programa.
fn undo_earlier(home: &Path, store: &mut Originals, failed: &mut Vec<String>) -> Result<()> {
    let old = earlier_home(home);
    let mark = format!(r"{}\", old.display()).to_lowercase();
    let saved = fs::read_to_string(old.join("valores-originales.txt")).unwrap_or_default();
    let saved: BTreeMap<String, &str> = saved.lines().filter_map(|l| l.strip_prefix("look|atajos|")?.split_once('\t')).map(|(f, v)| (f.to_lowercase(), v)).collect();
    for f in shortcut_dirs(home).iter().flat_map(|d| files(d, &["lnk", "url"])) {
        if !desktop::shortcut_icon(&f).is_ok_and(|i| i.to_lowercase().starts_with(&mark)) {
            continue;
        }
        let key = format!("earlier|{}", f.display());
        let before = saved.get(&f.to_string_lossy().to_lowercase()).and_then(|v| base64(&v.replace("%2B", "+").replace("%2F", "/").replace("%3D", "=")));
        let now = hex(&fs::read(&f)?);
        store.set(&key, format!(":{now}"))?;
        let done = match before {
            Some(bytes) if !bytes.is_empty() => fs::write(&f, bytes).map_err(Into::into),
            _ => desktop::clear_shortcut_icon(&f),
        };
        if done.is_ok() {
            store.set(&key, format!("{}:{now}", hex(&store::sha256(&fs::read(&f)?))))?;
        } else {
            store.forget(&key)?;
            failed.push(f.display().to_string());
        }
    }
    Ok(())
}

/// Los iconos con los que viene Windows: primero deshace lo que cambió Brisa y luego pone los de fábrica en el escritorio y
/// en las carpetas personales. Devuelve lo que no se pudo recuperar sin ser administrador.
pub fn windows_icons(home: &Path, store: &mut Originals) -> Result<Vec<String>> {
    let _com = sys::Com::new();
    let mut failed = restore_own_icons(home, store)?;
    let factory = |class: &str, name: &str, id: i32| {
        windows_registry::LOCAL_MACHINE.open(format!(r"SOFTWARE\Classes\CLSID\{class}\DefaultIcon")).and_then(|k| k.get_string(name)).unwrap_or_else(|_| format!(r"%SystemRoot%\System32\imageres.dll,{id}"))
    };
    for ((_, class), id) in SYSTEM_ICONS.into_iter().zip([-109, -123, -25]) {
        write(store, "icons", &spot(Hive::User, format!(r"{CLASSES}\{class}\DefaultIcon"), ""), |s| s.set_path(&factory(class, "", id)))?;
    }
    let (empty, full) = (factory(BIN, "empty", -55), factory(BIN, "full", -54));
    let now = if sys::recycle_bin().1 > 0 { &full } else { &empty };
    for (name, icon) in [("empty", &empty), ("full", &full), ("", now)] {
        write(store, "icons", &spot(Hive::User, format!(r"{CLASSES}\{BIN}\DefaultIcon"), name), |s| s.set_path(icon))?;
    }
    // Los del panel solo existen en la cuenta si alguien los cambió.
    for (_, class) in PANEL_ICONS {
        let s = panel_icon(class);
        if s.capture()? != ABSENT {
            write(store, "icons", &s, |s| s.restore(ABSENT))?;
        }
    }
    settle(store, "icons")?;
    // Lo que puso otro programa, u otra Brisa, para todas las carpetas y discos.
    let shared = ["3", "4"].map(|n| spot(Hive::Machine, format!(r"{EXPLORER}\Shell Icons"), n)).into_iter()
        .chain(sys::disks().into_iter().map(|d| spot(Hive::Machine, format!(r"{EXPLORER}\DriveIcons\{}\DefaultIcon", d.letter), "")));
    for s in shared {
        let key = format!("pc|lm|{}|{}", s.path, s.name);
        let kept = store.has(&key);
        // Aunque no haya icono puede quedar su clave vacía, que Windows enseña como una hoja en blanco.
        let done = if s.capture()? == ABSENT { s.restore(ABSENT) } else { write(store, "pc", &s, |s| s.restore(ABSENT)) };
        if done.is_err() {
            // Sin permiso no cambió, así que la copia recién hecha sobra.
            if !kept {
                store.forget(&key)?;
            }
            if !failed.iter().any(|f| f == SHARED) {
                failed.push(SHARED.into());
            }
        }
    }
    for (role, dir) in my_folders(home) {
        if let Some((_, id)) = FOLDER_ICONS.iter().find(|f| f.0 == role) && has_foreign_icon(&dir) {
            set_folder(store, &dir, &format!(r"%SystemRoot%\System32\imageres.dll,{id}"))?;
        }
    }
    undo_earlier(home, store, &mut failed)?;
    desktop::refresh_icons(home);
    Ok(failed)
}

// ---------- Colores ----------

const THEME: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// Si Windows está en oscuro y si usa transparencias.
pub fn colours() -> (bool, bool) {
    let get = |n| spot(Hive::User, THEME, n).number().ok().flatten().unwrap_or(1) != 0;
    (!get("AppsUseLightTheme"), get("EnableTransparency"))
}
fn set_theme(store: &mut Originals, names: &[&str], on: bool) -> Result<()> {
    for n in names {
        write(store, "colours", &spot(Hive::User, THEME, n), |s| s.set_number(on.into()))?;
    }
    desktop::theme_changed();
    Ok(())
}
pub fn set_dark(store: &mut Originals, dark: bool) -> Result<()> {
    set_theme(store, &["AppsUseLightTheme", "SystemUsesLightTheme"], !dark)
}
pub fn set_glass(store: &mut Originals, on: bool) -> Result<()> {
    set_theme(store, &["EnableTransparency"], on)
}
pub fn restore_colours(store: &mut Originals) -> Result<()> {
    let r = restore_area(store, "colours");
    desktop::theme_changed();
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::originals::sandbox::Branch;

    fn home(what: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("brisa-{what}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn understands_the_names_people_use() {
        for (n, role) in [("Normal Select", "Arrow"), ("Diagonal_Resize_1", "SizeNWSE"), ("Vertical", "SizeNS"), ("Handwriting", "NWPen"), ("Link Select", "Hand"), ("Precisión", "Crosshair"), ("Working in Background", "AppStarting"), ("Unavailable", "No"), ("Text Select", "IBeam")] {
            assert_eq!(cursor_role(n), Some(role), "{n}");
        }
        assert_eq!(cursor_role("zzz"), None);
        for (n, role) in [("Recycle Bin (full)", "Llena"), ("recycle-empty", "Vacia"), ("My Computer", "Equipo"), ("Downloads", "Descargas"), ("Folder", "Carpeta"), ("Música", "Musica")] {
            assert_eq!(icon_role(n), Some(role), "{n}");
        }
    }

    #[test]
    fn cursors_go_and_come_back() {
        let _b = Branch::new("punteros");
        let home = home("punteros");
        let mut o = Originals::open(&home, "look");
        spot(Hive::User, CURSOR_KEY, "Arrow").set_path(r"%SystemRoot%\cursors\aero_arrow.cur").unwrap();
        let before: Vec<_> = ROLES.iter().chain(&["", "Scheme Source"]).map(|r| spot(Hive::User, CURSOR_KEY, r).capture().unwrap()).collect();
        let mut all = Vec::new();
        cursors(&home, |l| all.push(l));
        println!("{}", all.iter().map(|l| format!("{} ({})", l.name.0, l.previews.len())).collect::<Vec<_>>().join(", "));
        assert!(all.len() >= 8 && all[..6].iter().all(|l| l.previews.len() == 3 && l.files.len() >= 13));
        set_cursors(&mut o, &all[0]).unwrap();
        set_cursors(&mut o, &all[1]).unwrap();
        assert!(spot(Hive::User, CURSOR_KEY, "Arrow").text().unwrap().contains("menta"));
        assert!(changed(&o, Kind::Cursors));
        restore_cursors(&mut o).unwrap();
        assert_eq!(ROLES.iter().chain(&["", "Scheme Source"]).map(|r| spot(Hive::User, CURSOR_KEY, r).capture().unwrap()).collect::<Vec<_>>(), before);
        assert!(!changed(&o, Kind::Cursors));

        // Con otros punteros puestos antes de Brisa, «los de Windows» no son «los míos».
        spot(Hive::User, CURSOR_KEY, "Arrow").set_path(r"C:\otros\flecha.cur").unwrap();
        let mine = spot(Hive::User, CURSOR_KEY, "Arrow").capture().unwrap();
        set_cursors(&mut o, &all[1]).unwrap();
        windows_cursors(&mut o).unwrap();
        for (role, file) in [("Arrow", "aero_arrow.cur"), ("Hand", "aero_link.cur"), ("Wait", "aero_busy.ani")] {
            assert!(spot(Hive::User, CURSOR_KEY, role).text().unwrap().to_lowercase().ends_with(file), "{role}");
        }
        assert_eq!(spot(Hive::User, CURSOR_KEY, "IBeam").text().as_deref(), Some(""));
        assert_eq!(spot(Hive::User, CURSOR_KEY, "Scheme Source").number().unwrap(), Some(2));
        assert!(changed(&o, Kind::Cursors));
        restore_cursors(&mut o).unwrap();
        assert_eq!(spot(Hive::User, CURSOR_KEY, "Arrow").capture().unwrap(), mine);
        // Si ya estaban los de Windows, no hay nada que recuperar.
        windows_cursors(&mut o).unwrap();
        o.keys("cursors|").iter().for_each(|k| o.forget(k).unwrap());
        windows_cursors(&mut o).unwrap();
        assert!(!changed(&o, Kind::Cursors));

        // Un juego descargado, con un .inf que intenta salirse de su carpeta.
        let down = home.join("Descarga").join("Mi juego");
        fs::create_dir_all(&down).unwrap();
        for (from, to) in [("Arrow", "a1"), ("Hand", "Link Select"), ("SizeNS", "raro")] {
            fs::copy(home.join("cursors").join("cobre").join(from).with_extension("cur"), down.join(to).with_extension("cur")).unwrap();
        }
        fs::write(down.join("install.inf"), "[Strings]\r\npointer = \"a1.cur\"\r\nvert = \"..\\..\\raro.cur\"\r\nhelp = \"C:\\Windows\\no.cur\"\r\n").unwrap();
        let id = import_cursors(&home, &down).unwrap();
        fs::remove_dir_all(&down).unwrap();
        let mut mine = None;
        cursors(&home, |l| if l.id == id { mine = Some(l) });
        let mine = mine.expect("aparece en la lista");
        assert!(["Arrow", "Hand", "SizeNS"].iter().all(|r| mine.files[*r].contains("mine-cursors")));
        assert!(import_cursors(&home, &home).is_err());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn icons_go_and_come_back() {
        let _b = Branch::new("iconos");
        let _com = sys::Com::new();
        let home = home("iconos");
        let mut o = Originals::open(&home, "look");
        // Carpetas y accesos directos inventados.
        let (desk, music) = (home.join("caja").join("Escritorio"), home.join("caja").join("Musica"));
        fs::create_dir_all(&desk).unwrap();
        fs::create_dir_all(&music).unwrap();
        let ini = "[.ShellClassInfo]\r\nLocalizedResourceName=@shell32.dll,-21790\r\nIconResource=C:\\viejo.dll,3\r\nInfoTip=ñ\r\n";
        let ini: Vec<u8> = [0xff, 0xfe].into_iter().chain(ini.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        fs::write(music.join("desktop.ini"), &ini).unwrap();
        let url = b"[InternetShortcut]\r\nURL=https://example.com/\r\nIconFile=C:\\Windows\\explorer.exe\r\nIconIndex=0\r\n[Otra]\r\na=1\r\n";
        fs::write(desk.join("web.url"), url).unwrap();
        crate::leftovers::make_shortcut(&desk.join("programa.lnk").to_string_lossy(), &sys::folders().system32.join("notepad.exe").to_string_lossy());
        let lnk = fs::read(desk.join("programa.lnk")).unwrap();

        let mut all = Vec::new();
        icons(&home, |l| all.push(l));
        assert!(all.len() == 2 && all.iter().all(|l| l.previews.len() == 3 && l.files.len() == 13));
        let everything = Scope { folders: true, shortcuts: true, pc: true };
        assert_eq!(set_icons(&home, &mut o, &all[0], everything).unwrap(), 0);
        assert_eq!(set_icons(&home, &mut o, &all[1], everything).unwrap(), 0);
        let text = |f: PathBuf| { let b = fs::read(f).unwrap(); if b.starts_with(&[0xff, 0xfe]) { String::from_utf16_lossy(&b[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(&b).into() } };
        let now = text(music.join("desktop.ini"));
        assert!(now.contains(r"icons\grafito\Musica.ico,0") && now.contains("InfoTip=ñ") && now.contains("LocalizedResourceName") && !now.contains("viejo"), "{now}");
        assert!(text(desk.join("desktop.ini")).contains(r"grafito\Escritorio.ico,0"));
        for (role, class) in PANEL_ICONS {
            assert!(panel_icon(class).text().unwrap().ends_with(&format!(r"grafito\{role}.ico,0")), "{role}");
        }
        let none_in_panel = || PANEL_ICONS.iter().all(|(_, c)| panel_icon(c).capture().unwrap() == ABSENT);
        assert!(ours(&home, &desk.join("web.url")).unwrap() && ours(&home, &desk.join("programa.lnk")).unwrap());
        assert_eq!(sys::shortcut_target(&desk.join("programa.lnk").to_string_lossy()).unwrap().to_lowercase(), sys::folders().system32.join("notepad.exe").to_string_lossy().to_lowercase());
        assert!(text(desk.join("web.url")).contains("URL=https://example.com/"));

        let mut o = Originals::open(&home, "look");
        assert!(restore_icons(&home, &mut o).unwrap().is_empty());
        assert_eq!(fs::read(music.join("desktop.ini")).unwrap(), ini);
        assert!(!desk.join("desktop.ini").exists());
        assert_eq!(fs::read(desk.join("web.url")).unwrap(), url);
        assert_eq!(fs::read(desk.join("programa.lnk")).unwrap(), lnk);
        assert_eq!(fs::metadata(&music).unwrap().file_attributes() & 1, 0);
        assert_eq!(spot(Hive::User, format!(r"{CLASSES}\{BIN}\DefaultIcon"), "full").capture().unwrap(), "absent");
        assert!(none_in_panel() && !changed(&o, Kind::Icons));

        // Con iconos ajenos puestos antes de Brisa: los de Windows en su sitio, y los ajenos se pueden recuperar.
        let every = spot(Hive::Machine, format!(r"{EXPLORER}\Shell Icons"), "3");
        every.set_text(r"C:\otros\carpeta.ico,0").unwrap();
        let computer = spot(Hive::User, format!(r"{CLASSES}\{}\DefaultIcon", SYSTEM_ICONS[0].1), "");
        computer.set_path(r"C:\otros\equipo.ico,0").unwrap();
        let videos = panel_icon(PANEL_ICONS[9].1);
        videos.set_path(r"C:\otros\videos.ico,0").unwrap();
        set_icons(&home, &mut o, &all[0], everything).unwrap();
        assert!(windows_icons(&home, &mut o).unwrap().is_empty());
        assert!(computer.text().unwrap().to_lowercase().ends_with("imageres.dll,-109"));
        assert_eq!(every.capture().unwrap(), ABSENT);
        assert!(none_in_panel());
        assert!(spot(Hive::User, format!(r"{CLASSES}\{BIN}\DefaultIcon"), "full").text().unwrap().ends_with("imageres.dll,-54"));
        let now = text(music.join("desktop.ini"));
        assert!(now.contains("imageres.dll,-108") && now.contains("InfoTip=ñ") && !now.contains("viejo"), "{now}");
        assert!(!desk.join("desktop.ini").exists());
        assert_eq!(fs::read(desk.join("programa.lnk")).unwrap(), lnk);
        assert!(changed(&o, Kind::Icons));
        assert!(restore_icons(&home, &mut o).unwrap().is_empty());
        assert_eq!(computer.text().as_deref(), Some(r"C:\otros\equipo.ico,0"));
        assert_eq!(every.text().as_deref(), Some(r"C:\otros\carpeta.ico,0"));
        assert_eq!(videos.text().as_deref(), Some(r"C:\otros\videos.ico,0"));
        assert_eq!(fs::read(music.join("desktop.ini")).unwrap(), ini);

        // Accesos directos con iconos de la primera Brisa: uno con su copia y otro sin ella.
        let earlier = earlier_home(&home);
        fs::create_dir_all(&earlier).unwrap();
        let tile = earlier.join("a.ico").to_string_lossy().to_string();
        let (web, app) = (desk.join("web.url"), desk.join("programa.lnk"));
        desktop::set_shortcut_icon(&web, &tile).unwrap();
        desktop::set_shortcut_icon(&app, &tile).unwrap();
        let tiled = [fs::read(&web).unwrap(), fs::read(&app).unwrap()];
        // Lo mismo que `url`, tal como lo guarda ella.
        let copy = "W0ludGVybmV0U2hvcnRjdXRdDQpVUkw9aHR0cHM6Ly9leGFtcGxlLmNvbS8NCkljb25GaWxlPUM6XFdpbmRvd3NcZXhwbG9yZXIuZXhlDQpJY29uSW5kZXg9MA0KW090cmFdDQphPTENCg%3D%3D";
        fs::write(earlier.join("valores-originales.txt"), format!("reg|x|y\tabsent\r\nlook|atajos|{}\t{copy}\r\n", web.display())).unwrap();
        assert!(windows_icons(&home, &mut o).unwrap().is_empty());
        assert_eq!(fs::read(&web).unwrap(), url);
        assert_eq!(desktop::shortcut_icon(&app).unwrap(), "");
        assert_eq!(sys::shortcut_target(&app.to_string_lossy()).unwrap().to_lowercase(), sys::folders().system32.join("notepad.exe").to_string_lossy().to_lowercase());
        // Pulsarlo otra vez no cambia nada, y «Recuperar lo mío» los devuelve.
        assert!(windows_icons(&home, &mut o).unwrap().is_empty());
        assert_eq!(fs::read(&web).unwrap(), url);
        assert!(restore_icons(&home, &mut o).unwrap().is_empty());
        assert_eq!([fs::read(&web).unwrap(), fs::read(&app).unwrap()], tiled);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn wallpaper_and_colours() {
        let _b = Branch::new("fondo");
        let home = home("fondo");
        let mut o = Originals::open(&home, "look");
        let mut all = Vec::new();
        wallpapers(&home, |l| all.push(l));
        assert_eq!(all.len(), 7);
        set_wallpaper(&home, &mut o, &all[0]).unwrap();
        let file = home.join("wallpapers").join("cobre.png");
        assert!(file.is_file() && desktop::LOG.lock().unwrap().contains(&format!("fondo {}", file.display())));
        assert!(restore_wallpaper(&mut o).unwrap().is_empty() && !changed(&o, Kind::Wallpaper));
        assert_eq!(colours(), (false, true));
        set_dark(&mut o, true).unwrap();
        set_glass(&mut o, false).unwrap();
        assert_eq!(colours(), (true, false));
        restore_colours(&mut o).unwrap();
        assert_eq!(colours(), (false, true));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn no_thumbnails_as_wallpapers() {
        let dir = home("miniaturas");
        let (uno, large) = (dir.join("Wallpaper").join("Uno"), dir.join(r"4K\Wallpaper\Uno"));
        fs::create_dir_all(&uno).unwrap();
        fs::create_dir_all(&large).unwrap();
        for (name, w, h) in [("a-pequeña", 280, 175), ("b-grande", 1920, 1080), ("c-estrecha", 1920, 400)] {
            art::save_png(&Pixels::new(w, h), &uno.join(format!("{name}.jpg"))).unwrap();
        }
        fs::write(uno.join("rota.jpg"), "x").unwrap();
        assert_eq!(windows_photos(&dir, (1920, 1080)), [uno.join("b-grande.jpg")]);
        for (w, h) in [(1366, 768), (3840, 2160)] {
            art::save_png(&Pixels::new(w, h), &large.join(format!("b-grande_{w}x{h}.jpg"))).unwrap();
        }
        assert_eq!(windows_photos(&dir, (3840, 2160)), [large.join("b-grande_3840x2160.jpg")], "en una pantalla 4K, la de 4K");
        fs::remove_dir_all(dir).unwrap();
        // Las de este Windows, de verdad.
        for f in windows_photos(&sys::folders().windows.join("Web"), (1920, 1080)) {
            println!("fondo de Windows: {}", f.display());
            assert!(!f.ends_with(r"Spotlight\img50.jpg"));
        }
    }

    /// Solo lee el escritorio de verdad.
    #[test]
    fn reads_the_real_desktop() {
        let _com = sys::Com::new();
        let now = desktop::capture_wallpaper().unwrap();
        assert!(now.lines().count() > 1, "{now}");
        assert_eq!(sys::icon_folders().len(), 6);
        assert!(!sys::own_processes("explorer.exe").is_empty());
    }
}
