//! La página de personalizar: fondos, punteros, iconos y colores.

use super::*;
use crate::{
    Sample, Setting as Row, desktop,
    look::{self, Kind, Look, Scope},
    originals::{Originals, sandbox},
    store,
};
use windows::core::Result;

const KINDS: [Kind; 3] = [Kind::Wallpaper, Kind::Cursors, Kind::Icons];

#[derive(Default)]
pub struct Looks {
    lists: [Vec<(Look, Vec<Image>)>; 3],
    loaded: [bool; 3],
    turns: [u32; 3],
    changed: [bool; 3],
    /// Oscuro, transparencias y si Brisa cambió alguno.
    colours: (bool, bool, bool),
    current: [String; 3],
    pub scope: Scope,
    note: Option<String>,
}

const CURRENT: &str = "look.txt";

fn open(home: &std::path::Path) -> Originals {
    Originals::open(home, "look")
}

impl State {
    pub fn show_look(&self) {
        let (ui, l, k) = (self.ui(), self.lang, &self.looks);
        let tab = ui.get_look_tab() as usize;
        if let Some(list) = k.lists.get(tab) {
            let rows = list.iter().map(|(x, images)| Sample { id: x.id.as_str().into(), name: own(l, &x.name).into(), images: model(images.clone()), current: x.id == k.current[tab] });
            ui.set_samples(model(rows.collect()));
            ui.set_look_changed(k.changed[tab]);
        } else {
            ui.set_look_changed(k.colours.2);
        }
        ui.set_scope_folders(k.scope.folders);
        ui.set_scope_shortcuts(k.scope.shortcuts);
        ui.set_scope_pc(k.scope.pc);
        ui.set_can_scope_pc(sys::is_admin() || sandbox::prefix().is_some());
        let row = |id: &str, name: &'static str, about: &'static str, on| Row { id: id.into(), name: name.into(), about: about.into(), on, ..Default::default() };
        put!(ui, get_colours, set_colours, vec![
            row("dark", l.pick("Modo oscuro", "Dark mode"), l.pick("Windows y las aplicaciones que lo siguen usan colores oscuros.", "Windows, and the apps that follow it, use dark colours."), k.colours.0),
            row("glass", l.pick("Transparencias", "Transparency"), l.pick("La barra de tareas y los menús dejan ver lo que hay detrás.", "The taskbar and menus let you see what is behind them."), k.colours.1),
        ]);
        ui.set_look_note(match &k.note {
            Some(n) => n.as_str().into(),
            None => l.pick("Elige y se aplica al momento. Siempre puedes recuperar lo que tenías.", "Pick one and it applies right away. You can always get back what you had.").into(),
        });
    }
}

pub fn own(l: Lang, name: &(String, String)) -> &str {
    if l == Lang::Es { &name.0 } else { &name.1 }
}

/// Al abrir la página o una de sus pestañas.
pub fn load(state: &Shared) {
    let mut s = state.borrow_mut();
    let tab = s.ui().get_look_tab() as usize;
    if s.looks.current.iter().all(String::is_empty) {
        for line in s.lines(CURRENT) {
            if let Some((kind, id)) = line.split_once('\t') && let Some(i) = KINDS.iter().position(|k| k.key() == kind) {
                s.looks.current[i] = id.into();
            }
        }
        s.looks.scope = Scope { folders: true, shortcuts: true, pc: false };
    }
    refresh(&mut s);
    s.show_look();
    let Some(&kind) = KINDS.get(tab) else { return };
    if std::mem::replace(&mut s.looks.loaded[tab], true) {
        return;
    }
    s.looks.turns[tab] += 1;
    let (turn, weak, home) = (s.looks.turns[tab], s.ui.clone(), s.home.clone());
    s.ui().set_look_loading(true);
    thread::spawn(move || {
        let _com = sys::Com::new();
        let mut first = true;
        list(kind, &home, |x| {
            let start = std::mem::take(&mut first);
            let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
                let mut s = state.borrow_mut();
                if s.looks.turns[tab] != turn {
                    return;
                }
                if start {
                    s.looks.lists[tab].clear();
                }
                let images = x.previews.iter().map(|p| if kind == Kind::Icons { Image::from_rgba8_premultiplied(p.clone()) } else { Image::from_rgba8(p.clone()) }).collect();
                s.looks.lists[tab].push((x, images));
                if s.ui().get_look_tab() as usize == tab {
                    s.show_look();
                }
            }));
        });
        let _ = weak.upgrade_in_event_loop(|ui| ui.set_look_loading(false));
    });
}

fn list(kind: Kind, home: &std::path::Path, each: impl FnMut(Look)) {
    match kind {
        Kind::Wallpaper => look::wallpapers(home, each),
        Kind::Cursors => look::cursors(home, each),
        Kind::Icons => look::icons(home, each),
    }
}

/// Lo que dice Windows ahora y lo que se puede recuperar.
fn refresh(s: &mut State) {
    let o = open(&s.home);
    s.looks.changed = KINDS.map(|k| look::changed(&o, k));
    let (dark, glass) = look::colours();
    s.looks.colours = (dark, glass, look::colours_changed(&o));
}

/// Hace un cambio en otro hilo. `done` recibe lo que devolvió, ya en la ventana.
fn change<T: Send + 'static>(state: &Shared, work: impl FnOnce(&std::path::Path, &mut Originals) -> Result<T> + Send + 'static, done: impl FnOnce(&Shared, T) + Send + 'static) {
    let s = state.borrow();
    let (ui, weak, home) = (s.ui(), s.ui.clone(), s.home.clone());
    if ui.get_dressing() {
        return;
    }
    ui.set_dressing(true);
    thread::spawn(move || {
        let _com = sys::Com::new();
        let result = work(&home, &mut open(&home));
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_dressing(false);
            state.borrow_mut().looks.note = None;
            match result {
                Ok(v) => done(state, v),
                Err(e) => {
                    let mut s = state.borrow_mut();
                    let l = s.lang;
                    s.tell(l.pick("No se pudo cambiar", "Couldn't change it").into(), match e.message().as_str() {
                        "arrow" => l.pick("No encontré el puntero principal en esa carpeta. Busco nombres como «arrow», «normal» o «flecha».", "I couldn't find the main pointer in that folder. I look for names like “arrow” or “normal”.").into(),
                        "icons" => l.pick("No encontré iconos conocidos en esa carpeta. Busco archivos .ico con nombres como «computer», «folder» o «recycle full».", "I couldn't find known icons in that folder. I look for .ico files with names like “computer”, “folder” or “recycle full”.").into(),
                        m => m.to_string(),
                    }, vec![]);
                }
            }
            let mut s = state.borrow_mut();
            refresh(&mut s);
            s.show_look();
        }));
    });
}

fn mark(state: &Shared, kind: Kind, id: &str) {
    let mut s = state.borrow_mut();
    let i = KINDS.iter().position(|k| *k == kind).unwrap_or(0);
    s.looks.current[i] = id.into();
    s.save(CURRENT, KINDS.iter().zip(&s.looks.current).filter(|(_, id)| !id.is_empty()).map(|(k, id)| format!("{}\t{id}", k.key())).collect());
}

pub fn choose(state: &Shared, id: &str) {
    let found = { let s = state.borrow(); let tab = s.ui().get_look_tab() as usize; s.looks.lists.get(tab).and_then(|l| l.iter().find(|x| x.0.id == id)).map(|x| (KINDS[tab], x.0.clone())) };
    if let Some((kind, look)) = found {
        wear(state, kind, look);
    }
}

fn wear(state: &Shared, kind: Kind, look: Look) {
    let scope = state.borrow().looks.scope;
    let (id, tinted) = (look.id.clone(), look.tint.is_some());
    change(state, move |home, o| Ok(match kind {
        Kind::Wallpaper => { look::set_wallpaper(home, o, &look)?; 0 }
        Kind::Cursors => { look::set_cursors(o, &look)?; 0 }
        Kind::Icons => look::set_icons(home, o, &look, scope)?,
    }), move |state, denied| {
        mark(state, kind, &id);
        let mut s = state.borrow_mut();
        let l = s.lang;
        s.looks.note = if denied > 0 {
            Some(format!("{} {}", l.count(denied as u64, ("acceso directo es", "shortcut belongs"), ("accesos directos son", "shortcuts belong")),
                l.pick("de todos los usuarios: abre Brisa como administrador para cambiarlos.", "to all users: open Brisa as administrator to change them.")))
        } else if kind == Kind::Icons && scope.shortcuts && !tinted {
            Some(l.pick("Hecho. Este juego no incluye los accesos directos.", "Done. This set doesn't include shortcuts.").into())
        } else if kind == Kind::Icons {
            Some(l.pick("Hecho. Si algún icono no cambia, reinicia el Explorador.", "Done. If an icon doesn't change, restart Explorer.").into())
        } else {
            None
        };
    });
}

/// Usa algo recién instalado desde la tienda.
pub fn wear_new(state: &Shared, kind: Kind, id: String) {
    let home = state.borrow().home.clone();
    let mut found = None;
    if kind == Kind::Wallpaper {
        let file = id.trim_start_matches("photo:").to_string();
        found = Some(Look { files: [("file".to_string(), file)].into(), id, name: Default::default(), tint: None, previews: vec![] });
    } else {
        list(kind, &home, |x| if x.id == id { found = Some(x) });
    }
    if let Some(x) = found {
        wear(state, kind, x);
    }
}

/// Hay algo nuevo que enseñar la próxima vez que se abra la página.
pub fn forget(s: &mut State, kind: Kind) {
    if let Some(i) = KINDS.iter().position(|k| *k == kind) {
        s.looks.loaded[i] = false;
    }
}

pub fn restore(state: &Shared) {
    let tab = state.borrow().ui().get_look_tab() as usize;
    let Some(&kind) = KINDS.get(tab) else {
        return change(state, |_, o| look::restore_colours(o), |_, ()| ());
    };
    change(state, move |home, o| match kind {
        Kind::Wallpaper => look::restore_wallpaper(o),
        Kind::Cursors => look::restore_cursors(o).map(|()| vec![]),
        Kind::Icons => look::restore_icons(home, o),
    }, move |state, failed| {
        mark(state, kind, "");
        if !failed.is_empty() {
            let mut s = state.borrow_mut();
            let l = s.lang;
            let (title, text) = if kind == Kind::Wallpaper {
                (l.pick("Falta una imagen", "An image is missing"), l.pick("Esta imagen ya no existe, así que no se pudo volver a poner:", "This image no longer exists, so it couldn't be put back:"))
            } else {
                (l.pick("Falta recuperar algo", "Something is left to restore"), l.pick("Para recuperar esto, abre Brisa como administrador:", "To restore these, open Brisa as administrator:"))
            };
            s.tell(title.into(), text.into(), failed.iter().take(8).map(|f| f.as_str().into()).collect());
        }
    });
}

pub fn position(state: &Shared, position: i32) {
    change(state, move |_, o| look::set_position(o, position), |_, ()| ());
}

pub fn colour(state: &Shared, id: &str) {
    let (dark, glass, _) = state.borrow().looks.colours;
    let is_dark = id == "dark";
    change(state, move |_, o| if is_dark { look::set_dark(o, !dark) } else { look::set_glass(o, !glass) }, |_, ()| ());
}

/// Trae una imagen o un juego que la persona ya tiene.
pub fn pick(state: &Shared) {
    let (tab, l, weak) = { let s = state.borrow(); (s.ui().get_look_tab() as usize, s.lang, s.ui.clone()) };
    let Some(&kind) = KINDS.get(tab) else { return };
    // En otro hilo, para que la ventana de Brisa siga viva mientras se elige.
    thread::spawn(move || {
        let (title, what, patterns) = match kind {
            Kind::Wallpaper => (l.pick("Elige una imagen", "Choose an image"), l.pick("Imágenes", "Images"), "*.jpg;*.jpeg;*.png;*.bmp"),
            Kind::Cursors => (l.pick("Abre cualquier archivo del juego de punteros", "Open any file from the pointer set"), l.pick("Punteros", "Pointers"), "*.cur;*.ani;*.inf"),
            Kind::Icons => (l.pick("Abre cualquier archivo del juego de iconos", "Open any file from the icon set"), l.pick("Iconos", "Icons"), "*.ico"),
        };
        let Some(file) = desktop::pick_file(title, what, patterns) else { return };
        let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
            if kind == Kind::Wallpaper {
                change(state, move |_, o| look::use_picture(o, &file), move |state, ()| mark(state, kind, ""));
                return;
            }
            let folder = PathBuf::from(file).parent().map(PathBuf::from).unwrap_or_default();
            change(state, move |home, _| if kind == Kind::Cursors { look::import_cursors(home, &folder) } else { look::import_icons(home, &folder) }, move |state, id| {
                forget(&mut state.borrow_mut(), kind);
                load(state);
                wear_new(state, kind, id);
            });
        }));
    });
}

pub fn ask_restart(state: &Shared) {
    let mut s = state.borrow_mut();
    let l = s.lang;
    let q = Question {
        title: l.pick("¿Reiniciar el Explorador?", "Restart Explorer?").into(),
        text: l.pick("La barra de tareas y el escritorio desaparecen unos segundos y se cierran las carpetas abiertas. Tus programas siguen abiertos.", "The taskbar and desktop disappear for a few seconds and open folders close. Your apps stay open.").into(),
        warning: l.pick("Si estás copiando o moviendo archivos, espera a que termine.", "If you are copying or moving files, wait until that finishes.").into(),
        ok: l.pick("Reiniciar", "Restart").into(),
        cancel: l.pick("Cancelar", "Cancel").into(),
    };
    s.ask(q, vec![], Ask::Restart);
}
pub fn restart(state: &Shared) {
    change(state, |_, _| desktop::restart_explorer(), |state, closed| if !closed {
        let mut s = state.borrow_mut();
        let l = s.lang;
        s.tell(l.pick("El Explorador sigue ocupado", "Explorer is still busy").into(), l.pick("Quizá está copiando archivos. Espera a que termine e inténtalo de nuevo.", "It may be copying files. Wait until it finishes and try again.").into(), vec![]);
    });
}

/// Lo instalado de la tienda, para marcarlo allí.
pub fn has_pack(home: &std::path::Path, id: &str) -> bool {
    store::pack_dir(home, id).is_dir()
}
