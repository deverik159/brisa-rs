//! La página de arranque: qué se abre con Windows y un interruptor para cada uno.

use super::*;
use crate::{
    Starter as Row,
    startup::{self, Id, Item},
};
use std::collections::HashMap;
use windows::{Win32::Foundation::E_ACCESSDENIED, core::HRESULT};

/// La persona dijo que no al permiso de administrador.
const CANCELLED: HRESULT = HRESULT(0x8007_04C7_u32 as i32);

#[derive(Default)]
pub struct Startup {
    list: Vec<Item>,
    icons: HashMap<String, Image>,
    loaded: bool,
    turn: u32,
}

impl State {
    pub fn show_startup(&self) {
        let (ui, l, u) = (self.ui(), self.lang, &self.startup);
        let admin = sys::is_admin();
        let rows = u.list.iter().map(|i| {
            let place = l.of(i.id.place.text());
            let about = if i.missing {
                l.pick("El archivo ya no existe, así que no se abre nada", "The file is gone, so nothing opens").to_string()
            } else if i.locked {
                l.pick("Lo decide la organización que administra este equipo", "Set by the organisation that manages this PC").into()
            } else {
                [i.maker.as_str(), place].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  ·  ")
            };
            Row {
                id: i.id.to_string().into(),
                name: i.name.as_str().into(),
                about: about.into(),
                initial: i.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into(),
                icon: u.icons.get(&i.icon).cloned().unwrap_or_default(),
                has_icon: u.icons.contains_key(&i.icon),
                on: i.on,
                locked: i.locked,
                warn: i.missing,
                shield: i.id.shared && !admin,
                can_show: !i.path.is_empty() && !i.missing,
            }
        });
        put!(ui, get_starters, set_starters, rows.collect());
        let on = u.list.iter().filter(|i| i.on && !i.missing).count() as u64;
        ui.set_startup_note(if !u.loaded {
            l.pick("Leyendo lo que se abre con Windows…", "Reading what opens with Windows…").into()
        } else {
            format!(
                "{} {}. {}", l.count(on, APPS.0, APPS.1), if on == 1 { l.pick("se abre con Windows", "opens with Windows") } else { l.pick("se abren con Windows", "open with Windows") },
                l.pick("Apagar no borra nada: el cambio vale desde el próximo inicio.", "Turning one off deletes nothing, and takes effect next time you sign in."),
            ).into()
        });
    }
}

pub fn load(state: &Shared) {
    let (weak, turn) = {
        let mut s = state.borrow_mut();
        s.startup.turn += 1;
        (s.ui.clone(), s.startup.turn)
    };
    thread::spawn(move || {
        let send = |change: Box<dyn FnOnce(&mut Startup) + Send>| {
            let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
                let mut s = state.borrow_mut();
                if s.startup.turn == turn {
                    change(&mut s.startup);
                    s.show_startup();
                }
            }));
        };
        let mut list = startup::read();
        // Arriba lo que se abre de verdad. Al cambiar un interruptor nadie se mueve de sitio hasta la próxima lectura.
        list.sort_by_cached_key(|i| (!i.on || i.missing, fold(&i.name)));
        let icons: Vec<String> = list.iter().filter(|i| !i.missing && !i.icon.starts_with(r"\\")).map(|i| i.icon.clone()).collect();
        send(Box::new(move |s| { s.list = list; s.loaded = true }));
        let mut ready = Vec::new();
        launch::load_icons(icons.clone(), |i, icon| ready.push((icons[i].clone(), icon)));
        send(Box::new(move |s| s.icons.extend(ready.into_iter().map(|(name, icon)| (name, Image::from_rgba8_premultiplied(icon))))));
    });
}

pub fn switch(state: &Shared, id: &str) {
    let s = state.borrow();
    let ui = s.ui();
    let Some(item) = s.startup.list.iter().find(|i| i.id.to_string() == id) else { return };
    if ui.get_switching() || item.locked {
        return;
    }
    let (id, on, weak) = (item.id.clone(), !item.on, s.ui.clone());
    ui.set_switching(true);
    thread::spawn(move || {
        let mut result = startup::set(&id, on);
        if id.shared && !sys::is_admin() && result.as_ref().is_err_and(|e| e.code() == E_ACCESSDENIED) {
            result = startup::set_elevated(&id, on);
        }
        // Se enseña lo que dice Windows, no lo que se intentó.
        let now = { let _com = sys::Com::new(); startup::state(&id) };
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| finished(state, &ui, &id, on, result.err(), now.ok())));
    });
}

fn finished(state: &Shared, ui: &MainWindow, id: &Id, wanted: bool, error: Option<windows::core::Error>, now: Option<bool>) {
    let mut s = state.borrow_mut();
    let l = s.lang;
    ui.set_switching(false);
    let mut name = String::new();
    if let Some(i) = s.startup.list.iter_mut().find(|i| i.id == *id) {
        i.on = now.unwrap_or(i.on);
        name = i.name.clone();
    }
    s.show_startup();
    if now != Some(wanted) && !error.as_ref().is_some_and(|e| e.code() == CANCELLED) {
        let why = error.map_or(l.pick("Windows no aceptó el cambio.", "Windows didn't accept the change.").to_string(), |e| e.message());
        s.tell(format!("{} {name}", if wanted { l.pick("No se pudo encender", "Couldn't turn on") } else { l.pick("No se pudo apagar", "Couldn't turn off") }), why, vec![]);
    }
}

pub fn reveal(state: &Shared, id: &str) {
    if let Some(i) = state.borrow().startup.list.iter().find(|i| i.id.to_string() == id) {
        let _ = crate::leftovers::reveal(&i.path);
    }
}
