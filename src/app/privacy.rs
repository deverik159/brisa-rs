//! La página de privacidad y optimización: un interruptor por ajuste y un botón para todos.

use super::*;
use crate::{
    Setting as Row,
    originals::Originals,
    privacy::{self, Page, Setting, Status},
};
use windows::core::Error;

const SETTINGS: ((&str, &str), (&str, &str)) = (("protección", "protection"), ("protecciones", "protections"));
const TWEAKS: ((&str, &str), (&str, &str)) = (("ajuste", "setting"), ("ajustes", "settings"));

#[derive(Default)]
pub struct Privacy {
    list: Vec<(Arc<Setting>, Status)>,
    loaded: bool,
}

fn store(home: &std::path::Path) -> Originals {
    Originals::open(home, "privacy")
}

fn read(home: &std::path::Path) -> Vec<(Arc<Setting>, Status)> {
    let _com = sys::Com::new();
    let store = store(home);
    privacy::catalogue().into_iter().map(|s| { let now = s.status(&store); (Arc::new(s), now) }).collect()
}

impl State {
    /// Lo de la pestaña que se está viendo.
    fn guarded(&self) -> impl Iterator<Item = &(Arc<Setting>, Status)> {
        let page = if self.ui().get_guard_tab() == 0 { Page::Privacy } else { Page::Speed };
        self.privacy.list.iter().filter(move |p| p.0.page == page)
    }
    /// Lo que activaría el botón de todos.
    fn unguarded(&self) -> Vec<Arc<Setting>> {
        self.guarded().filter(|p| p.0.advised && p.1 != Status::On).map(|p| p.0.clone()).collect()
    }
    pub fn show_privacy(&self) {
        let (ui, l, p) = (self.ui(), self.lang, &self.privacy);
        let mut last = None;
        let rows = self.guarded().map(|(s, status)| {
            let first = last != Some(s.group);
            last = Some(s.group);
            let hidden = *status == Status::Hidden;
            Row {
                id: s.id.into(),
                group: if first { l.of(s.group).into() } else { SharedString::new() },
                name: l.of(s.title).into(),
                about: if hidden { l.pick("Windows solo deja ver si está activo a un administrador.", "Windows only lets an administrator see whether this is on.").into() } else { l.of(s.about).into() },
                on: *status == Status::On,
                shield: s.needs_admin(),
                warn: hidden || s.warning.is_some(),
            }
        });
        put!(ui, get_protections, set_protections, rows.collect());
        let (on, all) = (self.guarded().filter(|p| p.1 == Status::On).count(), self.guarded().count());
        ui.set_can_protect(!self.unguarded().is_empty());
        ui.set_privacy_note(if !p.loaded {
            l.pick("Leyendo los ajustes de Windows…", "Reading Windows settings…").into()
        } else if ui.get_guard_tab() == 1 {
            format!("{on} {} {all} {}. {}", l.pick("de", "of"), l.pick("activados", "on"),
                l.pick("Cada interruptor se puede deshacer.", "Every switch can be undone.")).into()
        } else {
            format!("{on} {} {} {}. {}", l.pick("de", "of"), all, l.pick("protecciones activas", "protections on"),
                l.pick("Cada interruptor se puede deshacer.", "Every switch can be undone.")).into()
        });
    }
}

pub fn load(state: &Shared) {
    let (weak, home) = { let s = state.borrow(); (s.ui.clone(), s.home.clone()) };
    thread::spawn(move || {
        let list = read(&home);
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            // Si mientras tanto se pulsó un interruptor, vale lo que diga ese cambio.
            if !ui.get_protecting() {
                let mut s = state.borrow_mut();
                s.privacy = Privacy { list, loaded: true };
                s.show_privacy();
            }
        }));
    });
}

pub fn switch(state: &Shared, id: &str) {
    let found = state.borrow().privacy.list.iter().find(|p| p.0.id == id).cloned();
    let Some((s, status)) = found else { return };
    if let Some(page) = s.open {
        let mut st = state.borrow_mut();
        let l = st.lang;
        let q = Question {
            title: l.pick("Se cambia en Configuración", "It's changed in Settings").into(),
            text: if status == Status::On { l.pick("Abre «Elementos de la barra de tareas» y enciende «Widgets».", "Open “Taskbar items” and turn “Widgets” on.") } else { l.pick("Windows protege este ajuste y rechaza a los demás programas, también como administrador. Abre «Elementos de la barra de tareas» y apaga «Widgets».", "Windows protects this setting and refuses other apps, even as administrator. Open “Taskbar items” and turn “Widgets” off.") }.into(),
            ok: l.pick("Abrir Configuración", "Open Settings").into(),
            cancel: l.pick("Cancelar", "Cancel").into(),
            ..Default::default()
        };
        return st.ask(q, vec![], Ask::Settings(page, s));
    }
    if status != Status::On && let Some(warning) = s.warning {
        let mut st = state.borrow_mut();
        let l = st.lang;
        let q = Question {
            title: format!("{}{}?", l.pick("¿", ""), l.of(s.title)).into(),
            text: l.pick("Se nota al reiniciar Windows, y puedes volver a encenderlo aquí.", "It takes effect after you restart Windows, and you can turn it back on here.").into(),
            warning: l.of(warning).into(),
            ok: l.pick("Apagarlo", "Turn off").into(),
            cancel: l.pick("Dejarlo como está", "Leave it as it is").into(),
        };
        return st.ask(q, vec![], Ask::Lower(s));
    }
    change(state, vec![s], status != Status::On, false);
}

/// Abre Configuración y espera unos minutos a que la persona lo cambie, para enseñarlo aquí.
pub fn settings(state: &Shared, page: &'static str, s: Arc<Setting>) {
    if crate::originals::sandbox::prefix().is_some() {
        return;
    }
    let (weak, home) = { let s = state.borrow(); (s.ui.clone(), s.home.clone()) };
    let before = s.status(&store(&home));
    let _ = sys::shell_open(page, None, windows::core::PCWSTR::null());
    thread::spawn(move || {
        for _ in 0..300 {
            thread::sleep(std::time::Duration::from_secs(1));
            if s.status(&store(&home)) != before {
                let _ = weak.upgrade_in_event_loop(|_| with_state(load));
                return;
            }
        }
    });
}

/// Con el aviso ya leído y aceptado.
pub fn lower(state: &Shared, s: Arc<Setting>) {
    change(state, vec![s], true, false);
}

pub fn tab(state: &Shared, tab: i32) {
    let s = state.borrow();
    s.ui().set_guard_tab(tab);
    s.show_privacy();
}

pub fn ask_all(state: &Shared) {
    let mut s = state.borrow_mut();
    let l = s.lang;
    let off = s.unguarded();
    let words = if s.ui().get_guard_tab() == 0 { SETTINGS } else { TWEAKS };
    if off.is_empty() || s.ui().get_protecting() {
        return;
    }
    let has = |id: &str| off.iter().any(|s| s.id == id);
    let (speech, capture) = (has("speech"), has("capture"));
    let admin = off.iter().any(|s| s.needs_admin());
    let q = Question {
        title: format!("{} {}?", l.pick("¿Activar", "Turn on"), l.count(off.len() as u64, words.0, words.1)).into(),
        text: if admin { l.pick("Windows pedirá permiso de administrador una sola vez.", "Windows will ask for administrator permission just once.").into() } else { SharedString::new() },
        warning: if speech { l.pick("El dictado con Windows + H deja de funcionar. Puedes deshacerlo con su interruptor.", "Dictation with Windows + H stops working. You can undo it with its switch.").into() } else if capture { l.pick("Deja de poder grabarse la pantalla con Windows + G. Puedes deshacer cada uno con su interruptor.", "Recording the screen with Windows + G stops working. You can undo each one with its switch.").into() } else { SharedString::new() },
        ok: l.pick("Activar", "Turn on").into(),
        cancel: l.pick("Cancelar", "Cancel").into(),
    };
    let mut items: Vec<SharedString> = off.iter().take(9).map(|s| l.of(s.title).into()).collect();
    if off.len() > 9 {
        items.push(format!("{} {}", l.pick("y otras", "and more:"), off.len() - 9).into());
    }
    s.ask(q, items, Ask::Protect);
}

pub fn all(state: &Shared) {
    let off = state.borrow().unguarded();
    change(state, off, true, true);
}

fn change(state: &Shared, chosen: Vec<Arc<Setting>>, on: bool, several: bool) {
    let s = state.borrow();
    let (ui, weak, home) = (s.ui(), s.ui.clone(), s.home.clone());
    if ui.get_protecting() {
        return;
    }
    ui.set_protecting(true);
    let restart = chosen.iter().any(|s| s.warning.is_some());
    thread::spawn(move || {
        let refs: Vec<&Setting> = chosen.iter().map(Arc::as_ref).collect();
        let failed = privacy::change(&refs, on, &mut store(&home));
        let list = read(&home);
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_protecting(false);
            let mut s = state.borrow_mut();
            s.privacy = Privacy { list, loaded: true };
            s.show_privacy();
            finished(&mut s, failed, on, several, restart);
        }));
    });
}

fn finished(s: &mut State, mut failed: Vec<(&'static str, Error)>, on: bool, several: bool, restart: bool) {
    let l = s.lang;
    let refused = failed.len();
    failed.retain(|(_, e)| e.code() != sys::CANCELLED);
    if !failed.is_empty() {
        let title = |id: &str| s.privacy.list.iter().find(|p| p.0.id == id).map_or("", |p| l.of(p.0.title));
        let items = failed.iter().map(|(id, e)| format!("{}: {}", title(id), e.message()).into()).collect();
        let what = if on { l.pick("No se pudo activar", "Couldn't turn on") } else { l.pick("No se pudo deshacer", "Couldn't undo") };
        s.tell(what.into(), l.pick("Windows no aceptó estos cambios; lo demás quedó como lo ves.", "Windows didn't accept these changes; the rest is as shown.").into(), items);
    } else if refused > 0 {
        // La persona dijo que no al permiso: no hay nada que contar.
    } else if restart {
        s.tell(l.pick("Reinicia Windows para terminar", "Restart Windows to finish").into(), l.pick("El cambio está guardado y se nota en el próximo inicio.", "The change is saved and takes effect the next time Windows starts.").into(), vec![]);
    } else if several && s.unguarded().is_empty() {
        let title = if s.ui().get_guard_tab() == 0 { l.pick("Todo protegido", "Everything is protected") } else { l.pick("Lo recomendado está puesto", "The recommended settings are on") };
        s.tell(title.into(), l.pick("Algunos cambios se notan al reiniciar Windows.", "Some changes show after you restart Windows.").into(), vec![]);
    }
}
