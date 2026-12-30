//! La tienda: juegos de punteros e iconos con licencia abierta y fotos de Wikimedia Commons.
//! Cada archivo se baja de la página de su autor. Solo se guardan imágenes y punteros: nunca se extrae ni se ejecuta un programa.

use crate::{art, desktop::failure, launch::Icon as Pixels, originals::{hex, write_whole}};
use regex_lite::Regex;
use std::{ffi::c_void, fs, io::{Read, Write}, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicU32, Ordering}}, time::Duration};
use windows::{
    Data::Json::{JsonObject, JsonValueType},
    Win32::{
        Networking::WinHttp::*,
        Security::Cryptography::{BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHash, BCryptHashData},
    },
    core::{HSTRING, PCWSTR, PWSTR, Result, w},
};

const MB: usize = 1 << 20;
const HOSTS: [&str; 8] = [
    "github.com", "api.github.com", "raw.githubusercontent.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com",
    "commons.wikimedia.org", "upload.wikimedia.org", "thumb.wikimedia.org",
];

/// Por qué no se pudo descargar, para contarlo en el idioma de la persona.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// El sitio pide esperar tantos segundos.
    Busy(u32),
    Offline,
    Gone,
    Status(u32),
    /// No es lo que se esperaba; no se guardó nada.
    Unexpected,
    Disk(String),
}
type Got<T> = std::result::Result<T, Trouble>;
impl From<windows::core::Error> for Trouble {
    fn from(e: windows::core::Error) -> Self {
        Trouble::Disk(e.message())
    }
}
impl From<std::io::Error> for Trouble {
    fn from(e: std::io::Error) -> Self {
        Trouble::Disk(e.to_string())
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    // Con un algoritmo fijo y un hueco del tamaño justo no puede fallar.
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    out
}

/// La huella de algo que no cabe en memoria.
pub fn sha256_of(from: &mut impl Read) -> Got<[u8; 32]> {
    struct Hash(BCRYPT_HASH_HANDLE);
    impl Drop for Hash {
        fn drop(&mut self) {
            let _ = unsafe { BCryptDestroyHash(self.0) };
        }
    }
    let bad = |_| Trouble::Unexpected;
    let mut hash = Hash(BCRYPT_HASH_HANDLE::default());
    unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash.0, None, None, 0) }.ok().map_err(bad)?;
    let (mut part, mut out) = (vec![0u8; MB], [0u8; 32]);
    loop {
        let n = from.read(&mut part)?;
        if n == 0 {
            break;
        }
        unsafe { BCryptHashData(hash.0, &part[..n], 0) }.ok().map_err(bad)?;
    }
    unsafe { BCryptFinishHash(hash.0, &mut out, 0) }.ok().map_err(bad)?;
    Ok(out)
}

// ---------- Descargas ----------

/// Separa una dirección si es de un sitio conocido, por https y sin nada raro.
fn known(url: &str) -> Option<(&str, &str)> {
    known_in(url, &HOSTS)
}
/// Un sitio que empieza por punto vale para cualquiera de sus servidores.
pub fn known_in<'a>(url: &'a str, hosts: &[&str]) -> Option<(&'a str, &'a str)> {
    let rest = url.strip_prefix("https://")?;
    let at = rest.find('/').unwrap_or(rest.len());
    let (host, path) = rest.split_at(at);
    let ours = |h: &&str| if h.starts_with('.') { host.strip_suffix(*h).is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) } else { host == *h };
    (hosts.iter().any(ours) && path.bytes().all(|b| b.is_ascii_graphic())).then_some((host, if path.is_empty() { "/" } else { path }))
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}
fn handle(h: *mut c_void) -> Got<Handle> {
    if h.is_null() { Err(Trouble::Offline) } else { Ok(Handle(h)) }
}

/// Una petición por https con la red de Windows, que ya conoce el proxy y los certificados del equipo.
fn once(hosts: &[&str], url: &str, max: usize) -> Got<Vec<u8>> {
    let mut out = Vec::new();
    stream(hosts, url, max as u64, |part, _| { out.extend(part); Ok(true) })?;
    Ok(out)
}
/// Entrega lo que llega por partes, con el tamaño total si el sitio lo dice. Devuelve si llegó hasta el final.
fn stream(hosts: &[&str], url: &str, max: u64, mut take: impl FnMut(&[u8], u64) -> Got<bool>) -> Got<bool> {
    let mut url = url.to_string();
    for _ in 0..5 {
        // Cada redirección se comprueba también.
        let (host, path) = known_in(&url, hosts).ok_or(Trouble::Unexpected)?;
        let offline = |_| Trouble::Offline;
        unsafe {
            let agent = HSTRING::from(concat!("Brisa/", env!("CARGO_PKG_VERSION"), " (Windows desktop app)"));
            let session = handle(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
            WinHttpSetTimeouts(session.0, 10000, 15000, 20000, 20000).map_err(offline)?;
            let connection = handle(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
            let request = handle(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(path), None, None, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
            let none = (WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES).to_le_bytes();
            WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&none)).map_err(offline)?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(offline)?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(offline)?;
            let header = |what: u32| {
                let (mut text, mut n) = ([0u16; 4096], 8192);
                WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some(text.as_mut_ptr() as _), &mut n, std::ptr::null_mut()).ok()?;
                Some(PWSTR(text.as_mut_ptr()).to_string().unwrap_or_default())
            };
            match header(WINHTTP_QUERY_STATUS_CODE).and_then(|s| s.parse().ok()).unwrap_or(0) {
                200 => {}
                300..=399 => {
                    let to = header(WINHTTP_QUERY_LOCATION).ok_or(Trouble::Unexpected)?;
                    url = if to.starts_with('/') { format!("https://{host}{to}") } else { to };
                    continue;
                }
                404 | 410 => return Err(Trouble::Gone),
                429 | 503 => return Err(Trouble::Busy(header(WINHTTP_QUERY_RETRY_AFTER).and_then(|s| s.parse().ok()).unwrap_or(5))),
                n => return Err(Trouble::Status(n)),
            }
            let all: u64 = header(WINHTTP_QUERY_CONTENT_LENGTH).and_then(|s| s.parse().ok()).unwrap_or(0);
            let (mut got, mut part) = (0u64, vec![0u8; 64 << 10]);
            loop {
                let mut n = 0;
                WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut n).map_err(offline)?;
                if n == 0 {
                    // Una conexión que se corta también acaba en cero.
                    return if all != 0 && got != all { Err(Trouble::Offline) } else { Ok(true) };
                }
                got += u64::from(n);
                if got > max {
                    return Err(Trouble::Unexpected);
                }
                if !take(&part[..n as usize], all)? {
                    return Ok(false);
                }
            }
        }
    }
    Err(Trouble::Unexpected)
}

/// Respeta la espera que pide el sitio, como mucho tres veces. Si es larga, avisa en vez de esperar.
pub fn fetch(url: &str, max: usize) -> Got<Vec<u8>> {
    fetch_from(&HOSTS, url, max)
}
pub fn fetch_from(hosts: &[&str], url: &str, max: usize) -> Got<Vec<u8>> {
    patient(|| once(hosts, url, max), std::thread::sleep)
}
/// Guarda algo grande mientras llega. `step` recibe lo que va y el total, y devuelve si hay que seguir.
/// Si se detiene o falla, no deja nada a medias. Devuelve si se guardó entero.
pub fn save(hosts: &[&str], url: &str, to: &Path, max: u64, mut step: impl FnMut(u64, u64) -> bool) -> Got<bool> {
    let mut file = std::io::BufWriter::with_capacity(MB, fs::File::create(to)?);
    let mut got = 0;
    let done = stream(hosts, url, max, |part, all| {
        file.write_all(part)?;
        got += part.len() as u64;
        Ok(step(got, all))
    });
    let done = done.and_then(|whole| { file.flush()?; Ok(whole) });
    drop(file);
    if !matches!(done, Ok(true)) {
        let _ = fs::remove_file(to);
    }
    done
}
fn patient(mut get: impl FnMut() -> Got<Vec<u8>>, wait: impl Fn(Duration)) -> Got<Vec<u8>> {
    let mut attempt = 0;
    loop {
        match get() {
            Err(Trouble::Busy(s)) if attempt < 3 && s <= 15 => {
                attempt += 1;
                wait(Duration::from_secs(u64::from(s.max(1) + attempt)));
            }
            r => return r,
        }
    }
}

/// Mira el contenido, no el nombre.
fn type_of(b: &[u8]) -> Option<&'static str> {
    let at = |i: usize, s: &[u8]| b.get(i..i + s.len()) == Some(s);
    match () {
        () if at(0, b"\x89PNG\r\n") => Some("png"),
        () if at(0, b"\xff\xd8\xff") => Some("jpg"),
        () if at(0, b"RIFF") && at(8, b"ACON") => Some("ani"),
        () if at(0, &[0, 0, 2, 0]) => Some("cur"),
        () if at(0, &[0, 0, 1, 0]) => Some("ico"),
        () if b.windows(4).take(4096).any(|w| w == b"<svg") => Some("svg"),
        () => None,
    }
}

// ---------- Juegos de punteros e iconos ----------

struct Source {
    role: &'static str,
    url: &'static str,
    sha: &'static str,
    size: usize,
}

pub struct Pack {
    pub id: String,
    /// `cursor` o `icono`.
    pub kind: &'static str,
    pub name: (String, String),
    pub author: &'static str,
    pub license: &'static str,
    pub page: &'static str,
    files: Vec<Source>,
}

impl Pack {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size as u64).sum()
    }
}

pub fn packs() -> Vec<Pack> {
    let mut list: Vec<Pack> = Vec::new();
    for l in include_str!("store.txt").lines() {
        let c: Vec<&'static str> = l.trim_start_matches('#').split('|').collect();
        if l.starts_with('#') {
            list.push(Pack { id: c[0].into(), kind: c[1], name: (c[2].into(), c[3].into()), author: c[4], license: c[5], page: c[6], files: vec![] });
        } else if let (Some(p), [role, url, sha, size]) = (list.last_mut(), c.as_slice()) {
            p.files.push(Source { role, url, sha, size: size.parse().unwrap_or(0) });
        }
    }
    list
}

/// Una fila por juego, en el mismo orden que la lista.
pub fn previews() -> Vec<Pixels> {
    const ROW: usize = 60;
    let Some(sheet) = art::picture(include_bytes!("store.png"), u32::MAX) else { return vec![] };
    let w = sheet.width();
    sheet.as_slice().chunks_exact(w as usize * ROW).map(|row| {
        let mut p = Pixels::new(w, ROW as u32);
        p.make_mut_slice().copy_from_slice(row);
        p
    }).collect()
}

pub fn pack_dir(home: &Path, id: &str) -> PathBuf {
    home.join("store").join(id)
}

/// Se prepara en una carpeta aparte: si algo falla, no queda un juego a medias.
pub fn install_pack(home: &Path, pack: &Pack) -> Got<()> {
    let dir = pack_dir(home, &pack.id);
    if dir.is_dir() {
        return Ok(());
    }
    let new = dir.with_extension("nuevo");
    let _ = fs::remove_dir_all(&new);
    fs::create_dir_all(&new)?;
    let r = prepare(pack, &new).and_then(|()| Ok(fs::rename(&new, &dir)?));
    if r.is_err() {
        let _ = fs::remove_dir_all(&new);
    }
    r
}

fn prepare(pack: &Pack, dir: &Path) -> Got<()> {
    for f in &pack.files {
        let data = fetch(f.url, f.size)?;
        // La huella es la del archivo que se revisó para la tienda.
        if hex(&sha256(&data)) != f.sha {
            return Err(Trouble::Unexpected);
        }
        if pack.kind == "cursor" {
            extract_cursors(&data, dir)?;
            continue;
        }
        let to = dir.join(format!("{}.ico", f.role));
        match type_of(&data) {
            Some("ico") => fs::write(to, data)?,
            Some("png") => art::save_picture(&art::picture(&data, 1024).ok_or(Trouble::Unexpected)?, &to)?,
            Some("svg") => art::save_vector(&String::from_utf8_lossy(&data), &to)?,
            _ => return Err(Trouble::Unexpected),
        }
    }
    Ok(fs::write(dir.join("credits.txt"), format!("{}\r\n{}\r\n{}\r\n{}\r\n", pack.name.1, pack.author, pack.license, pack.page))?)
}

/// Nombre del archivo en los juegos de ful1e5 y para qué lo usa Windows.
fn cursor_file(name: &str) -> Option<&'static str> {
    Some(match name {
        "pointer" | "default" => "Arrow",
        "help" => "Help",
        "work" => "AppStarting",
        "busy" => "Wait",
        "cross" => "Crosshair",
        "text" | "ibeam" => "IBeam",
        "handwriting" => "NWPen",
        "unavailable" | "unavailiable" => "No",
        "vert" | "vertical" => "SizeNS",
        "horz" | "horizontal" => "SizeWE",
        "dgn1" | "dng1" | "diagonal_1" => "SizeNWSE",
        "dgn2" | "dng2" | "diagonal_2" => "SizeNESW",
        "move" => "SizeAll",
        "alternate" => "UpArrow",
        "link" => "Hand",
        "pin" => "Pin",
        "person" => "Person",
        _ => return None,
    })
}

fn extract_cursors(zip: &[u8], dir: &Path) -> Got<()> {
    let wanted = Regex::new(r"(?i)(?:^|[/\\])[^/\\]*-Regular-Windows[/\\]([\w\-]+)\.(?:cur|ani)$").expect("expresión válida");
    let mut arrow = false;
    for e in entries(zip).ok_or(Trouble::Unexpected)? {
        let Some(role) = wanted.captures(&e.name).and_then(|m| cursor_file(&m[1].to_lowercase())) else { continue };
        let data = e.read(zip, 8 * MB).ok_or(Trouble::Unexpected)?;
        let kind = type_of(&data).filter(|t| ["cur", "ani"].contains(t)).ok_or(Trouble::Unexpected)?;
        // El nombre lo pone Brisa; el del zip nunca se usa como ruta.
        fs::write(dir.join(format!("{role}.{kind}")), data)?;
        arrow |= role == "Arrow";
    }
    if arrow { Ok(()) } else { Err(Trouble::Unexpected) }
}

// ---------- Leer un zip ----------

struct Entry {
    name: String,
    method: u16,
    packed: usize,
    size: usize,
    at: usize,
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?).into())
}
fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn entries(zip: &[u8]) -> Option<Vec<Entry>> {
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let (count, mut at) = (u16_at(zip, end + 10)?, u32_at(zip, end + 16)?);
    let mut list = Vec::new();
    for _ in 0..count {
        if zip.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let name = u16_at(zip, at + 28)?;
        list.push(Entry {
            name: String::from_utf8_lossy(zip.get(at + 46..at + 46 + name)?).into(),
            method: u16_at(zip, at + 10)? as u16,
            packed: u32_at(zip, at + 20)?,
            size: u32_at(zip, at + 24)?,
            at: u32_at(zip, at + 42)?,
        });
        at += 46 + name + u16_at(zip, at + 30)? + u16_at(zip, at + 32)?;
    }
    Some(list)
}

impl Entry {
    fn read(&self, zip: &[u8], max: usize) -> Option<Vec<u8>> {
        if self.size > max || zip.get(self.at..self.at + 4)? != b"PK\x03\x04" {
            return None;
        }
        let start = self.at + 30 + u16_at(zip, self.at + 26)? + u16_at(zip, self.at + 28)?;
        let data = zip.get(start..start.checked_add(self.packed)?)?;
        let out = match self.method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, self.size).ok()?,
            _ => return None,
        };
        (out.len() == self.size).then_some(out)
    }
}

// ---------- Fotos destacadas de Wikimedia Commons ----------

pub const TOPICS: [((&str, &str), &str); 6] = [
    (("Paisajes", "Landscapes"), "mountain landscape"), (("Bosques", "Forests"), "forest"), (("Mar", "Sea"), "beach OR coast"),
    (("Espacio", "Space"), "nebula OR galaxy"), (("Ciudades", "Cities"), "skyline OR cityscape"), (("Aves", "Birds"), "bird"),
];

#[derive(Clone, Debug)]
pub struct Photo {
    pub id: String,
    pub name: String,
    pub author: String,
    pub license: String,
    pub page: String,
    thumb: String,
    full: String,
}

/// Las primeras fotos de cada tema vienen elegidas en Brisa: el buscador de Commons falla a ratos y dejaba temas vacíos.
pub fn chosen(topic: usize) -> Vec<Photo> {
    let list = include_str!("photos.txt").split('#').nth(topic + 1).unwrap_or_default();
    list.lines().skip(1).filter_map(|l| {
        let [title, author, license, path] = l.split('|').collect::<Vec<_>>().try_into().ok()?;
        let (_, file) = path.rsplit_once('/')?;
        let at = |n: u32| format!("https://thumb.wikimedia.org/wikipedia/commons/thumb/{path}/{n}px-{file}");
        Some(Photo {
            id: format!("File:{title}"), name: name_of(title), author: author.into(), license: license.into(),
            page: format!("https://commons.wikimedia.org/wiki/File:{file}"), thumb: at(500), full: at(3840),
        })
    }).collect()
}
/// Por dónde sigue el buscador después de las elegidas.
pub const AFTER_CHOSEN: u32 = 60;

fn name_of(title: &str) -> String {
    title.rsplit_once('.').map_or(title, |x| x.0).replace('_', " ")
}

const API: &str = "https://commons.wikimedia.org/w/api.php?action=query&format=json&formatversion=2&prop=imageinfo&iiprop=url%7Csize%7Cextmetadata&iiextmetadatafilter=LicenseShortName%7CArtist&iiurlwidth=500&generator=search&gsrnamespace=6&gsrlimit=30";

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Una página de fotos y dónde empieza la siguiente, si hay más.
pub fn photos(words: &str, from: u32) -> Got<(Vec<Photo>, Option<u32>)> {
    let search = format!(r#"incategory:"Featured pictures on Wikimedia Commons" filemime:jpeg filew:>3840 {words}"#);
    let url = format!("{API}&gsroffset={from}&gsrsearch={}", encode(&search));
    for attempt in 1.. {
        let text = String::from_utf8(fetch(&url, 8 * MB)?).map_err(|_| Trouble::Unexpected)?;
        let j = JsonObject::Parse(&HSTRING::from(text)).map_err(|_| Trouble::Unexpected)?;
        if !j.HasKey(&"error".into())? {
            return read_photos(&j).map_err(|_| Trouble::Unexpected);
        }
        if attempt == 5 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1200 * attempt));
    }
    Err(Trouble::Busy(5))
}

fn read_photos(j: &JsonObject) -> Result<(Vec<Photo>, Option<u32>)> {
    let key = |s: &str| HSTRING::from(s);
    let next = j.GetNamedObject(&key("continue")).and_then(|c| c.GetNamedNumber(&key("gsroffset"))).ok().map(|n| n as u32);
    let Ok(pages) = j.GetNamedObject(&key("query")).and_then(|q| q.GetNamedArray(&key("pages"))) else { return Ok((vec![], None)) };
    let mut list = Vec::new();
    for i in 0..pages.Size()? {
        let p = pages.GetObjectAt(i)?;
        // Una foto con datos raros se salta sin perder las demás.
        if let Ok(Some(photo)) = read_photo(&p) {
            list.push((p.GetNamedNumberOrDefault(&key("index"), 0.0)? as u32, photo));
        }
    }
    list.sort_by_key(|p| p.0);
    Ok((list.into_iter().map(|p| p.1).collect(), next))
}

fn read_photo(p: &JsonObject) -> Result<Option<Photo>> {
    let key = |s: &str| HSTRING::from(s);
    let i = p.GetNamedArray(&key("imageinfo"))?.GetObjectAt(0)?;
    let (w, h) = (i.GetNamedNumber(&key("width"))?, i.GetNamedNumber(&key("height"))?);
    let meta = |name: &str| -> String {
        let value = || -> Result<String> {
            let v = i.GetNamedObject(&key("extmetadata"))?.GetNamedObject(&key(name))?.GetNamedValue(&key("value"))?;
            Ok(if v.ValueType()? == JsonValueType::String { v.GetString()?.to_string() } else { v.Stringify()?.to_string() })
        };
        plain(&value().unwrap_or_default())
    };
    // Las direcciones traen etiquetas de seguimiento; se quitan.
    let url = |name: &str| -> Result<String> { Ok(i.GetNamedString(&key(name))?.to_string().split('?').next().unwrap_or_default().to_string()) };
    let license = meta("LicenseShortName");
    let free = ["cc0", "cc by", "public domain"].iter().any(|l| license.to_lowercase().starts_with(l));
    let thumb = url("thumburl")?;
    // La versión de 3840 píxeles está junto a la miniatura: no hace falta otra consulta por foto.
    // Los originales no se piden nunca; Wikimedia bloquea unos minutos a quien baja varios.
    if !(1.3..=2.4).contains(&(w / h)) || w <= 3840.0 || !free || !thumb.contains("/500px-") || known(&thumb).is_none() {
        return Ok(None);
    }
    let id = p.GetNamedString(&key("title"))?.to_string();
    let name = name_of(id.split_once(':').map_or(id.as_str(), |x| x.1));
    let mut author = meta("Artist");
    if author.chars().count() > 60 {
        author = author.chars().take(57).collect::<String>() + "…";
    }
    Ok(Some(Photo { name, author, license, page: url("descriptionurl")?, full: thumb.replace("/500px-", "/3840px-"), thumb, id }))
}

/// Quita las etiquetas y los códigos de HTML.
fn plain(html: &str) -> String {
    let mut s = Regex::new("<[^>]*>").expect("expresión válida").replace_all(html, " ").to_string();
    for (code, c) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#039;", "'"), ("&#39;", "'"), ("&nbsp;", " "), ("&#160;", " "), ("&amp;", "&")] {
        s = s.replace(code, c);
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Entrega cada miniatura en cuanto llega. De tres en tres, para no molestar al sitio.
/// Las que fallan se piden otra vez al final; devuelve por qué falta alguna. `wanted` dice si todavía hacen falta.
pub fn load_thumbs(list: &[Photo], wanted: impl Fn() -> bool + Sync, ready: impl Fn(&Photo, Pixels) + Sync) -> Option<Trouble> {
    deliver(list, |p| art::picture(&fetch(&p.thumb, 3 * MB)?, 500).ok_or(Trouble::Unexpected), Duration::from_secs(2), wanted, ready)
}
fn deliver<T: Sync, R>(list: &[T], get: impl Fn(&T) -> Got<R> + Sync, rest: Duration, wanted: impl Fn() -> bool + Sync, ready: impl Fn(&T, R) + Sync) -> Option<Trouble> {
    let (mut left, mut why): (Vec<&T>, _) = (list.iter().collect(), None);
    for turn in 0..3 {
        if left.is_empty() || !wanted() {
            return None;
        }
        std::thread::sleep(rest * turn);
        let (next, failed) = (AtomicU32::new(0), Mutex::new(Vec::new()));
        std::thread::scope(|t| {
            for _ in 0..3 {
                t.spawn(|| {
                    while let Some(&p) = left.get(next.fetch_add(1, Ordering::Relaxed) as usize).filter(|_| wanted()) {
                        match get(p) {
                            Ok(r) => ready(p, r),
                            Err(e) => failed.lock().unwrap().push((p, e)),
                        }
                    }
                });
            }
        });
        let failed = failed.into_inner().unwrap();
        why = failed.first().map(|f| f.1.clone());
        left = failed.into_iter().map(|f| f.0).collect();
    }
    why.filter(|_| wanted())
}

pub fn photos_dir(home: &Path) -> PathBuf {
    home.join("store").join("photos")
}
pub fn photo_file(home: &Path, p: &Photo) -> PathBuf {
    let name: String = p.name.chars().filter(|c| c.is_alphanumeric() || " -".contains(*c)).take(60).collect();
    photos_dir(home).join(format!("{} {}.jpg", name.trim(), hex(&sha256(p.id.as_bytes())[..4])).trim())
}

pub fn install_photo(home: &Path, p: &Photo) -> Got<PathBuf> {
    let file = photo_file(home, p);
    if file.is_file() {
        return Ok(file);
    }
    let data = fetch(&p.full, 60 * MB)?;
    if type_of(&data) != Some("jpg") || art::picture(&data, 64).is_none() {
        return Err(Trouble::Unexpected);
    }
    write_whole(&file, &data)?;
    let credits = photos_dir(home).join("credits.txt");
    let old = fs::read_to_string(&credits).unwrap_or_default();
    let line = format!("{}\r\n  {}. {}. {}. {}\r\n", file.file_name().unwrap_or_default().to_string_lossy(), p.name, p.author, p.license, p.page);
    write_whole(&credits, (old + &line).as_bytes()).map_err(|e| failure(&e.message()))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_places() {
        assert_eq!(known("https://github.com/a?b=1"), Some(("github.com", "/a?b=1")));
        for bad in ["http://github.com/a", "https://github.com.malo.es/a", "https://github.com:81/a", "https://yo@github.com/a", "https://malo.es/github.com", "https://github.com/a b", "file:///c:/x"] {
            assert!(known(bad).is_none(), "{bad}");
        }
        let all = packs();
        assert_eq!((all.len(), previews().len()), (30, 30));
        assert!(all.iter().all(|p| !p.files.is_empty() && p.files.iter().all(|f| known(f.url).is_some() && f.sha.len() == 64 && f.size > 0)));
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn waits_when_asked() {
        let waited = std::cell::RefCell::new(vec![]);
        let run = |answers: Vec<Got<Vec<u8>>>| { let mut a = answers.into_iter(); patient(move || a.next().unwrap(), |d| waited.borrow_mut().push(d.as_secs())) };
        assert_eq!(run(vec![Err(Trouble::Busy(2)), Ok(vec![1])]), Ok(vec![1]));
        assert_eq!(run(vec![Err(Trouble::Busy(600))]), Err(Trouble::Busy(600)));
        assert_eq!(run(vec![Err(Trouble::Busy(1)); 4]), Err(Trouble::Busy(1)));
        assert_eq!(*waited.borrow(), [3, 2, 3, 4]);
    }

    /// Un zip pequeño hecho aquí, con lo justo.
    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut list) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let (at, packed) = (out.len() as u32, miniz_oxide::deflate::compress_to_vec(data, 6));
            let mut common = vec![20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            for v in [packed.len() as u32, data.len() as u32] { common.extend(v.to_le_bytes()) }
            common.extend((name.len() as u16).to_le_bytes());
            common.extend([0, 0]);
            out.extend(b"PK\x03\x04".iter().chain(&common).chain(name.as_bytes()).chain(&packed));
            list.extend(b"PK\x01\x02\x14\x00".iter().chain(&common).chain(&[0; 10]).chain(&at.to_le_bytes()).chain(name.as_bytes()));
        }
        let at = out.len() as u32;
        out.extend(&list);
        out.extend(b"PK\x05\x06\0\0\0\0\0\0".iter().chain(&(files.len() as u16).to_le_bytes()).chain(&(list.len() as u32).to_le_bytes()).chain(&at.to_le_bytes()).chain(&[0, 0]));
        out
    }

    #[test]
    fn takes_only_cursors_from_a_zip() {
        let dir = std::env::temp_dir().join(format!("brisa-zip-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let cur = [&[0u8, 0, 2, 0][..], &[7; 500]].concat();
        let good = zip(&[("X-Regular-Windows/Pointer.cur", &cur), ("X-Regular-Windows/../../Link.cur", &cur), ("X-Regular-Windows/install.inf", b"x"), ("X-Regular-Windows/malo.exe", b"MZ"), ("X-Large-Windows/Text.cur", &cur)]);
        extract_cursors(&good, &dir).unwrap();
        let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(names, ["Arrow.cur"]);
        assert_eq!(fs::read(dir.join("Arrow.cur")).unwrap(), cur);
        assert_eq!(extract_cursors(&zip(&[("X-Regular-Windows/Pointer.cur", b"MZ no es un puntero")]), &dir), Err(Trouble::Unexpected));
        assert_eq!(extract_cursors(&zip(&[("otro.txt", b"x")]), &dir), Err(Trouble::Unexpected));
        // Cortado o estropeado en cualquier punto: se rechaza sin caerse.
        for n in (0..good.len()).step_by(7) {
            let _ = extract_cursors(&good[..n], &dir);
            let mut bad = good.clone();
            bad[n] ^= 0xff;
            let _ = extract_cursors(&bad, &dir);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_topic_brings_its_photos() {
        let all: Vec<Vec<Photo>> = (0..TOPICS.len()).map(chosen).collect();
        assert!(all.iter().all(|l| l.len() >= 20), "{:?}", all.iter().map(Vec::len).collect::<Vec<_>>());
        for p in all.iter().flatten() {
            assert!(known(&p.thumb).is_some() && known(&p.full).is_some() && known(&p.page).is_some() && !p.author.is_empty() && !p.name.is_empty(), "{}", p.id);
            assert!(["CC0", "CC BY", "Public domain"].iter().any(|l| p.license.starts_with(l)), "{}", p.license);
        }
        let mut ids: Vec<_> = all.iter().flatten().map(|p| &p.id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn a_failed_thumb_is_asked_again() {
        let list: Vec<u32> = (0..10).collect();
        let (asked, got) = (Mutex::new(vec![]), Mutex::new(vec![]));
        // El 3 falla la primera vez; el 7, siempre.
        let get = |n: &u32| {
            let mut a = asked.lock().unwrap();
            a.push(*n);
            if *n == 7 || (*n == 3 && a.iter().filter(|x| **x == 3).count() == 1) { Err(Trouble::Offline) } else { Ok(()) }
        };
        assert_eq!(deliver(&list, get, Duration::ZERO, || true, |n, ()| got.lock().unwrap().push(*n)), Some(Trouble::Offline));
        let mut got = got.into_inner().unwrap();
        got.sort();
        assert_eq!(got, [0, 1, 2, 3, 4, 5, 6, 8, 9]);
        assert_eq!(asked.lock().unwrap().len(), 13);
        // Al cambiar de tema no se pide nada más.
        assert_eq!(deliver(&list, |_| -> Got<()> { panic!("ya no hacía falta") }, Duration::ZERO, || false, |_, ()| ()), None);
    }

    #[test]
    fn reads_the_answer_from_commons() {
        let page = |i: i32, title: &str, w: u32, license: &str| format!(r#"{{"index":{i},"title":"File:{title}.jpg","imageinfo":[{{"width":{w},"height":2600,"thumburl":"https://upload.wikimedia.org/a/500px-{title}.jpg?utm=1","descriptionurl":"https://commons.wikimedia.org/wiki/{title}","extmetadata":{{"LicenseShortName":{{"value":"{license}"}},"Artist":{{"value":"<a href=\"x\">Ana &amp; Luis</a>"}}}}}}]}}"#);
        let json = format!(r#"{{"continue":{{"gsroffset":30}},"query":{{"pages":[{},{},{},{},{{"title":"rota"}}]}}}}"#, page(2, "Dos_montes", 5000, "CC BY-SA 4.0"), page(1, "Uno", 4800, "CC0"), page(3, "Cerrada", 4800, "All rights reserved"), page(4, "Alta", 3900, "GFDL"));
        let (list, next) = read_photos(&JsonObject::Parse(&HSTRING::from(json)).unwrap()).unwrap();
        assert_eq!(next, Some(30));
        assert_eq!(list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Uno", "Dos montes"]);
        assert_eq!((list[1].author.as_str(), list[1].full.as_str()), ("Ana & Luis", "https://upload.wikimedia.org/a/3840px-Dos_montes.jpg"));
        assert!(photo_file(Path::new("x"), &list[1]).file_name().unwrap().to_str().unwrap().starts_with("Dos montes "));
    }

    /// Con internet de verdad: `cargo test store::tests::real -- --ignored`
    #[test]
    #[ignore]
    fn real_downloads() {
        let home = std::env::temp_dir().join(format!("brisa-tienda-{}", std::process::id()));
        let all = packs();
        std::thread::scope(|t| {
            for id in ["punto-negro", "fluent-3d", "estilo-11", "estilo-11-negro", "mac-azul", "mac-gris", "papirus-azul", "papirus-gris", "papirus-naranja", "papirus-violeta", "papirus-rojo", "papirus-turquesa", "papirus-negro", "tela", "fluent-azul", "elementary"] {
                let (p, home) = (all.iter().find(|p| p.id == id).unwrap(), &home);
                t.spawn(move || {
                    install_pack(home, p).unwrap();
                    let icons: Vec<_> = fs::read_dir(pack_dir(home, id)).unwrap().flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|e| e == "ico")).collect();
                    println!("{id}: {} iconos", icons.len());
                    // Los dibujados aquí llevan los seis tamaños.
                    if p.files[0].url.ends_with(".svg") {
                        assert!(icons.len() == p.files.len() && icons.iter().all(|f| fs::read(f).unwrap()[4] == 6), "{id}");
                    }
                });
            }
            t.spawn(|| {
                for (i, (name, words)) in TOPICS.into_iter().enumerate() {
                    // Lo que ve la persona al abrir cada tema no depende del buscador.
                    let (list, seen) = (chosen(i), AtomicU32::new(0));
                    let trouble = load_thumbs(&list, || true, |_, p| { assert!(p.width() > 300); seen.fetch_add(1, Ordering::Relaxed); });
                    println!("{}: {} de {} miniaturas {trouble:?}", name.0, seen.load(Ordering::Relaxed), list.len());
                    assert!(trouble.is_none() && seen.load(Ordering::Relaxed) as usize == list.len());
                    if name.0 == "Espacio" {
                        // El buscador falla a ratos: aquí solo se cuenta.
                        println!("  buscador: {:?}", photos(words, AFTER_CHOSEN).map(|(l, next)| (l.len(), next)));
                        let f = install_photo(&home, &list[0]).unwrap();
                        println!("{}: {} KB", f.display(), fs::metadata(&f).unwrap().len() / 1024);
                    }
                }
            });
        });
        fs::remove_dir_all(home).unwrap();
    }
}
