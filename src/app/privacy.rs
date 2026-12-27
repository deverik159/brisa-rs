//! La página de privacidad: un interruptor por ajuste y un botón para todos.

use super::*;
use crate::{
    Setting as Row,
    originals::Originals,
    privacy::{self, Setting, Status},
};
use windows::core::Error;

const SETTINGS: ((&str, &str), (&str, &str)) = (("protección", "protection"), ("protecciones", "protections"));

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
    pub fn show_privacy(&self) {
        let (ui, l, p) = (self.ui(), self.lang, &self.privacy);
        let mut last = None;
        let rows = p.list.iter().map(|(s, status)| {
            let first = last != Some(s.shared);
            last = Some(s.shared);
            let hidden = *status == Status::Hidden;
            Row {
                id: s.id.into(),
                group: match (first, s.shared) {
                    (true, false) => l.pick("Tu cuenta", "Your account").into(),
                    (true, true) => l.pick("Todo el equipo", "The whole PC").into(),
                    _ => SharedString::new(),
                },
                name: l.of(s.title).into(),
                about: if hidden { l.pick("Windows solo deja ver si está activo a un administrador.", "Windows only lets an administrator see whether this is on.").into() } else { l.of(s.about).into() },
                on: *status == Status::On,
                shield: s.needs_admin(),
                warn: hidden,
            }
        });
        put!(ui, get_protections, set_protections, rows.collect());
        let on = p.list.iter().filter(|p| p.1 == Status::On).count();
        ui.set_can_protect(on < p.list.len());
        ui.set_privacy_note(if !p.loaded {
            l.pick("Leyendo los ajustes de Windows…", "Reading Windows settings…").into()
        } else {
            format!("{on} {} {} {}. {}", l.pick("de", "of"), p.list.len(), l.pick("protecciones activas", "protections on"),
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
    if let Some((s, status)) = found {
        change(state, vec![s], status != Status::On, false);
    }
}

pub fn ask_all(state: &Shared) {
    let mut s = state.borrow_mut();
    let l = s.lang;
    let off: Vec<_> = s.privacy.list.iter().filter(|p| p.1 != Status::On).map(|p| p.0.clone()).collect();
    if off.is_empty() || s.ui().get_protecting() {
        return;
    }
    let speech = off.iter().any(|s| s.id == "speech");
    let admin = off.iter().any(|s| s.needs_admin());
    let q = Question {
        title: format!("{} {}?", l.pick("¿Activar", "Turn on"), l.count(off.len() as u64, SETTINGS.0, SETTINGS.1)).into(),
        text: if admin { l.pick("Windows pedirá permiso de administrador una sola vez.", "Windows will ask for administrator permission just once.").into() } else { SharedString::new() },
        warning: if speech { l.pick("El dictado con Windows + H deja de funcionar. Puedes deshacerlo con su interruptor.", "Dictation with Windows + H stops working. You can undo it with its switch.").into() } else { SharedString::new() },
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
    let off = state.borrow().privacy.list.iter().filter(|p| p.1 != Status::On).map(|p| p.0.clone()).collect();
    change(state, off, true, true);
}

fn change(state: &Shared, chosen: Vec<Arc<Setting>>, on: bool, several: bool) {
    let s = state.borrow();
    let (ui, weak, home) = (s.ui(), s.ui.clone(), s.home.clone());
    if ui.get_protecting() {
        return;
    }
    ui.set_protecting(true);
    thread::spawn(move || {
        let refs: Vec<&Setting> = chosen.iter().map(Arc::as_ref).collect();
        let failed = privacy::change(&refs, on, &mut store(&home));
        let list = read(&home);
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_protecting(false);
            let mut s = state.borrow_mut();
            s.privacy = Privacy { list, loaded: true };
            s.show_privacy();
            finished(&mut s, failed, on, several);
        }));
    });
}

fn finished(s: &mut State, mut failed: Vec<(&'static str, Error)>, on: bool, several: bool) {
    let l = s.lang;
    failed.retain(|(_, e)| e.code() != sys::CANCELLED);
    if !failed.is_empty() {
        let title = |id: &str| s.privacy.list.iter().find(|p| p.0.id == id).map_or("", |p| l.of(p.0.title));
        let items = failed.iter().map(|(id, e)| format!("{}: {}", title(id), e.message()).into()).collect();
        let what = if on { l.pick("No se pudo activar", "Couldn't turn on") } else { l.pick("No se pudo deshacer", "Couldn't undo") };
        s.tell(what.into(), l.pick("Windows no aceptó estos cambios; lo demás quedó como lo ves.", "Windows didn't accept these changes; the rest is as shown.").into(), items);
    } else if several && s.privacy.list.iter().all(|p| p.1 == Status::On) {
        s.tell(l.pick("Todo protegido", "Everything is protected").into(), l.pick("Algunos cambios se notan al reiniciar Windows.", "Some changes show after you restart Windows.").into(), vec![]);
    }
}
