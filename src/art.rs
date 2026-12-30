//! Fondos, cursores e iconos dibujados por Brisa, y los archivos .ico y .cur que entiende Windows.

use crate::{launch::Icon as Pixels, originals::write_whole};
use regex_lite::Regex;
use slint::Rgba8Pixel;
use std::{fmt::Write as _, path::Path, sync::OnceLock};
use windows::{
    Win32::Graphics::Gdi::*,
    core::{HSTRING, Result},
};

type Two = (&'static str, &'static str);
pub type Rgb = [u8; 3];

const fn c(hex: u32) -> Rgb {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    std::array::from_fn(|i| (f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * t) as u8)
}
fn css(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}
const WHITE: Rgb = c(0xffffff);

/// Dibuja sobre un lienzo de `view` unidades y lo entrega en `w`×`h` píxeles, sin premultiplicar.
fn paint(w: u32, h: u32, view: (f64, f64), body: &str) -> Option<Pixels> {
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {} {}">{body}</svg>"#, view.0, view.1);
    slint::Image::load_from_svg_data(svg.as_bytes()).ok()?.to_rgba8().filter(|p| (p.width(), p.height()) == (w, h))
}

// ---------- Fondos ----------

pub struct Scene {
    pub id: &'static str,
    pub name: Two,
    top: Rgb,
    low: Rgb,
    far: Rgb,
    near: Rgb,
    sun: Rgb,
    at: (f64, f64),
    seed: u32,
}

const fn scene(id: &'static str, name: Two, colours: [u32; 5], at: (f64, f64), seed: u32) -> Scene {
    Scene { id, name, top: c(colours[0]), low: c(colours[1]), far: c(colours[2]), near: c(colours[3]), sun: c(colours[4]), at, seed }
}

pub const SCENES: [Scene; 7] = [
    scene("cobre", ("Cobre", "Copper"), [0x0b1417, 0xc96f3b, 0x2f6f66, 0x081214, 0xffd9b0], (0.66, 0.44), 9),
    scene("brisa", ("Brisa", "Breeze"), [0x0c1f1b, 0x2e7d66, 0x2a6f5c, 0x07130f, 0xb8f5dc], (0.72, 0.36), 3),
    scene("oceano", ("Océano", "Ocean"), [0x0a1730, 0x3d7fb8, 0x2c6396, 0x050d1c, 0xcde9ff], (0.30, 0.34), 8),
    scene("atardecer", ("Atardecer", "Sunset"), [0x2b1b3d, 0xf08a5d, 0xa9495b, 0x170c20, 0xffe1a8], (0.62, 0.50), 5),
    scene("lavanda", ("Lavanda", "Lavender"), [0x241f45, 0xa894e0, 0x6f5bb0, 0x120e26, 0xf3e9ff], (0.38, 0.38), 12),
    scene("arena", ("Arena", "Sand"), [0xe9d8bd, 0xf7ead3, 0xd9b98c, 0x8c6239, 0xffffff], (0.70, 0.30), 7),
    scene("grafito", ("Grafito", "Graphite"), [0x15181b, 0x4a5157, 0x3a4046, 0x0b0d0f, 0xd6dce1], (0.50, 0.34), 10),
];

/// Un cielo con su sol y seis filas de dunas.
pub fn wallpaper(s: &Scene, w: u32, h: u32) -> Option<Pixels> {
    use std::f64::consts::PI;
    let (fw, fh, seed) = (f64::from(w), f64::from(h), f64::from(s.seed));
    let (x, y) = (s.at.0 * fw, s.at.1 * fh);
    let mut defs = format!(
        r#"<linearGradient id="sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient>
        <radialGradient id="glow"><stop offset="0" stop-color="{sun}" stop-opacity="0.47"/><stop offset="1" stop-color="{sun}" stop-opacity="0"/></radialGradient>"#,
        css(s.top), css(s.low), sun = css(s.sun),
    );
    let mut body = format!(
        r##"<rect width="{w}" height="{h}" fill="url(#sky)"/><circle cx="{x}" cy="{y}" r="{}" fill="url(#glow)"/><circle cx="{x}" cy="{y}" r="{}" fill="{}" fill-opacity="0.9"/>"##,
        fh * 0.75, fh * 0.075, css(s.sun),
    );
    const LAYERS: u32 = 6;
    for i in 0..LAYERS {
        let t = f64::from(i) / f64::from(LAYERS - 1);
        let (base, tall) = (fh * (0.52 + 0.40 * t), fh * (0.05 + 0.035 * t));
        let (f1, f2) = (1.1 + 0.35 * f64::from(s.seed * (i + 2) % 5), 2.3 + 0.4 * f64::from((s.seed + i * 3) % 4));
        let phase = seed * 1.7 + f64::from(i) * 2.1;
        let mut path = format!("M0,{h}");
        for k in 0..=160 {
            let x = f64::from(k) / 160.0;
            let y = base + tall * ((x * PI * f1 + phase).sin() + 0.35 * (x * PI * f2 + phase * 1.6).sin());
            let _ = write!(path, "L{:.1},{y:.1}", x * fw);
        }
        let colour = mix(s.far, s.near, t);
        let _ = write!(
            defs, r#"<linearGradient id="l{i}" gradientUnits="userSpaceOnUse" x1="0" y1="{}" x2="0" y2="{h}"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient>"#,
            base - tall, css(mix(colour, s.low, 0.22 * (1.0 - t))), css(mix(colour, s.near, 0.55)),
        );
        let _ = write!(body, r##"<path d="{path}L{w},{h}Z" fill="url(#l{i})"/>"##);
    }
    paint(w, h, (fw, fh), &format!("<defs>{defs}</defs>{body}"))
}

pub fn save_png(p: &Pixels, file: &Path) -> Result<()> {
    write_whole(file, &png(p))
}
pub fn png(p: &Pixels) -> Vec<u8> {
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut out);
    // En memoria y con el tamaño correcto no puede fallar.
    let _ = image::ImageEncoder::write_image(encoder, p.as_bytes(), p.width(), p.height(), image::ExtendedColorType::Rgba8);
    out
}

/// Abre una imagen PNG o JPEG, reducida si hace falta para que quepa en `max` píxeles de ancho.
/// Cuánto mide. Solo lee la cabecera.
pub fn size(file: &Path) -> Option<(u32, u32)> {
    image::ImageReader::open(file).and_then(|r| r.with_guessed_format()).ok()?.into_dimensions().ok()
}
/// Si llena esa pantalla sin estirarse tanto que se vea pixelada.
pub fn fills(image: (u32, u32), screen: (u32, u32)) -> bool {
    image.0 * 3 >= screen.0 * 2 && image.1 * 3 >= screen.1 * 2
}
/// La misma imagen, con los píxeles justos para ese hueco: entera, o llenándolo y recortando lo que sobra.
pub fn fit(p: &Pixels, w: u32, h: u32, cover: bool) -> Option<Pixels> {
    let (pw, ph) = (p.width(), p.height());
    if [pw, ph, w, h].contains(&0) || w.max(h) > 4096 {
        return None;
    }
    let (x, y) = (f64::from(w) / f64::from(pw), f64::from(h) / f64::from(ph));
    let k = if cover { x.max(y) } else { x.min(y) };
    // La parte de la imagen que se ve, centrada.
    let (cw, ch) = if cover { (((f64::from(w) / k).round() as u32).clamp(1, pw), ((f64::from(h) / k).round() as u32).clamp(1, ph)) } else { (pw, ph) };
    let (w, h) = if cover { (w, h) } else { (((f64::from(pw) * k).round() as u32).max(1), ((f64::from(ph) * k).round() as u32).max(1)) };
    if (cw, ch, w, h) == (pw, ph, pw, ph) {
        return None;
    }
    let from: image::ImageBuffer<image::Rgba<u8>, &[u8]> = image::ImageBuffer::from_raw(pw, ph, p.as_bytes())?;
    let seen = image::imageops::crop_imm(&from, (pw - cw) / 2, (ph - ch) / 2, cw, ch);
    let mut out = image::imageops::resize(&*seen, w, h, image::imageops::FilterType::CatmullRom);
    // Al afinar los bordes, un color puede pasar de su opacidad.
    for q in out.pixels_mut() {
        let a = q.0[3];
        q.0[..3].iter_mut().for_each(|c| *c = (*c).min(a));
    }
    Some(Pixels::clone_from_slice(out.as_raw(), w, h))
}
pub fn picture(data: &[u8], max: u32) -> Option<Pixels> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let mut i = reader.decode().ok()?;
    if i.width() > max {
        i = i.thumbnail(max, u32::MAX);
    }
    let i = i.into_rgba8();
    Some(Pixels::clone_from_slice(i.as_raw(), i.width(), i.height()))
}

// ---------- Cursores, sobre una cuadrícula de 32 ----------

struct Shape {
    role: &'static str,
    path: &'static str,
    hot: (f64, f64),
    turn: f64,
    stroke: bool,
}
const fn shape(role: &'static str, path: &'static str, hot: (f64, f64), turn: f64, stroke: bool) -> Shape {
    Shape { role, path, hot, turn, stroke }
}
const DOUBLE: &str = "M16,3 L22,10 H18.2 V22 H22 L16,29 L10,22 H13.8 V10 H10 Z";
const MID: (f64, f64) = (16.0, 16.0);
const SHAPES: [Shape; 11] = [
    shape("Arrow", "M4,2.5 L4,24.5 L9.6,19.4 L13.4,28 L17.4,26.2 L13.7,17.9 L21.3,17.4 Z", (4.0, 2.5), 0.0, false),
    shape("Hand", "M10.5,5 A2.25,2.25 0 0 1 15,5 V12.6 A2.1,2.1 0 0 1 19.2,13.2 A2.1,2.1 0 0 1 23.2,14 A2,2 0 0 1 27,15 V21 C27,26.5 24,29.3 19,29.3 C15,29.3 12.8,27.8 11,25 L5.4,17.6 C3.9,15 7,12.6 9,14.6 L10.5,16.3 Z", (12.7, 3.0), 0.0, false),
    shape("IBeam", "M12,4.5 H20 M16,4.5 V27.5 M12,27.5 H20", MID, 0.0, true),
    shape("Crosshair", "M16,4 V28 M4,16 H28", MID, 0.0, true),
    shape("No", "M16,5 A11,11 0 1 1 15.99,5 M8.4,8.4 L23.6,23.6", MID, 0.0, true),
    shape("SizeNS", DOUBLE, MID, 0.0, false),
    shape("SizeWE", DOUBLE, MID, 90.0, false),
    shape("SizeNWSE", DOUBLE, MID, -45.0, false),
    shape("SizeNESW", DOUBLE, MID, 45.0, false),
    shape("SizeAll", "M16,2 L20.5,7.5 H17.6 V14.4 H24.5 V11.5 L30,16 L24.5,20.5 V17.6 H17.6 V24.5 H20.5 L16,30 L11.5,24.5 H14.4 V17.6 H7.5 V20.5 L2,16 L7.5,11.5 V14.4 H14.4 V7.5 H11.5 Z", MID, 0.0, false),
    shape("UpArrow", "M16,3 L23,11.5 H18.4 V28 H13.6 V11.5 H9 Z", (16.0, 3.0), 0.0, false),
];

fn cursor(s: &Shape, fill: Rgb, size: u32) -> Option<Pixels> {
    let line = |colour: Rgb, wide: f64, inside: &str| format!(r#"<path d="{}" fill="{inside}" stroke="{}" stroke-width="{wide}" stroke-linejoin="round" stroke-linecap="round"/>"#, s.path, css(colour));
    let art = if s.stroke {
        line(WHITE, 4.6, "none") + &line(fill, 2.2, "none")
    } else {
        line(WHITE, 3.0, "none") + &format!(r#"<path d="{}" fill="{}"/>"#, s.path, css(fill))
    };
    paint(size, size, (32.0, 32.0), &format!(r#"<g transform="rotate({} 16 16)">{art}</g>"#, s.turn))
}

/// Guarda el juego entero y dice para qué sirve cada archivo.
pub fn save_cursors(fill: Rgb, dir: &Path) -> Result<Vec<(&'static str, std::path::PathBuf)>> {
    SHAPES.iter().map(|s| {
        let file = dir.join(format!("{}.cur", s.role));
        if !file.is_file() {
            let frames: Vec<_> = [32, 48, 64, 96].iter().filter_map(|&n| cursor(s, fill, n)).collect();
            pack(&file, 2, &frames, (s.hot.0 / 32.0, s.hot.1 / 32.0))?;
        }
        Ok((s.role, file))
    }).collect()
}

// ---------- Iconos, sobre una cuadrícula de 64 ----------

#[derive(Clone, Copy, PartialEq)]
enum On {
    Tile,
    /// Con un punto que avisa de que hay algo dentro.
    Dot,
    Folder,
}
const ICONS: [(&str, &str, On); 13] = [
    ("Equipo", "\u{e7f4}", On::Tile), ("Usuario", "\u{e77b}", On::Tile), ("Red", "\u{e774}", On::Tile), ("Vacia", "\u{e74d}", On::Tile), ("Llena", "\u{e74d}", On::Dot),
    ("Disco", "\u{eda2}", On::Tile), ("Carpeta", "", On::Folder), ("Escritorio", "\u{e7f4}", On::Folder), ("Descargas", "\u{e896}", On::Folder), ("Documentos", "\u{e8a5}", On::Folder),
    ("Imagenes", "\u{e8b9}", On::Folder), ("Musica", "\u{e8d6}", On::Folder), ("Videos", "\u{e714}", On::Folder),
];

/// El contorno de un símbolo de la fuente de Windows, con sus límites.
fn outline(glyph: &str) -> Option<(String, [i32; 4])> {
    if glyph.is_empty() {
        return None;
    }
    let text: Vec<u16> = glyph.encode_utf16().collect();
    let (mut points, mut kinds) = (Vec::new(), Vec::new());
    unsafe {
        let dc = CreateCompatibleDC(None);
        let fluent = crate::sys::folders().windows.join(r"Fonts\SegoeIcons.ttf").is_file();
        let font = HSTRING::from(if fluent { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" });
        let font = CreateFontW(-2048, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_ONLY_PRECIS, CLIP_DEFAULT_PRECIS, DEFAULT_QUALITY, 0, &font);
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        let _ = BeginPath(dc);
        let _ = TextOutW(dc, 0, 0, &text);
        let _ = EndPath(dc);
        let n = GetPath(dc, None, None, 0);
        if n > 0 {
            points = vec![Default::default(); n as usize];
            kinds = vec![0u8; n as usize];
            GetPath(dc, Some(points.as_mut_ptr()), Some(kinds.as_mut_ptr()), n);
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
    }
    let first = points.first()?;
    let mut limits = [first.x, first.y, first.x, first.y];
    let (mut path, mut curve) = (String::new(), 0);
    for (p, k) in points.iter().zip(&kinds) {
        limits = [limits[0].min(p.x), limits[1].min(p.y), limits[2].max(p.x), limits[3].max(p.y)];
        // 6 empieza, 2 recta, 4 curva (de tres en tres); el 1 cierra.
        let letter = match k & !1 { 6 => "M", 4 if curve % 3 == 0 => "C", 4 => " ", _ => "L" };
        curve = if k & !1 == 4 { curve + 1 } else { 0 };
        let _ = write!(path, "{letter}{},{}", p.x, p.y);
        if k & 1 == 1 {
            path.push('Z');
        }
    }
    Some((path, limits))
}

fn label(glyph: &str, em: f64, y: f64) -> String {
    let Some((path, l)) = outline(glyph) else { return String::new() };
    let scale = 64.0 * em / 2048.0;
    let mid = |a: i32, b: i32| f64::from(a + b) / 2.0;
    format!(r##"<path transform="translate(32 {}) scale({scale}) translate({} {})" d="{path}" fill="#ffffff"/>"##, y * 64.0, -mid(l[0], l[2]), -mid(l[1], l[3]))
}

fn tile(a: Rgb, b: Rgb) -> String {
    format!(
        r##"<defs><linearGradient id="t" x1="0" y1="0" x2="0.6" y2="1"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient></defs><rect x="2.56" y="2.56" width="58.88" height="58.88" rx="15.4" fill="url(#t)"/>"##,
        css(a), css(b),
    )
}

fn drawing(glyph: &str, on: On, (a, b): (Rgb, Rgb)) -> String {
    if on == On::Folder {
        return format!(
            r##"<defs><linearGradient id="f" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient></defs>
            <path d="M4,16 A5,5 0 0 1 9,11 H22 L29,17 H55 A5,5 0 0 1 60,22 V30 H4 Z" fill="{}"/><rect x="4" y="22" width="56" height="33" rx="5" fill="url(#f)"/>{}"##,
            css(mix(a, WHITE, 0.12)), css(b), css(mix(b, c(0), 0.18)), label(glyph, 0.34, 0.605),
        );
    }
    let dot = if on == On::Dot { r##"<circle cx="49.3" cy="16" r="5.4" fill="#ffffff"/>"## } else { "" };
    format!("{}{}{dot}", tile(a, b), label(glyph, 0.52, 0.5))
}

pub fn save_icons(tint: (Rgb, Rgb), dir: &Path) -> Result<Vec<(&'static str, std::path::PathBuf)>> {
    ICONS.iter().map(|(role, glyph, on)| {
        let file = dir.join(format!("{role}.ico"));
        if !file.is_file() {
            let body = drawing(glyph, *on, tint);
            save_sizes(&file, |n| paint(n, n, (64.0, 64.0), &body))?;
        }
        Ok((*role, file))
    }).collect()
}

/// El icono del programa sobre una placa del color del juego: sigue siendo reconocible.
pub fn save_app(app: &Pixels, (a, b): (Rgb, Rgb), file: &Path) -> Result<()> {
    let body = tile(mix(a, WHITE, 0.25), b);
    save_sizes(file, |n| {
        let mut back = image::RgbaImage::from_raw(n, n, paint(n, n, (64.0, 64.0), &body)?.as_bytes().to_vec())?;
        let margin = (f64::from(n) * 0.19).round() as u32;
        let front = resize(app, n - 2 * margin)?;
        image::imageops::overlay(&mut back, &front, margin.into(), margin.into());
        Some(Pixels::clone_from_slice(back.as_raw(), n, n))
    })
}

/// Los iconos de Windows llegan premultiplicados; los archivos los quieren sin premultiplicar.
pub fn plain(p: &Pixels) -> Pixels {
    let mut p = p.clone();
    for p in p.make_mut_slice().iter_mut().filter(|p| p.a > 0 && p.a < 255) {
        let up = |v: u8| (u32::from(v) * 255 / u32::from(p.a)).min(255) as u8;
        (p.r, p.g, p.b) = (up(p.r), up(p.g), up(p.b));
    }
    p
}

/// Una imagen descargada, convertida en icono de Windows.
pub fn save_picture(p: &Pixels, file: &Path) -> Result<()> {
    save_sizes(file, |n| resize(p, n).map(|i| Pixels::clone_from_slice(i.as_raw(), n, n)))
}
/// Un dibujo SVG cuadrado de `n` píxeles, mida lo que mida el original.
pub fn vector(svg: &str, n: u32) -> Option<Pixels> {
    static PARTS: OnceLock<[Regex; 4]> = OnceLock::new();
    let [root, sizes, view, number] = PARTS.get_or_init(|| [r"<svg\b[^>]*>", r#"\s(width|height)\s*=\s*["']([^"']*)["']"#, r"\sviewBox\s*=", r"^\s*[\d.]+"].map(|p| Regex::new(p).expect("expresión válida")));
    let found = root.find(svg)?;
    let size = |name: &str| sizes.captures_iter(found.as_str()).find(|c| &c[1] == name).and_then(|c| number.find(&c[2]).map(|m| m.as_str().trim().to_string()));
    // Sin `viewBox`, cambiar el tamaño recortaría el dibujo en vez de escalarlo.
    let view = if view.is_match(found.as_str()) { String::new() } else { format!(r#" viewBox="0 0 {} {}""#, size("width")?, size("height")?) };
    let tag = sizes.replace_all(found.as_str(), "").replacen("<svg", &format!(r#"<svg width="{n}" height="{n}"{view}"#), 1);
    let whole = format!("{}{tag}{}", &svg[..found.start()], &svg[found.end()..]);
    slint::Image::load_from_svg_data(whole.as_bytes()).ok()?.to_rgba8().filter(|p| (p.width(), p.height()) == (n, n))
}
/// Cada tamaño se dibuja aparte, así los pequeños salen nítidos.
pub fn save_vector(svg: &str, file: &Path) -> Result<()> {
    save_sizes(file, |n| vector(svg, n))
}

fn resize(p: &Pixels, n: u32) -> Option<image::RgbaImage> {
    let i = image::RgbaImage::from_raw(p.width(), p.height(), p.as_bytes().to_vec())?;
    Some(image::imageops::resize(&i, n, n, image::imageops::FilterType::CatmullRom))
}

fn save_sizes(file: &Path, draw: impl Fn(u32) -> Option<Pixels>) -> Result<()> {
    pack(file, 1, &[16, 24, 32, 48, 64, 256].iter().filter_map(|&n| draw(n)).collect::<Vec<_>>(), (0.0, 0.0))
}

/// Escribe .ico (1) o .cur (2), que solo se diferencian en el punto activo.
fn pack(file: &Path, kind: u16, frames: &[Pixels], hot: (f64, f64)) -> Result<()> {
    if frames.is_empty() {
        return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
    }
    let data: Vec<Vec<u8>> = frames.iter().map(|f| if f.width() >= 256 { png(f) } else { dib(f) }).collect();
    let mut out: Vec<u8> = [0, kind, frames.len() as u16].iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut at = (6 + 16 * frames.len()) as u32;
    for (f, d) in frames.iter().zip(&data) {
        let n = f.width();
        let point = |v: f64| (v * f64::from(n)).round() as u16;
        let (x, y) = if kind == 2 { (point(hot.0), point(hot.1)) } else { (1, 32) };
        out.extend([n as u8, n as u8, 0, 0]);
        out.extend([x, y].iter().flat_map(|v| v.to_le_bytes()));
        out.extend([d.len() as u32, at].iter().flat_map(|v| v.to_le_bytes()));
        at += d.len() as u32;
    }
    data.iter().for_each(|d| out.extend(d));
    write_whole(file, &out)
}

fn dib(p: &Pixels) -> Vec<u8> {
    let n = p.width();
    let mask = n.div_ceil(32) * 4 * n;
    let mut out = Vec::new();
    for v in [40, n, n * 2, 1 | 32 << 16, 0, n * n * 4 + mask, 0, 0, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    for row in p.as_slice().rchunks(n as usize) {
        out.extend(row.iter().flat_map(|p| [p.b, p.g, p.r, p.a]));
    }
    out.resize(out.len() + mask as usize, 0);
    out
}

// ---------- Vista previa de cualquier cursor de Windows ----------

pub fn cursor_preview(file: &str, size: i32) -> Option<Pixels> {
    use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyCursor, DrawIconEx, HCURSOR, HICON, IMAGE_CURSOR, LR_LOADFROMFILE, LoadImageW};
    static ONE: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    let _one = ONE.get_or_init(Default::default).lock().ok()?;
    unsafe {
        let icon = HICON(LoadImageW(None, &HSTRING::from(crate::sys::expand(file)), IMAGE_CURSOR, size, size, LR_LOADFROMFILE).ok()?.0);
        let n = (size * size) as usize;
        let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let dc = CreateCompatibleDC(None);
        // Sobre negro y sobre blanco: la diferencia dice cuánto deja pasar, sea cual sea el formato.
        let draw = |back: u32| {
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, n);
            pixels.fill(back);
            let old = SelectObject(dc, bitmap.into());
            let ok = DrawIconEx(dc, 0, 0, icon, size, size, 0, None, DI_NORMAL).is_ok();
            let _ = GdiFlush();
            let copy = pixels.to_vec();
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            ok.then_some(copy)
        };
        let both = draw(0).zip(draw(0x00ff_ffff));
        let _ = DeleteDC(dc);
        let _ = DestroyCursor(HCURSOR(icon.0));
        let (black, white) = both?;
        let mut out = Pixels::new(size as u32, size as u32);
        for ((to, b), w) in out.make_mut_slice().iter_mut().zip(&black).zip(&white) {
            let (b, w) = (b.to_le_bytes(), w.to_le_bytes());
            let a = 255 - w[1].saturating_sub(b[1]);
            let plain = |v: u8| if a == 0 { 0 } else { (u32::from(v) * 255 / u32::from(a)).min(255) as u8 };
            *to = Rgba8Pixel::new(plain(b[2]), plain(b[1]), plain(b[0]), a);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_what_windows_can_open() {
        let dir = std::env::temp_dir().join(format!("brisa-arte-{}", std::process::id()));
        let cursors = save_cursors(c(0xc96f3b), &dir).unwrap();
        assert_eq!(cursors.len(), 11);
        for (role, f) in &cursors {
            let p = cursor_preview(&f.to_string_lossy(), 48).unwrap_or_else(|| panic!("Windows no abre {role}"));
            let solid = p.as_slice().iter().filter(|p| p.a > 200).count();
            assert!((60..1600).contains(&solid), "{role}: {solid}");
        }
        for (role, f) in save_icons((c(0x3ccb9a), c(0x0b7f5c)), &dir).unwrap() {
            let mut seen = 0;
            crate::launch::load_icons(vec![f.to_string_lossy().into()], |_, i| seen = i.width());
            assert!(seen > 40, "{role}: {seen}");
        }
        let (path, l) = outline("\u{e74d}").expect("la papelera de la fuente de Windows");
        assert!(path.starts_with('M') && path.contains('C') && l[2] - l[0] > 500, "{l:?}");
        let app = paint(64, 64, (64.0, 64.0), r##"<circle cx="32" cy="32" r="30" fill="#f00"/>"##).unwrap();
        save_app(&app, (c(0x3ccb9a), c(0x0b7f5c)), &dir.join("app.ico")).unwrap();
        save_picture(&app, &dir.join("foto.ico")).unwrap();
        let bytes = std::fs::read(dir.join("app.ico")).unwrap();
        assert_eq!(&bytes[..6], [0, 0, 1, 0, 6, 0]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fits_without_blocks() {
        // Media blanca y media negra: al ampliarla, el borde tiene grises intermedios.
        let mut p = Pixels::new(4, 2);
        for (i, q) in p.make_mut_slice().iter_mut().enumerate() {
            let c = if i % 4 < 2 { 0 } else { 255 };
            *q = Rgba8Pixel::new(c, c, c, 255);
        }
        let big = fit(&p, 40, 10, true).unwrap();
        assert_eq!((big.width(), big.height()), (40, 10));
        assert!(big.as_slice().iter().any(|q| (60..200).contains(&q.r)) && big.as_slice().iter().all(|q| q.a == 255));
        let whole = fit(&p, 40, 10, false).unwrap();
        assert_eq!((whole.width(), whole.height()), (20, 10));
        assert!(fit(&p, 4, 2, true).is_none() && fit(&p, 0, 2, true).is_none() && fit(&Pixels::new(0, 0), 5, 5, false).is_none());
        assert!(fills((3840, 2400), (3440, 1440)) && fills((1920, 1200), (2560, 1440)) && !fills((1920, 1200), (3840, 2160)) && !fills((280, 175), (1366, 768)));
    }

    #[test]
    fn draws_wallpapers() {
        for s in &SCENES {
            let p = wallpaper(s, 340, 191).unwrap();
            let again = picture(&png(&p), 100).unwrap();
            assert!(p.as_slice().iter().all(|p| p.a == 255), "{}", s.id);
            assert_eq!(again.width(), 100);
        }
        assert!(picture(b"no es una foto", 100).is_none());
    }

    #[test]
    fn vectors_scale_whole() {
        let corner = |svg: &str, n| { let p = vector(svg, n).unwrap(); let s = p.as_slice(); (s[0].a, s[s.len() - 1].a) };
        let body = r#"<rect width="64" height="64" fill="red"/></svg>"#;
        // Con y sin `viewBox`, con unidades y con comillas simples: siempre llena el cuadrado.
        for root in [r#"<svg width="64" height="64">"#, r#"<?xml version="1.0"?><svg viewBox="0 0 64 64" stroke-width="2">"#, r#"<svg height="64px" width='64px' version="1.1">"#] {
            let svg = format!("{}{body}", root.replacen("<svg", r#"<svg xmlns="http://www.w3.org/2000/svg""#, 1));
            for n in [16, 256] {
                assert_eq!(corner(&svg, n), (255, 255), "{root}");
            }
        }
        assert!(vector("no es un dibujo", 16).is_none() && vector("<svg>", 16).is_none());
    }
}
