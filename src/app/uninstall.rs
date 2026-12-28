//! La página de desinstalar: la lista de programas, la espera al desinstalador y la revisión de restos.

use super::*;
use crate::{
    Left, Program as Row,
    leftovers::{self, Check, Node, Scanner},
    programs::{self, Program, Source},
};
use std::{
    collections::HashMap,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
use windows::core::{Error, HRESULT};

const ITEMS: ((&str, &str), (&str, &str)) = (("elemento", "item"), ("elementos", "items"));
/// Elementos que se enseñan de cada carpeta; dibujar miles haría lenta la ventana.
const SHOWN: usize = 300;
/// La persona dijo que no al permiso de administrador.
const CANCELLED: HRESULT = HRESULT(0x8007_04C7_u32 as i32);

#[derive(Default)]
pub struct Uninstaller {
    list: Vec<Program>,
    icons: HashMap<String, Image>,
    loaded: bool,
    /// Cada lectura lleva un número, para descartar las que llegan tarde.
    turn: u32,
    left: Vec<Node>,
    left_name: String,
}

impl State {
    pub fn show_programs(&self) {
        let (ui, l, u) = (self.ui(), self.lang, &self.uninstaller);
        let q = fold(ui.get_programs_query().trim());
        let fits = |p: &Program, filter: i32| match filter {
            1 => p.source != Source::Store,
            2 => p.source == Source::Store,
            _ => true,
        };
        ui.set_programs_counts(model((0..3).map(|f| u.list.iter().filter(|p| fits(p, f)).count() as i32).collect()));
        let mut found: Vec<&Program> = u.list.iter().filter(|p| fits(p, ui.get_programs_filter()) && (fold(&p.name).contains(&q) || fold(&p.publisher).contains(&q))).collect();
        found.sort_by_cached_key(|p| (if ui.get_by_size() { u64::MAX - p.size } else { 0 }, fold(&p.name)));
        let most = found.iter().map(|p| p.size).max().unwrap_or(0).max(1);
        let rows = found.iter().map(|p| Row {
            id: p.id.as_str().into(),
            name: p.name.as_str().into(),
            about: if p.orphan {
                l.pick("Su desinstalador ya no existe", "Its uninstaller is gone").into()
            } else {
                [&p.publisher, &p.version].iter().filter(|s| !s.is_empty()).map(|s| s.as_str()).collect::<Vec<_>>().join("  ·  ").into()
            },
            size: if p.size > 0 { l.size(p.size).into() } else { SharedString::new() },
            initial: p.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into(),
            icon: u.icons.get(&p.id).cloned().unwrap_or_default(),
            has_icon: u.icons.contains_key(&p.id),
            share: p.size as f32 / most as f32,
            orphan: p.orphan,
        });
        put!(ui, get_programs, set_programs, rows.collect());
        if !ui.get_removing() {
            ui.set_programs_note(if !u.loaded {
                l.pick("Leyendo los programas instalados…", "Reading your installed apps…").into()
            } else if found.is_empty() {
                l.pick("No hay ningún programa con ese nombre.", "No app has that name.").into()
            } else {
                format!("{}. {}", l.count(found.len() as u64, APPS.0, APPS.1), l.pick("Al terminar, Brisa busca lo que hayan dejado.", "Afterwards, Brisa looks for anything they leave behind.")).into()
            });
        }
    }

    pub fn show_left(&self) {
        let (ui, l, u) = (self.ui(), self.lang, &self.uninstaller);
        if u.left.is_empty() {
            ui.set_left_title(SharedString::new());
            return;
        }
        ui.set_left_title(format!("{} {}", l.pick("Restos de", "Leftovers from"), u.left_name).into());
        let mut rows = Vec::new();
        flatten(&u.left, 0, l, &mut rows);
        put!(ui, get_left_items, set_left_items, rows);
        let chosen = self.chosen();
        let sum = |n: &mut dyn Iterator<Item = u64>| l.size(n.sum());
        ui.set_left_ready(!chosen.is_empty());
        if !ui.get_removing() {
            ui.set_left_note(format!(
                "{} {}, {} {}", sum(&mut u.left.iter().map(|n| n.size)), l.pick("encontrados", "found"), sum(&mut chosen.iter().map(|n| n.size)), l.pick("marcados", "ticked"),
            ).into());
        }
    }

    fn chosen(&self) -> Vec<&Node> {
        let mut out = Vec::new();
        self.uninstaller.left.iter().for_each(|n| n.chosen(&mut out));
        out
    }

    fn busy_with(&self, text: String) {
        let ui = self.ui();
        ui.set_programs_note(text.as_str().into());
        ui.set_left_note(text.into());
    }
}

fn flatten(nodes: &[Node], depth: i32, l: Lang, out: &mut Vec<Left>) {
    for n in nodes.iter().take(if depth == 0 { usize::MAX } else { SHOWN }) {
        let reason = n.reason.map(|r| l.of(r.text()).to_string()).unwrap_or_default();
        out.push(Left {
            path: n.path.as_str().into(),
            name: n.name().into(),
            reason: if n.in_use { format!("{reason}, {}", l.pick("en uso ahora", "in use now")).into() } else { reason.into() },
            size: l.size(n.size).into(),
            depth,
            kind: i32::from(n.folder),
            check: match n.check() { Check::Off => 0, Check::On => 1, Check::Part => 2 },
            can_open: n.can_open,
            open: n.open,
            warn: n.in_use,
        });
        if n.open && let Some(children) = &n.children {
            flatten(children, depth + 1, l, out);
        }
    }
    if depth > 0 && nodes.len() > SHOWN {
        let more = l.count((nodes.len() - SHOWN) as u64, ITEMS.0, ITEMS.1);
        out.push(Left { name: format!("{more} {}", l.pick("más, que siguen la casilla de su carpeta", "more, which follow their folder's tick")).into(), depth, kind: 2, ..Default::default() });
    }
}

/// Lee la lista en segundo plano: primero los de escritorio, luego la Store, los iconos y los tamaños que faltan.
pub fn load(state: &Shared) {
    let (weak, turn) = {
        let mut s = state.borrow_mut();
        s.uninstaller.turn += 1;
        (s.ui.clone(), s.uninstaller.turn)
    };
    thread::spawn(move || {
        let send = |change: Box<dyn FnOnce(&mut Uninstaller) + Send>| {
            let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
                let mut s = state.borrow_mut();
                if s.uninstaller.turn == turn {
                    change(&mut s.uninstaller);
                    s.show_programs();
                }
            }));
        };
        let mut all = programs::read_all(false);
        let desktop = all.clone();
        // La Store tarda más. En una recarga se conserva la lista anterior hasta tener la completa.
        send(Box::new(move |u| if !u.loaded { u.list = desktop }));
        all.extend(programs::store().unwrap_or_default());
        let list = all.clone();
        send(Box::new(move |u| { u.list = list; u.loaded = true }));

        let with_icon: Vec<&Program> = all.iter().filter(|p| p.source == Source::Store || programs::is_file(&p.icon) && [".exe", ".ico"].iter().any(|e| p.icon.to_lowercase().ends_with(e))).collect();
        let mut icons = Vec::new();
        launch::load_icons(with_icon.iter().map(|p| p.icon.clone()).collect(), |i, icon| icons.push((with_icon[i].id.clone(), icon)));
        send(Box::new(move |u| u.icons.extend(icons.into_iter().map(|(id, icon)| (id, Image::from_rgba8_premultiplied(icon))))));

        // Muchos, como los juegos de Steam, no dicen cuánto ocupan.
        let sizes: HashMap<String, u64> = all.iter().filter(|p| p.size == 0).map(|p| (p.id.clone(), leftovers::own_size(p, &all))).collect();
        send(Box::new(move |u| u.list.iter_mut().for_each(|p| if let Some(s) = sizes.get(&p.id) { p.size = *s })));
    });
}

pub fn ask(state: &Shared, id: &str) {
    let mut s = state.borrow_mut();
    let l = s.lang;
    let Some(p) = s.uninstaller.list.iter().find(|p| p.id == id).cloned() else { return };
    if s.ui().get_removing() || s.ui().get_asking() {
        return;
    }
    let (title, text) = if p.orphan {
        (format!("{} {}", l.pick("Falta el desinstalador de", "The uninstaller is missing for"), p.name),
         l.pick("Windows no puede quitarlo sin él, pero Brisa puede buscar los archivos que quedaron.", "Windows can't remove it without one, but Brisa can look for the files it left."))
    } else if p.source == Source::Store {
        (format!("{}{}?", l.pick("¿Desinstalar ", "Uninstall "), p.name),
         l.pick("Se quitará de tu cuenta junto con sus datos. Puedes volver a instalarla desde Microsoft Store.", "It will be removed from your account along with its data. You can install it again from Microsoft Store."))
    } else {
        (format!("{}{}?", l.pick("¿Desinstalar ", "Uninstall "), p.name),
         l.pick("Se abrirá su propio desinstalador. Cuando termine, Brisa buscará lo que haya dejado.", "Its own uninstaller will open. When it finishes, Brisa will look for anything it left."))
    };
    let q = Question {
        title: title.into(),
        text: text.into(),
        ok: if p.orphan { l.pick("Buscar restos", "Find leftovers") } else { l.pick("Desinstalar", "Uninstall") }.into(),
        cancel: l.pick("Cancelar", "Cancel").into(),
        ..Default::default()
    };
    s.ask(q, vec![], Ask::Uninstall(Box::new(p)));
}

enum End {
    /// No se quitó: la persona lo canceló o dejó de esperar.
    Kept,
    Failed(String),
    /// Lo que dejó, los programas parecidos que siguen y si hay que reiniciar para terminar.
    Removed(Vec<Node>, Vec<String>, bool),
}

pub fn uninstall(state: &Shared, p: Program) {
    let (ui, l) = { let s = state.borrow(); (s.ui(), s.lang) };
    ui.set_removing(true);
    state.borrow().busy_with(format!("{} {}…", l.pick("Desinstalando", "Uninstalling"), p.name));
    let weak = ui.as_weak();
    thread::spawn(move || {
        let removed = match p.source {
            _ if p.orphan => Ok(Some(false)),
            Source::Store => programs::remove_store_app(&p).map(|()| Some(false)),
            _ => run_uninstaller(&p, &weak),
        };
        let end = match removed {
            Ok(Some(reboot)) => {
                let text = format!("{} {}…", l.pick("Buscando restos de", "Looking for leftovers from"), p.name);
                let _ = weak.upgrade_in_event_loop(move |_| with_state(|s| { close_waiting(s); s.borrow().busy_with(text) }));
                End::Removed(Scanner::for_this_pc(&p).scan(&p), if p.orphan { vec![] } else { programs::companions(&p, &programs::read_all(false)) }, reboot)
            }
            Ok(None) => End::Kept,
            Err(e) if e.code() == CANCELLED => End::Kept,
            Err(e) => End::Failed(e.message()),
        };
        let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| finished(state, p, end)));
    });
}

fn close_waiting(state: &Shared) {
    let mut s = state.borrow_mut();
    if matches!(s.pending, Some(Ask::Waiting(_))) {
        s.pending = None;
        s.ui().set_asking(false);
    }
}

/// Muchos desinstaladores se copian a otra carpeta y se cierran enseguida, así que mirar solo su proceso engaña.
/// Otros, como el de Armoury Crate, se borran de la lista de Windows al empezar y siguen trabajando un buen rato.
/// El programa se da por quitado cuando no está en la lista y se cerró todo lo que abrió su desinstalador.
/// Devuelve si pide reiniciar, o `None` si no se quitó.
fn run_uninstaller(p: &Program, weak: &Weak<MainWindow>) -> Result<Option<bool>, Error> {
    let _com = sys::Com::new();
    let (process, mut family) = programs::start_uninstaller(p)?;
    let (stop, done) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    #[derive(Clone, Copy, PartialEq)]
    enum Now { Working, Slow, Finishing }
    let show = |now: Now| {
        let (name, stop) = (p.name.clone(), if now == Now::Finishing { done.clone() } else { stop.clone() });
        let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
            let mut s = state.borrow_mut();
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let l = s.lang;
            let q = Question {
                title: format!("{} {name}", l.pick("Desinstalando", "Uninstalling")).into(),
                text: if now == Now::Finishing {
                    l.pick("Windows ya no lo tiene en su lista, pero su desinstalador sigue abierto. Deja que termine: Brisa continuará sola. Si ya acabó, pulsa «Ya terminó».", "Windows no longer lists it, but its uninstaller is still open. Let it finish: Brisa will carry on by itself. If it is already done, press “It's done”.")
                } else if now == Now::Slow {
                    l.pick("El programa sigue instalado. Si su desinstalador aún está abierto, termínalo. Si lo cancelaste, deja de esperar.", "The app is still installed. If its uninstaller is still open, finish it. If you cancelled it, stop waiting.")
                } else {
                    l.pick("Sigue los pasos de su desinstalador. Brisa continuará sola cuando termine.", "Follow the steps in its uninstaller. Brisa will carry on by itself when it finishes.")
                }.into(),
                ok: if now == Now::Finishing { l.pick("Ya terminó", "It's done").into() } else { SharedString::new() },
                cancel: if now == Now::Finishing { SharedString::new() } else { l.pick("Dejar de esperar", "Stop waiting").into() },
                ..Default::default()
            };
            s.ask(q, vec![], Ask::Waiting(stop));
        }));
    };
    show(Now::Working);
    let (mut closed, mut warned) = (None, false);
    let (mut quiet, mut finishing): (Option<Instant>, bool) = (None, false);
    loop {
        // Los procesos de paso duran muy poco: hay que mirar a menudo para no perder a sus hijos.
        let open = family.is_open();
        if !programs::still_installed(p) {
            if open && !done.load(Ordering::Relaxed) {
                quiet = None;
                if !std::mem::replace(&mut finishing, true) {
                    show(Now::Finishing);
                }
            } else if quiet.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(2500) {
                // Suele borrar los últimos archivos después. 3010 y 1641: falta reiniciar.
                return Ok(Some(process.as_ref().filter(|p| !p.is_open()).and_then(|p| p.code()).is_some_and(|c| c == 3010 || c == 1641)));
            }
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if !open {
            let since: Instant = *closed.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(8) && !warned {
                warned = true;
                show(Now::Slow);
            }
        } else {
            closed = None;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn finished(state: &Shared, p: Program, end: End) {
    close_waiting(state);
    {
        let mut s = state.borrow_mut();
        let (ui, l) = (s.ui(), s.lang);
        ui.set_removing(false);
        match end {
            End::Kept => {}
            End::Failed(why) => s.tell(format!("{} {}", l.pick("No se pudo desinstalar", "Couldn't uninstall"), p.name), why, vec![]),
            End::Removed(nodes, others, reboot) => {
                let clean = nodes.is_empty();
                let mut text = Vec::new();
                if clean {
                    text.push(l.pick("No encontré archivos ni carpetas con su nombre.", "I found no files or folders with its name."));
                }
                if reboot {
                    text.push(l.pick("Su desinstalador pide reiniciar el equipo para terminar.", "Its uninstaller asks you to restart your PC to finish."));
                }
                if !others.is_empty() {
                    text.push(l.pick("Estos tienen un nombre parecido y siguen instalados. Si eran parte de él, quítalos también:", "These have a similar name and are still installed. If they were part of it, remove them too:"));
                }
                if !text.is_empty() {
                    let title = if p.orphan { l.pick("No encontré restos", "No leftovers found").to_string() } else { format!("{} {}", p.name, l.pick("ya no está en la lista de Windows", "is no longer on Windows' list")) };
                    s.tell(title, text.join(" "), others.iter().take(6).map(|o| o.as_str().into()).collect());
                }
                if !clean {
                    s.uninstaller.left = nodes;
                    s.uninstaller.left_name = p.name;
                    ui.set_page(3);
                }
            }
        }
        s.show_programs();
        s.show_left();
    }
    load(state);
    load_apps(state);
}

pub fn toggle(state: &Shared, path: &str) {
    let mut s = state.borrow_mut();
    if let Some(n) = Node::at(&mut s.uninstaller.left, path) {
        let on = n.check() != Check::On;
        n.set(on);
        s.show_left();
    }
}

pub fn unfold(state: &Shared, path: &str) {
    let mut s = state.borrow_mut();
    let Some(n) = Node::at(&mut s.uninstaller.left, path) else { return };
    if n.children.is_some() {
        n.open = !n.open;
        s.show_left();
        return;
    }
    let (weak, path) = (s.ui.clone(), path.to_string());
    thread::spawn(move || {
        let children = Node::read(&path);
        let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
            let mut s = state.borrow_mut();
            if let Some(n) = Node::at(&mut s.uninstaller.left, &path) && n.children.is_none() {
                n.fill(children);
                n.open = true;
                s.show_left();
            }
        }));
    });
}

pub fn close(state: &Shared) {
    let mut s = state.borrow_mut();
    s.uninstaller.left.clear();
    s.show_left();
}

pub fn recycle(state: &Shared) {
    let s = state.borrow();
    let (ui, l) = (s.ui(), s.lang);
    let paths: Vec<String> = s.chosen().iter().map(|n| n.path.clone()).collect();
    if ui.get_removing() || paths.is_empty() {
        return;
    }
    ui.set_removing(true);
    s.busy_with(l.pick("Enviando a la papelera…", "Moving to the Recycle Bin…").into());
    let weak = s.ui.clone();
    thread::spawn(move || {
        let (mut admin, own): (Vec<String>, Vec<String>) = paths.iter().cloned().partition(|p| leftovers::needs_admin(p));
        admin.extend(leftovers::recycle(&own));
        let error = if admin.is_empty() || sys::is_admin() { None } else { leftovers::recycle_elevated(&admin).err() };
        let left: Vec<String> = paths.into_iter().filter(|p| leftovers::exists(p)).collect();
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            let mut s = state.borrow_mut();
            let l = s.lang;
            ui.set_removing(false);
            if left.is_empty() {
                s.uninstaller.left.clear();
                s.tell(l.pick("Restos eliminados", "Leftovers removed").into(), l.pick("Están en la papelera de reciclaje. El espacio se libera al vaciarla.", "They are in the Recycle Bin. Empty it to free up the space.").into(), vec![]);
            } else {
                let why = match error {
                    Some(e) if e.code() == CANCELLED => l.pick("No diste permiso de administrador.", "Administrator permission wasn't given.").to_string(),
                    Some(e) => e.message(),
                    None => l.pick("Puede que otro programa los esté usando. Ciérralo o reinicia el equipo e inténtalo de nuevo.", "Another app may be using them. Close it or restart your PC and try again.").into(),
                };
                let mut items: Vec<SharedString> = left.iter().take(6).map(|p| p.as_str().into()).collect();
                if left.len() > 6 {
                    items.push("…".into());
                }
                s.uninstaller.left.retain(|n| leftovers::exists(&n.path));
                s.tell(format!("{} {} {}", l.pick("Quedaron", "Couldn't remove"), l.count(left.len() as u64, ITEMS.0, ITEMS.1), l.pick("sin quitar", "")).trim_end().into(), why, items);
            }
            s.show_left();
            s.show_programs();
        }));
    });
}
