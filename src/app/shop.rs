//! La página de la tienda.

use super::*;
use crate::{
    Offer,
    look::Kind,
    store::{self, Pack, Photo, TOPICS, Trouble},
};
use std::{collections::HashMap, sync::atomic::AtomicU32};

#[derive(Default)]
pub struct Shop {
    packs: Vec<Arc<Pack>>,
    previews: Vec<Image>,
    photos: Vec<Photo>,
    thumbs: HashMap<String, Image>,
    next: Option<u32>,
    working: HashSet<String>,
    trouble: Option<Trouble>,
    /// Cambia con cada tema: lo que llegue de uno anterior se descarta y lo que falte ya no se pide.
    turn: Arc<AtomicU32>,
    started: bool,
    /// Lo último que hizo la persona aquí.
    pub note: Option<&'static str>,
}

pub fn explain(l: Lang, t: &Trouble) -> String {
    match t {
        Trouble::Busy(s) if *s > 60 => format!("{} {} {}.", l.pick("Ese sitio limita cuántas descargas se hacen seguidas. Prueba en", "That site limits downloads in a row. Try again in"), s.div_ceil(60), l.pick("minutos", "minutes")),
        Trouble::Busy(_) => l.pick("Ese sitio está ocupado ahora mismo. Prueba en un momento.", "That site is busy right now. Try again in a moment.").into(),
        Trouble::Offline => l.pick("No se pudo descargar. Revisa tu conexión y prueba otra vez.", "Couldn't download. Check your connection and try again.").into(),
        Trouble::Gone => l.pick("Ese archivo ya no está en la página de su autor.", "That file is no longer on its author's page.").into(),
        Trouble::Status(n) => format!("{} {n}.", l.pick("El sitio respondió con el error", "The site answered with error")),
        Trouble::Unexpected => l.pick("Lo que llegó no es lo que se esperaba, así que no se guardó nada.", "What arrived isn't what was expected, so nothing was saved.").into(),
        Trouble::Disk(m) => m.clone(),
    }
}

/// `0` fondos, `1` punteros, `2` iconos.
fn kind(tab: i32) -> Kind {
    [Kind::Wallpaper, Kind::Cursors, Kind::Icons][tab.clamp(0, 2) as usize]
}

impl State {
    pub fn show_shop(&self) {
        let (ui, l, shop) = (self.ui(), self.lang, &self.shop);
        ui.set_topics(model(TOPICS.iter().map(|t| l.of(t.0).into()).collect()));
        let offer = |id: &str, name: &str, author: &str, license: &str, size: u64, preview: Option<&Image>, installed: bool| {
            let working = shop.working.contains(id);
            Offer {
                id: id.into(),
                name: name.into(),
                credit: format!("{}  ·  {license}", if author.is_empty() { l.pick("Autor sin indicar", "Author not given") } else { author }).into(),
                size: if installed || size == 0 || working { SharedString::new() } else { l.size(size).into() },
                action: if working { l.pick("Descargando…", "Downloading…") } else if installed { l.pick("Usar", "Use") } else { l.pick("Descargar", "Download") }.into(),
                preview: preview.cloned().unwrap_or_default(),
                has_preview: preview.is_some(),
                installed,
                working,
            }
        };
        let tab = ui.get_shop_tab();
        let rows: Vec<Offer> = if tab == 0 {
            shop.photos.iter().map(|p| offer(&p.id, &p.name, &p.author, &p.license, 0, shop.thumbs.get(&p.id), store::photo_file(&self.home, p).is_file())).collect()
        } else {
            let wanted = if tab == 1 { "cursor" } else { "icono" };
            shop.packs.iter().zip(&shop.previews).filter(|(p, _)| p.kind == wanted).map(|(p, i)| offer(&p.id, look::own(l, &p.name), p.author, p.license, p.size(), Some(i), look::has_pack(&self.home, &p.id))).collect()
        };
        let empty = rows.is_empty();
        put!(ui, get_offers, set_offers, rows);
        ui.set_shop_more(tab == 0 && (shop.next.is_some() || shop.trouble.is_some()) && !ui.get_shop_loading());
        ui.set_shop_again(shop.trouble.is_some());
        ui.set_shop_changed(self.can_restore(tab as usize));
        ui.set_shop_note(match &shop.trouble {
            _ if let Some(n) = shop.note => n.into(),
            Some(t) if tab == 0 => explain(l, t).into(),
            _ if tab == 0 && empty && ui.get_shop_loading() => l.pick("Buscando fotos en Wikimedia Commons…", "Looking for photos on Wikimedia Commons…").into(),
            _ if tab == 0 => l.pick("Fotos destacadas de Wikimedia Commons, gratis y con licencia abierta.", "Featured photos from Wikimedia Commons, free and openly licensed.").into(),
            _ => l.pick("Gratis y con licencia abierta. Cada uno se baja de la página de su autor.", "Free and openly licensed. Each one comes from its author's page.").into(),
        });
    }
}

pub fn load(state: &Shared) {
    let first = {
        let mut s = state.borrow_mut();
        look::prepare(&mut s);
        s.shop.note = None;
        let first = !std::mem::replace(&mut s.shop.started, true);
        if first {
            s.shop.packs = store::packs().into_iter().map(Arc::new).collect();
            s.shop.previews = store::previews().into_iter().map(Image::from_rgba8).collect();
        }
        s.show_shop();
        first && s.ui().get_shop_tab() == 0
    };
    // Internet se usa solo aquí, al abrir la tienda.
    if first {
        topic(state, 0);
    }
}

pub fn tab(state: &Shared, tab: i32) {
    let mut s = state.borrow_mut();
    s.shop.note = None;
    s.ui().set_shop_tab(tab);
    s.show_shop();
}

pub fn topic(state: &Shared, i: i32) {
    {
        let mut s = state.borrow_mut();
        s.ui().set_shop_topic(i);
        s.shop.note = None;
        s.shop.photos = store::chosen(i.max(0) as usize);
        s.shop.next = Some(store::AFTER_CHOSEN);
        s.shop.trouble = None;
        s.shop.turn.fetch_add(1, Ordering::Relaxed);
        s.ui().set_shop_loading(false);
        s.show_shop();
    }
    thumbs(state);
}

/// Pide las miniaturas que faltan del tema que se está viendo.
fn thumbs(state: &Shared) {
    let s = state.borrow();
    let list: Vec<Photo> = s.shop.photos.iter().filter(|p| !s.shop.thumbs.contains_key(&p.id)).cloned().collect();
    let (now, weak) = (s.shop.turn.clone(), s.ui.clone());
    let turn = now.load(Ordering::Relaxed);
    thread::spawn(move || {
        let trouble = store::load_thumbs(&list, || now.load(Ordering::Relaxed) == turn, |p, picture| {
            let id = p.id.clone();
            let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
                let mut s = state.borrow_mut();
                s.shop.thumbs.insert(id, Image::from_rgba8(picture));
                if s.shop.turn.load(Ordering::Relaxed) == turn {
                    s.show_shop();
                }
            }));
        });
        if trouble.is_some() {
            let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
                let mut s = state.borrow_mut();
                if s.shop.turn.load(Ordering::Relaxed) == turn {
                    s.shop.trouble = trouble;
                    s.show_shop();
                }
            }));
        }
    });
}

pub fn more(state: &Shared) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    if ui.get_shop_loading() {
        return;
    }
    // Si lo que falló fueron las miniaturas, se vuelven a pedir esas.
    if s.shop.trouble.take().is_some() && s.shop.photos.iter().any(|p| !s.shop.thumbs.contains_key(&p.id)) {
        s.show_shop();
        drop(s);
        return thumbs(state);
    }
    ui.set_shop_loading(true);
    s.show_shop();
    let (turn, from, weak) = (s.shop.turn.load(Ordering::Relaxed), s.shop.next.unwrap_or(0), s.ui.clone());
    let words = TOPICS[ui.get_shop_topic().clamp(0, 5) as usize].1;
    thread::spawn(move || {
        let found = store::photos(words, from);
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            {
                let mut s = state.borrow_mut();
                if s.shop.turn.load(Ordering::Relaxed) != turn {
                    return;
                }
                ui.set_shop_loading(false);
                match found {
                    Ok((new, next)) => {
                        let old: HashSet<_> = s.shop.photos.iter().map(|p| p.id.clone()).collect();
                        s.shop.photos.extend(new.into_iter().filter(|p| !old.contains(&p.id)));
                        s.shop.next = next;
                    }
                    Err(t) => s.shop.trouble = Some(t),
                }
                s.show_shop();
            }
            thumbs(state);
        }));
    });
}

/// Descarga o, si ya está, lo usa.
pub fn act(state: &Shared, id: &str) {
    let (tab, home, weak) = { let s = state.borrow(); (s.ui().get_shop_tab(), s.home.clone(), s.ui.clone()) };
    let kind = kind(tab);
    let (photo, pack) = {
        let s = state.borrow();
        (s.shop.photos.iter().find(|p| tab == 0 && p.id == id).cloned(), s.shop.packs.iter().find(|p| tab != 0 && p.id == id).cloned())
    };
    let ready = match (&photo, &pack) {
        (Some(p), _) => Some(store::photo_file(&home, p)).filter(|f| f.is_file()).map(|f| format!("photo:{}", f.display())),
        (_, Some(p)) => look::has_pack(&home, &p.id).then(|| format!("pack:{}", p.id)),
        _ => return,
    };
    if let Some(id) = ready {
        look::wear_new(state, kind, id);
        return;
    }
    let id = id.to_string();
    {
        let mut s = state.borrow_mut();
        if !s.shop.working.insert(id.clone()) {
            return;
        }
        s.show_shop();
    }
    thread::spawn(move || {
        let result = match (photo, pack) {
            (Some(p), _) => store::install_photo(&home, &p).map(drop),
            (_, Some(p)) => store::install_pack(&home, &p),
            _ => Ok(()),
        };
        let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
            let mut s = state.borrow_mut();
            s.shop.working.remove(&id);
            look::forget(&mut s, kind);
            s.show_shop();
            if let Err(t) = result {
                let l = s.lang;
                s.tell(l.pick("No se pudo descargar", "Couldn't download").into(), explain(l, &t), vec![]);
            }
        }));
    });
}

/// La página del autor, en el navegador.
pub fn page(state: &Shared, id: &str) {
    let s = state.borrow();
    let photo = s.shop.photos.iter().find(|p| p.id == id).map(|p| p.page.clone());
    let url = photo.or_else(|| s.shop.packs.iter().find(|p| p.id == id).map(|p| p.page.to_string()));
    if let Some(url) = url.filter(|u| u.starts_with("https://commons.wikimedia.org/") || u.starts_with("https://github.com/")) {
        let _ = sys::shell_open(&url, None, windows::core::PCWSTR::null());
    }
}
