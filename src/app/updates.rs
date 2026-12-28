//! Las páginas de actualizaciones y del teclado.

use super::*;
use crate::{
    Fresh, keyboard,
    updates::{self, Trouble, Update},
};

#[derive(Default)]
pub struct Updates {
    list: Vec<Update>,
    checked: bool,
    trouble: Option<Trouble>,
    now: Option<String>,
    stop: Arc<AtomicBool>,
    pub auto: bool,
}

const AUTO: &str = "check-updates.txt";

fn explain(l: Lang, t: &Trouble) -> String {
    match t {
        Trouble::Missing => l.pick("No encontré winget. Instala «Instalador de aplicación» desde Microsoft Store.", "I couldn't find winget. Install “App Installer” from the Microsoft Store.").into(),
        Trouble::Said(s) => s.clone(),
    }
}

impl State {
    pub fn show_updates(&self) {
        let (ui, l, u) = (self.ui(), self.lang, &self.updates);
        let rows = u.list.iter().map(|x| {
            let name = fold(&x.name);
            let icon = self.apps.iter().position(|a| a.folded == name).and_then(|i| self.icons[i].clone());
            Fresh {
                id: x.id.as_str().into(),
                name: x.name.as_str().into(),
                about: format!("{}  →  {}", x.old, x.new).into(),
                initial: x.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into(),
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                working: u.now.as_ref() == Some(&x.id),
            }
        });
        put!(ui, get_updates, set_updates, rows.collect());
        ui.set_updates_auto(u.auto);
        ui.set_updates_note(if ui.get_checking() {
            l.pick("Preguntando a winget por versiones nuevas. Esto usa internet…", "Asking winget for new versions. This uses the internet…").into()
        } else if let Some(t) = &u.trouble {
            explain(l, t).into()
        } else if let Some(x) = u.now.as_ref().and_then(|id| u.list.iter().find(|x| x.id == *id)) {
            format!("{} {}… {}", l.pick("Actualizando", "Updating"), x.name, l.pick("Puede tardar unos minutos.", "It can take a few minutes.")).into()
        } else if !u.checked {
            l.pick("Busca versiones nuevas de tus programas con winget, el gestor de Windows.", "Look for new versions of your apps with winget, the Windows package manager.").into()
        } else if u.list.is_empty() {
            l.pick("Todo lo que winget reconoce está al día.", "Everything winget knows about is up to date.").into()
        } else {
            format!("{} {}.", l.count(u.list.len() as u64, APPS.0, APPS.1), if u.list.len() == 1 { l.pick("tiene una versión nueva", "has a new version") } else { l.pick("tienen una versión nueva", "have a new version") }).into()
        });
    }
}

/// Lee si la persona quiere que se busque al abrir Brisa.
pub fn start(state: &Shared) {
    let auto = { let mut s = state.borrow_mut(); let auto = s.home.join(AUTO).is_file(); s.updates.auto = auto; s.show_updates(); auto };
    if auto {
        check(state);
    }
}
pub fn switch_auto(state: &Shared) {
    let mut s = state.borrow_mut();
    s.updates.auto = !s.updates.auto;
    if s.updates.auto { s.save(AUTO, vec!["1".into()]) } else { let _ = fs::remove_file(s.home.join(AUTO)); }
    s.show_updates();
}

pub fn check(state: &Shared) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    if ui.get_checking() || ui.get_updating() {
        return;
    }
    ui.set_checking(true);
    s.updates.trouble = None;
    s.show_updates();
    let weak = s.ui.clone();
    thread::spawn(move || {
        let found = updates::check();
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_checking(false);
            let mut s = state.borrow_mut();
            s.updates.checked = true;
            match found {
                Ok(l) => s.updates.list = l,
                Err(t) => s.updates.trouble = Some(t),
            }
            s.show_updates();
        }));
    });
}

/// Con un identificador vacío, todos.
pub fn ask(state: &Shared, id: &str) {
    let mut s = state.borrow_mut();
    let (l, ui) = (s.lang, s.ui());
    let chosen: Vec<Update> = s.updates.list.iter().filter(|x| id.is_empty() || x.id == id).cloned().collect();
    if chosen.is_empty() || ui.get_checking() || ui.get_updating() {
        return;
    }
    let mut items: Vec<SharedString> = chosen.iter().take(8).map(|x| format!("{}   {}  →  {}", x.name, x.old, x.new).into()).collect();
    if chosen.len() > 8 {
        items.push(format!("{} {}", l.pick("y otros", "and more:"), chosen.len() - 8).into());
    }
    let q = Question {
        title: format!("{} {}?", l.pick("¿Actualizar", "Update"), if let [one] = chosen.as_slice() { one.name.clone() } else { l.count(chosen.len() as u64, APPS.0, APPS.1) }).into(),
        text: l.pick("Se instalan sin preguntar, winget acepta sus licencias en tu nombre y Windows puede pedirte permiso.", "They install without asking, winget accepts their licences for you, and Windows may ask for permission.").into(),
        warning: l.pick("Guarda tu trabajo y ciérralos antes.", "Save your work and close them first.").into(),
        ok: l.pick("Actualizar", "Update").into(),
        cancel: l.pick("Cancelar", "Cancel").into(),
    };
    s.ask(q, items, Ask::Update(chosen.into_iter().map(|x| x.id).collect()));
}

pub fn stop(state: &Shared) {
    let s = state.borrow();
    s.updates.stop.store(true, Ordering::Relaxed);
    s.ui().set_stopping(true);
}

pub fn install(state: &Shared, ids: Vec<String>) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    ui.set_updating(true);
    ui.set_stopping(false);
    ui.set_updating_many(ids.len() > 1);
    s.updates.stop = Default::default();
    let (weak, stop) = (s.ui.clone(), s.updates.stop.clone());
    thread::spawn(move || {
        let (mut done, mut reboot, mut failed) = (0, false, Vec::new());
        for id in &ids {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let now = Some(id.clone());
            let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| { let mut s = state.borrow_mut(); s.updates.now = now; s.show_updates() }));
            match updates::install(id) {
                Ok(again) => { done += 1; reboot |= again; }
                Err(t) => failed.push((id.clone(), t)),
            }
        }
        let halted = done + failed.len() < ids.len();
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_updating(false);
            {
                let mut s = state.borrow_mut();
                s.updates.now = None;
                let l = s.lang;
                let title = if done == 0 { l.pick("No se actualizó ningún programa", "No app was updated").to_string() } else { l.count(done as u64, ("programa actualizado", "app updated"), ("programas actualizados", "apps updated")) };
                let mut text = if !failed.is_empty() { l.pick("No se pudo con:", "These couldn't be updated:") } else if halted { l.pick("Se detuvo antes de terminar la lista.", "It stopped before the end of the list.") } else { l.pick("Todo salió bien.", "Everything went well.") }.to_string();
                if reboot {
                    text = format!("{} {text}", l.pick("Reinicia el equipo para terminar.", "Restart your PC to finish."));
                }
                let items = failed.iter().map(|(id, t)| format!("{}: {}", s.updates.list.iter().find(|x| x.id == *id).map_or(id.as_str(), |x| &x.name), explain(l, t)).into()).collect();
                s.tell(title, text, items);
            }
            check(state);
        }));
    });
}

/// Pregunta a GitHub si hay una Brisa más nueva. Solo cuando la persona lo pide.
pub fn brisa(state: &Shared) {
    let weak = state.borrow().ui.clone();
    thread::spawn(move || {
        let found = updates::newer();
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            let mut s = state.borrow_mut();
            if ui.get_asking() {
                return;
            }
            let l = s.lang;
            match found {
                Ok(Some(v)) => {
                    let q = Question {
                        title: format!("{} {v}", l.pick("Hay una versión nueva:", "There is a new version:")).into(),
                        text: l.pick("Se abrirá su página en GitHub. Descárgala, cierra Brisa y sustituye el archivo; tus ajustes se conservan.", "Its page on GitHub will open. Download it, close Brisa and replace the file; your settings are kept.").into(),
                        ok: l.pick("Ver la descarga", "See the download").into(),
                        cancel: l.pick("Ahora no", "Not now").into(),
                        ..Default::default()
                    };
                    s.ask(q, vec![], Ask::Release);
                }
                Ok(None) => s.tell(l.pick("Tienes la última versión", "You have the latest version").into(), format!("Brisa {}", env!("CARGO_PKG_VERSION")), vec![]),
                Err(_) => s.tell(l.pick("No se pudo buscar", "Couldn't check").into(), l.pick("Revisa tu conexión e inténtalo más tarde.", "Check your connection and try again later.").into(), vec![]),
            }
        }));
    });
}

// ---------- Teclado ----------

pub fn find_keyboard(state: &Shared) {
    let weak = state.borrow().ui.clone();
    thread::spawn(move || {
        let name = keyboard::find();
        let _ = weak.upgrade_in_event_loop(move |ui| ui.set_keyboard(name.map(|n| if n.to_uppercase().starts_with("AULA") { n } else { format!("AULA {n}") }).unwrap_or_default().into()));
    });
}
pub fn open_hub(state: &Shared) {
    if let Err(e) = keyboard::open_hub() {
        let mut s = state.borrow_mut();
        let l = s.lang;
        let why = if e.message() == "browser" { l.pick("AULA HUB necesita Microsoft Edge o Google Chrome.", "AULA HUB needs Microsoft Edge or Google Chrome.").into() } else { e.message() };
        s.tell(l.pick("No se pudo abrir AULA HUB", "Couldn't open AULA HUB").into(), why, vec![]);
    }
}
