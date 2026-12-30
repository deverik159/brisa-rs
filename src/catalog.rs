//! El Catálogo de Microsoft Update: ahí publican los fabricantes sus drivers, también los que Windows Update no ofrece solo.
//! A Microsoft le llega el identificador de cada aparato, que dice su modelo, no de quién es.
//! Solo se ofrece un driver si su ficha nombra ese aparato y es para este Windows; al final decide Windows si es mejor que el puesto.

use crate::{drivers::Device, store::{self, Trouble}, sys};
use regex_lite::Regex;
use std::{collections::HashMap, path::Path, sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}}};

type Got<T> = std::result::Result<T, Trouble>;
pub type Day = (i64, u32, u32);

const SITE: &str = "https://www.catalog.update.microsoft.com";
pub const HOSTS: [&str; 5] = ["www.catalog.update.microsoft.com", ".download.windowsupdate.com", ".s.download.windowsupdate.com", ".dl.delivery.mp.microsoft.com", ".sf.dl.delivery.mp.microsoft.com"];
/// Ningún driver pesa más.
pub const MOST: u64 = 3 << 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Driver {
    pub id: String,
    /// Cómo llama al aparato; vacío si nombra varios, porque no se sabe cuál es.
    pub model: String,
    pub maker: String,
    pub version: String,
    pub date: Option<Day>,
    pub size: u64,
}

/// Una línea del resultado de buscar.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    id: String,
    products: String,
    class: String,
    date: Option<Day>,
    version: String,
    size: u64,
}

/// La ficha de un driver.
#[derive(Debug, Default, PartialEq, Eq)]
struct Details {
    model: String,
    maker: String,
    version: String,
    date: Option<Day>,
    architecture: String,
    /// En minúsculas.
    devices: Vec<String>,
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}
fn plain(html: &str) -> String {
    let text = Regex::new("<[^>]*>").map_or_else(|_| html.to_string(), |r| r.replace_all(html, " ").into_owned());
    // «&amp;» al final, para no descifrar dos veces.
    text.replace("&nbsp;", " ").replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&").split_whitespace().collect::<Vec<_>>().join(" ")
}
/// El sitio escribe mes/día/año.
fn day(text: &str) -> Option<Day> {
    let mut n = text.trim().split('/');
    let (m, d, y) = (n.next()?.parse().ok()?, n.next()?.parse().ok()?, n.next()?.parse().ok()?);
    (n.next().is_none() && (1..=12).contains(&m) && (1..=31).contains(&d) && y > 1980).then_some((y, m, d))
}
fn numbers(version: &str) -> Vec<u32> {
    version.split('.').map(|n| n.trim().parse().unwrap_or(0)).collect()
}

fn rows(html: &str) -> Vec<Row> {
    let (Ok(row), Ok(cell)) = (Regex::new(r#"(?s)<tr id="([0-9a-f-]{36})_R\d+">(.*?)</tr>"#), Regex::new("(?s)<td[^>]*>(.*?)</td>")) else { return Vec::new() };
    row.captures_iter(html).filter_map(|r| {
        let cells: Vec<&str> = cell.captures_iter(r.get(2)?.as_str()).filter_map(|c| c.get(1)).map(|c| c.as_str()).collect();
        // icono, título, productos, clase, fecha, versión, tamaño, botón
        let [_, _, products, class, date, version, size, ..] = cells[..] else { return None };
        Some(Row { id: r[1].into(), products: plain(products), class: plain(class), date: day(&plain(date)), version: plain(version), size: plain(size).rsplit(' ').next()?.parse().ok()? })
    }).collect()
}

fn details(html: &str) -> Details {
    let field = |name: &str| Regex::new(&format!(r#"(?s)id="ScopedViewHandler_{name}"[^>]*>(.*?)</span>"#)).ok().and_then(|r| r.captures(html).map(|c| plain(&c[1]))).unwrap_or_default();
    let between = |from: &str, to: &str| html.split_once(from).and_then(|x| x.1.split_once(to)).map_or("", |x| x.0);
    let devices = Regex::new(r"(?s)<div[^>]*>([^<]*)</div>").map(|r| r.captures_iter(between(r#"id="driverhwIDs""#, r#"id="driverupdateIDs""#)).map(|c| plain(&c[1]).to_lowercase()).filter(|t| t.contains('\\')).collect()).unwrap_or_default();
    Details {
        model: Some(field("driverModel")).filter(|m| !m.contains(',')).unwrap_or_default(),
        maker: field("driverProvider"),
        version: field("version"),
        date: day(&field("versionDate")),
        architecture: plain(between(r#"id="ScopedViewHandler_labelArchitecture_Separator""#, "</div>").split_once("</span>").map_or("", |x| x.1)),
        devices,
    }
}

/// Este Windows: si es el 11, su versión («25H2») y su arquitectura tal como la escribe el catálogo.
pub struct Here {
    pub eleven: bool,
    pub version: String,
    pub architecture: &'static str,
}
impl Here {
    pub fn now() -> Self {
        Self { eleven: sys::build() >= 22000, version: sys::version(), architecture: sys::architecture() }
    }
    /// Cómo llama el catálogo a los Windows cuyos drivers sirven aquí, del más nuevo al más antiguo.
    fn names(&self) -> Vec<&str> {
        if !self.eleven {
            return vec!["Vibranium", "1903", "1809"];
        }
        let mut list = vec![self.version.as_str()];
        list.extend(["25H2", "24H2", "22H2"].into_iter().filter(|v| *v < self.version.as_str()));
        list
    }
    /// Cuánto encaja: 2 es para este Windows, 1 es para uno anterior «y posteriores», 0 no vale.
    fn suits(&self, products: &str) -> u8 {
        let Ok(version) = Regex::new(r"version (\d\dH\d|\d{4})") else { return 0 };
        // Las versiones con número (1903) son todas anteriores a las que llevan H.
        let key = |v: &str| if v.contains('H') { (1, v.to_string()) } else { (0, v.to_string()) };
        let reached = version.captures(products).is_none_or(|_| version.captures_iter(products).any(|c| key(&c[1]) <= key(&self.version)));
        let own = products.contains("Windows - Client") || products.contains(if self.eleven { "Windows 11" } else { "Windows 10" });
        match () {
            () if own && reached => 2,
            () if self.eleven && products.contains("Windows 10") && products.contains("and later") => 1,
            () => 0,
        }
    }
}

/// Lo que se busca de un aparato: primero su modelo exacto y luego el chip.
/// Del chip hay cientos de drivers, uno por marca y por Windows, y el sitio enseña 25: se pide cada versión de Windows aparte.
fn questions(d: &Device, here: &Here) -> Vec<String> {
    let known: Vec<&String> = d.ids.iter().filter(|i| ["PCI\\", "USB\\", "ACPI\\", "HDAUDIO\\"].iter().any(|p| i.starts_with(p)) && !i.contains("&REV_") && !i.contains("&CC_")).collect();
    let (Some(exact), Some(chip)) = (known.first(), known.last()) else { return Vec::new() };
    let mut ask = vec![exact.to_string()];
    // Si ya tiene el de su marca, uno general del chip no le sirve.
    let own = d.problem != NO_DRIVER && place(d, &d.matched).is_some_and(|now| place(d, chip).is_some_and(|c| now < c));
    if exact != chip && !own {
        ask.extend(here.names().into_iter().map(|v| format!("{chip} {v}")));
    }
    ask
}
/// Qué lugar ocupa entre los del aparato, del más exacto al más general.
fn place(d: &Device, id: &str) -> Option<usize> {
    d.ids.iter().position(|i| i.eq_ignore_ascii_case(id))
}

/// Si ese driver le sirve a ese aparato y es más nuevo que el puesto.
fn better(d: &Device, it: &Details, here: &Here) -> bool {
    if it.version.is_empty() || !it.architecture.split([',', ' ']).any(|a| a.eq_ignore_ascii_case(here.architecture)) {
        return false;
    }
    let Some(at) = it.devices.iter().filter_map(|i| place(d, i)).min() else { return false };
    if d.problem == NO_DRIVER {
        return true;
    }
    // Un driver general no sustituye al que hizo la marca para ese modelo.
    let exact = place(d, &d.matched).is_none_or(|now| at <= now);
    exact && it.date > d.date && numbers(&it.version) > numbers(&d.version)
}
const NO_DRIVER: u32 = 28;

/// Las fichas que se miran por pregunta: el catálogo repite el mismo driver para cada Windows y cada marca.
const LOOKED: usize = 12;
/// Y por aparato, para que uno raro no haga esperar a los demás.
const MOST_LOOKED: usize = 36;

/// Lo ya leído en esta búsqueda: varios aparatos llevan el mismo chip, y sus drivers se repiten.
type Seen = Mutex<HashMap<String, Arc<str>>>;

fn newest(d: &Device, here: &Here, seen: &Seen) -> Got<Option<Driver>> {
    let page = |url: &str, marks: &[&str]| -> Got<Arc<str>> {
        if let Some(p) = seen.lock().unwrap().get(url) {
            return Ok(p.clone());
        }
        let p: Arc<str> = page(url, marks)?.into();
        seen.lock().unwrap().insert(url.into(), p.clone());
        Ok(p)
    };
    let (mut left, mut trouble) = (MOST_LOOKED, None);
    for q in questions(d, here) {
        let mut list = rows(&page(&format!("{SITE}/Search.aspx?q={}", encode(&q)), &FOUND)?);
        list.retain(|r| here.suits(&r.products) > 0 && !r.class.to_lowercase().contains("firmware") && (d.problem == NO_DRIVER || !r.version.contains('.') || numbers(&r.version) > numbers(&d.version)));
        // En algunos la lista no dice la versión («n/a»); la ficha sí.
        list.sort_by_key(|r| std::cmp::Reverse((here.suits(&r.products), r.date, numbers(&r.version))));
        for r in list.iter().take(LOOKED.min(left)) {
            left -= 1;
            // Una ficha que no llega no impide mirar las demás.
            let it = match page(&format!("{SITE}/ScopedViewInline.aspx?updateid={}", r.id), &RECORD) {
                Ok(p) => details(&p),
                Err(Trouble::Offline) => return Err(Trouble::Offline),
                Err(e) => { trouble = Some(e); continue }
            };
            if better(d, &it, here) {
                return Ok(Some(Driver { id: r.id.clone(), model: it.model, maker: it.maker, version: it.version, date: it.date, size: r.size }));
            }
        }
    }
    trouble.map_or(Ok(None), Err)
}
/// El sitio, cuando va cargado, contesta a veces una página de error como si todo fuera bien.
/// Solo vale la que trae alguna de estas marcas; si no, se le pregunta otra vez con calma.
fn page(url: &str, marks: &[&str]) -> Got<String> {
    let mut last = Trouble::Unexpected;
    for wait in [0, 3] {
        std::thread::sleep(std::time::Duration::from_secs(wait));
        match store::fetch_from(&HOSTS, url, 4 << 20) {
            Ok(b) => {
                let text = String::from_utf8_lossy(&b).into_owned();
                if marks.iter().any(|m| text.contains(m)) {
                    return Ok(text);
                }
                last = Trouble::Unexpected;
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}
const FOUND: [&str; 2] = ["_R0\"", "ctl00_catalogBody_noResultText"];
const RECORD: [&str; 1] = ["ScopedViewHandler_version\""];
const FILES: [&str; 1] = ["downloadInformation[0]"];

/// Lo que se pregunta al catálogo a la vez.
const TOGETHER: usize = 4;

/// El mejor para cada aparato, y el primer problema si el sitio falló.
pub fn search(all: &[Device]) -> (Vec<(usize, Driver)>, Option<Trouble>) {
    let (here, next) = (Here::now(), AtomicUsize::new(0));
    let seen = Seen::default();
    let (found, trouble) = (Mutex::new(Vec::new()), Mutex::new(None));
    std::thread::scope(|t| {
        for _ in 0..TOGETHER.min(all.len()) {
            t.spawn(|| while let Some((i, d)) = { let i = next.fetch_add(1, Ordering::Relaxed); all.get(i).map(|d| (i, d)) } {
                match newest(d, &here, &seen) {
                    Ok(Some(x)) => found.lock().unwrap().push((i, x)),
                    Ok(None) => {}
                    Err(e) => { trouble.lock().unwrap().get_or_insert(e); }
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by_key(|f| f.0);
    (found, trouble.into_inner().unwrap())
}

/// Dónde está el archivo de un driver y su huella SHA-256, según Microsoft.
#[derive(Debug, PartialEq, Eq)]
pub struct File {
    pub url: String,
    pub sha: [u8; 32],
}
pub fn file(id: &str) -> Got<File> {
    let ask = format!(r#"[{{"size":0,"languages":"","uidInfo":"{id}","updateID":"{id}"}}]"#);
    read_file(&page(&format!("{SITE}/DownloadDialog.aspx?updateIDs={}", encode(&ask)), &FILES)?).ok_or(Trouble::Unexpected)
}
fn read_file(html: &str) -> Option<File> {
    let field = |name: &str| Some(Regex::new(&format!(r"files\[0\]\.{name} *= *'([^']*)'")).ok()?.captures(html)?[1].to_string());
    // La red de descarga de Microsoft también contesta por https aunque aquí se escriba http.
    let url = field("url")?.replacen("http://", "https://", 1);
    let sha = from_base64(&field("sha256")?)?.try_into().ok()?;
    (url.ends_with(".cab") && store::known_in(&url, &HOSTS).is_some()).then_some(File { url, sha })
}
fn from_base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for b in text.trim_end_matches('=').bytes() {
        let v = match b { b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None };
        bits = bits << 6 | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

/// Lo descarga entero. `step` recibe lo que va y el total, y dice si hay que seguir. Devuelve `false` si se detuvo.
/// Quien lo instala vuelve a comprobar la huella: esto solo evita pedir permiso para algo que llegó mal.
pub fn download(id: &str, to: &Path, step: impl FnMut(u64, u64) -> bool) -> Got<bool> {
    let f = file(id)?;
    let whole = store::save(&HOSTS, &f.url, to, MOST, step)?;
    if whole && store::sha256_of(&mut std::fs::File::open(to)?)? != f.sha {
        let _ = std::fs::remove_file(to);
        return Err(Trouble::Unexpected);
    }
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(ids: &[&str], problem: u32, version: &str, date: Option<Day>) -> Device {
        Device { name: "x".into(), class: "Net".into(), maker: "Realtek".into(), version: version.into(), date, problem, ids: ids.iter().map(|s| s.to_string()).collect(), matched: ids.get(1).unwrap_or(&"").to_string() }
    }
    const HERE: fn() -> Here = || Here { eleven: true, version: "25H2".into(), architecture: "AMD64" };
    const WIFI: [&str; 4] = [r"PCI\VEN_10EC&DEV_B852&SUBSYS_54711A3B&REV_00", r"PCI\VEN_10EC&DEV_B852&SUBSYS_54711A3B", r"PCI\VEN_10EC&DEV_B852&CC_028000", r"PCI\VEN_10EC&DEV_B852"];

    #[test]
    fn reads_the_site() {
        let id = "f184db24-8d1d-4ccc-89d5-c6e232547181";
        let html = format!("<tr id=\"{id}_R0\">\r\n<td></td><td class=\"a\"><a id='{id}_link'>\r\nRealtek Net (6001.15)\r\n</a></td><td>Windows 11 Client,  version 25H2 and later,  Upgrade &amp; Servicing Drivers</td><td>Drivers (Networking)</td><td>\r\n7/12/2026</td><td>6001.15.165.3</td><td><span>2.4 MB</span> <span class=\"noDisplay\">2477980</span></td><td><input/></td></tr>");
        let list = rows(&html);
        assert_eq!(list, [Row { id: id.into(), products: "Windows 11 Client, version 25H2 and later, Upgrade & Servicing Drivers".into(), class: "Drivers (Networking)".into(), date: Some((2026, 7, 12)), version: "6001.15.165.3".into(), size: 2_477_980 }]);
        assert!(rows("<html>We did not find any results</html>").is_empty());
        let html = "<div id=\"archDiv\"><span id=\"ScopedViewHandler_labelArchitecture_Separator\" class=\"l\">Architecture:</span>\r\n AMD64 \r\n</div><span id=\"ScopedViewHandler_driverModel\">Uno</span><span id=\"ScopedViewHandler_driverProvider\">Realtek</span><span id=\"ScopedViewHandler_version\">2.0</span><span id=\"ScopedViewHandler_versionDate\">7/13/2026</span><div id=\"driverhwIDs\"><div style=\"x\">\r\npci\\ven_10ec&amp;dev_b852&amp;subsys_54711a3b\r\n</div><div>pci\\ven_1</div></div><div id=\"driverupdateIDs\"><div>no\\es</div></div>";
        assert_eq!(details(html), Details { model: "Uno".into(), maker: "Realtek".into(), version: "2.0".into(), date: Some((2026, 7, 13)), architecture: "AMD64".into(), devices: vec![r"pci\ven_10ec&dev_b852&subsys_54711a3b".into(), r"pci\ven_1".into()] });
        assert_eq!((details(""), details(&html.replace("Uno", "Uno,Dos")).model.as_str()), (Details::default(), ""));
        assert!(day("13/1/2026").is_none() && day("x").is_none() && day("1/2").is_none());
    }

    #[test]
    fn only_from_microsoft() {
        let html = |url: &str| format!("downloadInformation[0].files[0].url = '{url}';\ndownloadInformation[0].files[0].sha256 = 'NLYFxFFRPxqBLQH8GtEPuS8EYSE/PSEulgyZqg5R+MM=';");
        let good = read_file(&html("https://catalog.s.download.windowsupdate.com/d/a.cab")).unwrap();
        assert_eq!((good.sha[0], good.sha[31]), (0x34, 0xC3));
        assert!(read_file(&html("http://download.windowsupdate.com.malo.com/a.cab")).is_none());
        for bad in ["https://malo.com/a.cab", "https://catalog.s.download.windowsupdate.com/a.exe", "file:///a.cab", ""] {
            assert!(read_file(&html(bad)).is_none(), "{bad}");
        }
        assert!(read_file("downloadInformation[0].files[0].url = 'https://catalog.s.download.windowsupdate.com/d/a.cab';").is_none(), "sin huella no vale");
        assert_eq!(from_base64("TWFu"), Some(b"Man".to_vec()));
        assert!(from_base64("a'b").is_none());
        assert_eq!(encode(r"PCI\VEN_1&DEV"), "PCI%5CVEN_1%26DEV");
    }

    #[test]
    fn suits_this_windows() {
        let h = HERE();
        for (products, n) in [("Windows 11 Client, version 25H2 and later, Servicing Drivers", 2), ("Windows 11 Client, version 26H2 and later", 0), ("Windows - Client, version 21H2 and later, Servicing Drivers", 2), ("Windows 10, Vibranium and later, Servicing Drivers", 1), ("Windows 10 S, version 1709", 0), ("Windows 7", 0), ("Windows Server, version 24H2 and later", 0)] {
            assert_eq!(h.suits(products), n, "{products}");
        }
        let ten = Here { eleven: false, version: "22H2".into(), architecture: "AMD64" };
        assert_eq!((ten.suits("Windows 10, version 1903 and later"), ten.suits("Windows 11 Client, version 22H2 and later")), (2, 0));
    }

    /// Buscar por el chip trae drivers hechos para otras marcas: ninguno puede colarse.
    #[test]
    fn never_another_device() {
        let it = |devices: &[&str], version: &str, date: Day| Details { version: version.into(), date: Some(date), architecture: "AMD64".into(), devices: devices.iter().map(|d| d.to_lowercase()).collect(), ..Default::default() };
        let (new, h) = ((2026, 7, 13), HERE());
        let bare = device(&WIFI, NO_DRIVER, "", None);
        assert!(better(&bare, &it(&[WIFI[1]], "2.0", new), &h) && better(&bare, &it(&[WIFI[3]], "2.0", new), &h));
        assert!(!better(&bare, &it(&[r"PCI\VEN_10EC&DEV_B852&SUBSYS_380E17AA"], "2.0", new), &h), "de otra marca");
        assert!(!better(&bare, &it(&[], "2.0", new), &h));
        assert!(!better(&bare, &Details { architecture: "ARM64".into(), ..it(&[WIFI[1]], "2.0", new) }, &h));
        let now = device(&WIFI, 0, "1.5", Some((2025, 1, 1)));
        assert!(better(&now, &it(&[WIFI[1]], "2.0", new), &h));
        assert!(!better(&now, &it(&[WIFI[3]], "2.0", new), &h), "uno general no sustituye al de la marca");
        assert!(!better(&now, &it(&[WIFI[1]], "1.5", new), &h) && !better(&now, &it(&[WIFI[1]], "1.10", (2024, 1, 1)), &h));
        assert_eq!(questions(&bare, &h), [WIFI[1].to_string(), format!("{} 25H2", WIFI[3]), format!("{} 24H2", WIFI[3]), format!("{} 22H2", WIFI[3])]);
        assert_eq!(questions(&now, &h), [WIFI[1]], "ya tiene el de su marca");
        assert!(questions(&device(&[r"ROOT\VIRTUAL", r"SWD\X"], 0, "1", None), &h).is_empty());
    }

    /// Aparatos de otros equipos, para ver que no solo sirve en el de quien lo escribe: `cargo test real_catalog -- --ignored`
    #[test]
    #[ignore]
    fn real_catalog() {
        let list = [
            (r"PCI\VEN_10DE&DEV_2684", "88E21043", "RTX 4090 de ASUS"),
            (r"PCI\VEN_10DE&DEV_2504", "39771462", "RTX 3060 de MSI"),
            (r"PCI\VEN_10DE&DEV_1C03", "61633842", "GTX 1060 de EVGA"),
            (r"PCI\VEN_1002&DEV_73DF", "23151EAE", "RX 6700 XT de XFX"),
            (r"PCI\VEN_1002&DEV_747E", "D7001EAE", "RX 7800 XT de XFX"),
            (r"PCI\VEN_8086&DEV_46A6", "0B141028", "Iris Xe de Dell"),
            (r"PCI\VEN_8086&DEV_2723", "00848086", "Wi-Fi AX200 de Intel"),
            (r"PCI\VEN_8086&DEV_15F3", "87D21043", "red I225-V de ASUS"),
            (r"PCI\VEN_14C3&DEV_0608", "E0C3105B", "Wi-Fi MT7921 de MediaTek"),
            (r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897", "10438797", "audio ALC897 de ASUS"),
        ];
        let all: Vec<Device> = list.iter().map(|(chip, brand, _)| device(&[&format!("{chip}&SUBSYS_{brand}&REV_01"), &format!("{chip}&SUBSYS_{brand}"), chip], NO_DRIVER, "", None)).collect();
        let start = std::time::Instant::now();
        let (found, trouble) = search(&all);
        println!("{} de {} en {:?}", found.len(), list.len(), start.elapsed());
        for (i, x) in &found {
            println!("  {}: {x:?}", list[*i].2);
        }
        for (i, l) in list.iter().enumerate().filter(|(i, _)| !found.iter().any(|f| f.0 == *i)) {
            println!("  {}: nada ({i})", l.2);
        }
        assert!(trouble.is_none(), "{trouble:?}");
        assert!(!found.is_empty());
    }
}
