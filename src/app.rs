//! Une la interfaz con las funciones. El trabajo lento va en hilos aparte y vuelve por el bucle de eventos.

use crate::{
    Drive, MainWindow, Question, Rule, Section, T, Theme, Tile,
    clean::{self, Category, Outcome},
    launch::{self, App, Kind},
    sys,
    text::{Lang, fold},
};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel, Weak};
use std::{cell::RefCell, collections::HashSet, fs, path::PathBuf, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread};

const FILES: ((&str, &str), (&str, &str)) = (("archivo", "file"), ("archivos", "files"));
const APPS: ((&str, &str), (&str, &str)) = (("programa", "app"), ("programas", "apps"));

/// Lo que se hará si la persona dice que sí.
enum Ask {
    Clean,
    Protect,
    /// Un ajuste que baja la protección del equipo.
    Lower(Arc<crate::privacy::Setting>),
    /// Una página de la Configuración de Windows y el ajuste que se cambia en ella.
    Settings(&'static str, Arc<crate::privacy::Setting>),
    /// El Explorador.
    Restart,
    /// Los programas con estos identificadores.
    Update(Vec<String>),
    /// Los drivers con estos identificadores, y si antes se crea un punto de restauración.
    Drivers(Vec<String>, bool),
    /// Abrir la página de la versión nueva de Brisa.
    Release,
    /// Abrir Brisa de nuevo desde el Explorador.
    #[cfg_attr(feature = "shots", allow(dead_code))]
    Reopen,
    Uninstall(Box<crate::programs::Program>),
    /// Mientras se espera a un desinstalador; decir que no deja de esperar.
    Waiting(Arc<AtomicBool>),
    /// Volver a quitar los restos marcados.
    Recycle,
    Nothing,
}

struct State {
    ui: Weak<MainWindow>,
    home: PathBuf,
    lang: Lang,
    dark: bool,
    apps: Vec<App>,
    icons: Vec<Option<Image>>,
    loaded: bool,
    loading: bool,
    rules: Vec<Category>,
    scans: Scans,
    note: Option<String>,
    pending: Option<Ask>,
    uninstaller: uninstall::Uninstaller,
    opened_programs: bool,
    startup: startup::Startup,
    privacy: privacy::Privacy,
    looks: look::Looks,
    shop: shop::Shop,
    updates: updates::Updates,
    drivers: drivers::Drivers,
    perf: perf::Perf,
}

/// Los análisis de Limpieza.
struct Scans {
    /// De dónde salen las reglas. Se leen en cada análisis: mientras Brisa está abierta aparecen carpetas nuevas.
    source: Arc<dyn Fn() -> Vec<Category> + Send + Sync>,
    /// Cambia con cada análisis, para descartar lo que llegue de uno detenido.
    turn: u32,
    stop: Arc<AtomicBool>,
    started: std::time::Instant,
    /// La hora del último análisis completo.
    done_at: Option<String>,
    stopped: bool,
}

type Shared = Rc<RefCell<State>>;

fn model<M: Clone + 'static>(v: Vec<M>) -> ModelRc<M> {
    ModelRc::new(VecModel::from(v))
}

/// Cambia solo las filas distintas, para no perder el foco del teclado ni el desplazamiento. `false` si aún no hay lista.
fn update<M: Clone + PartialEq + 'static>(old: &ModelRc<M>, new: &[M]) -> bool {
    let Some(v) = old.as_any().downcast_ref::<VecModel<M>>() else { return false };
    while v.row_count() > new.len() {
        v.remove(v.row_count() - 1);
    }
    for (i, row) in new.iter().enumerate() {
        match v.row_data(i) {
            Some(r) if r == *row => {}
            Some(_) => v.set_row_data(i, row.clone()),
            None => v.push(row.clone()),
        }
    }
    true
}

macro_rules! put {
    ($ui:expr, $get:ident, $set:ident, $rows:expr) => {{
        let rows: Vec<_> = $rows;
        if !update(&$ui.$get(), &rows) {
            $ui.$set(model(rows));
        }
    }};
}

mod drivers;
mod look;
mod perf;
mod privacy;
mod shop;
mod startup;
mod uninstall;
mod updates;

impl State {
    fn ui(&self) -> MainWindow {
        self.ui.unwrap()
    }

    fn save(&self, file: &str, lines: Vec<String>) {
        // Perder una preferencia no debe interrumpir a la persona.
        let _ = fs::create_dir_all(&self.home).and_then(|()| fs::write(self.home.join(file), lines.join("\n")));
    }
    fn lines(&self, file: &str) -> Vec<String> {
        fs::read_to_string(self.home.join(file)).map(|s| s.lines().map(str::to_string).collect()).unwrap_or_default()
    }

    fn ask(&mut self, q: Question, items: Vec<SharedString>, then: Ask) {
        let ui = self.ui();
        self.pending = Some(then);
        ui.set_question(q);
        ui.set_question_items(model(items));
        ui.set_asking(true);
    }
    /// Cuenta algo que solo hay que leer.
    fn tell(&mut self, title: String, text: String, items: Vec<SharedString>) {
        let ok = self.lang.pick("Entendido", "Got it").into();
        self.ask(Question { title: title.into(), text: text.into(), ok, ..Default::default() }, items, Ask::Nothing);
    }

    // ---------- Lanzador ----------

    fn tile(&self, i: usize) -> Tile {
        let a = &self.apps[i];
        Tile {
            id: a.id.as_str().into(),
            name: a.name.as_str().into(),
            initial: a.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into(),
            icon: self.icons[i].clone().unwrap_or_default(),
            has_icon: self.icons[i].is_some(),
            pinned: a.pinned,
            kind: a.kind() as i32,
            moved: a.chosen.is_some(),
        }
    }

    /// Lo que coincide con la búsqueda, lo mejor primero. Si la categoría elegida no tiene nada, busca en todas.
    fn found(&self) -> (Vec<usize>, bool) {
        let ui = self.ui();
        let q = fold(ui.get_query().trim());
        let mut all: Vec<usize> = (0..self.apps.len()).filter(|&i| self.apps[i].folded.contains(&q)).collect();
        all.sort_by_key(|&i| (!self.apps[i].pinned, !q.is_empty() && !self.apps[i].folded.starts_with(&q)));
        let kind = usize::try_from(ui.get_filter()).ok().and_then(|k| Kind::ALL.get(k).copied());
        let Some(kind) = kind else { return (all, false) };
        let inside: Vec<usize> = all.iter().copied().filter(|&i| self.apps[i].kind() == kind).collect();
        if inside.is_empty() && !q.is_empty() && !all.is_empty() { (all, true) } else { (inside, false) }
    }

    fn show_launcher(&mut self) {
        let (ui, l) = (self.ui(), self.lang);
        ui.set_kinds(model(Kind::ALL.iter().map(|k| SharedString::from(l.of(k.name()))).collect()));
        ui.set_counts(model(Kind::ALL.iter().map(|k| self.apps.iter().filter(|a| a.kind() == *k).count() as i32).collect()));

        let (found, elsewhere) = self.found();
        let (pins, rest): (Vec<usize>, Vec<usize>) = found.iter().partition(|&&i| self.apps[i].pinned);
        let searching = !ui.get_query().trim().is_empty();
        let mut sections = Vec::new();
        let mut add = |title: &str, items: &[usize]| {
            if !items.is_empty() {
                sections.push(Section { title: title.into(), tiles: model(items.iter().map(|&i| self.tile(i)).collect()) });
            }
        };
        add(l.pick("Favoritos", "Favourites"), &pins);
        if ui.get_filter() < 0 && !searching {
            for k in Kind::ALL {
                add(l.of(k.name()), &rest.iter().copied().filter(|&i| self.apps[i].kind() == k).collect::<Vec<_>>());
            }
        } else {
            add(if pins.is_empty() { "" } else { l.pick("Los demás", "Everything else") }, &rest);
        }
        ui.set_sections(model(sections));

        let note = if !self.loaded {
            l.pick("Leyendo los programas del menú Inicio…", "Reading the apps in your Start menu…").to_string()
        } else if let Some(n) = self.note.take() {
            n
        } else if found.is_empty() && searching {
            l.pick("No hay ningún programa con ese nombre.", "No app has that name.").into()
        } else if found.is_empty() {
            l.pick("No hay nada en esta categoría. Con clic derecho sobre un programa puedes moverlo aquí.", "Nothing in this category yet. Right-click an app to move it here.").into()
        } else if elsewhere {
            l.pick("No está en esa categoría; esto es lo que hay en las demás.", "Not in that category; this is what the others have.").into()
        } else {
            format!("{}. {}", l.count(found.len() as u64, APPS.0, APPS.1), l.pick("Haz clic para abrir; con clic derecho cambias su categoría.", "Click to open; right-click to change its category."))
        };
        ui.set_launch_note(note.into());

        // En Inicio: los favoritos o, si aún no hay, los juegos.
        let mut home: Vec<usize> = (0..self.apps.len()).filter(|&i| self.apps[i].pinned).collect();
        let games = home.is_empty();
        if games {
            home = (0..self.apps.len()).filter(|&i| self.apps[i].kind() == Kind::Game).collect();
        }
        home.truncate(6);
        ui.set_favourites_are_games(games);
        ui.set_favourites(model(home.iter().map(|&i| self.tile(i)).collect()));
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.apps.iter().position(|a| a.id == id)
    }

    fn open(&mut self, i: usize) {
        let (l, name) = (self.lang, self.apps[i].name.clone());
        self.note = Some(match launch::open(&self.apps[i].id) {
            Ok(()) => format!("{} {name}…", l.pick("Abriendo", "Opening")),
            Err(e) => format!("{} {name}. {}", l.pick("No se pudo abrir", "Couldn't open"), e.message()),
        });
        let note = self.note.clone().unwrap_or_default();
        self.ui().set_launch_note(note.into());
        self.note = None;
    }

    // ---------- Limpieza ----------

    fn show_rules(&self) {
        let (ui, l) = (self.ui(), self.lang);
        let scanning = ui.get_scanning();
        let most = self.rules.iter().filter_map(|c| c.found).map(|t| t.bytes).max().unwrap_or(0).max(1);
        let mut last = None;
        let rows = self.rules.iter().enumerate().map(|(i, c)| {
            let first = last != Some(c.group);
            last = Some(c.group);
            let (status, detail) = match c.found {
                _ if !c.allowed() => (l.pick("Requiere administrador", "Needs administrator").to_string(), String::new()),
                None if scanning => (l.pick("Analizando…", "Scanning…").into(), String::new()),
                None => (l.pick("Sin analizar", "Not scanned").into(), String::new()),
                Some(t) if t.files == 0 => (l.pick("Vacío", "Empty").into(), String::new()),
                Some(t) => (
                    l.size(t.bytes),
                    match c.app {
                        Some((name, _)) if c.blocked => format!("{} {name}{}", l.pick("Cierra", "Close"), l.pick(" primero", " first")),
                        _ => l.count(t.files, FILES.0, FILES.1),
                    },
                ),
            };
            Rule {
                index: i as i32,
                group: if first { c.group.name(l).into() } else { SharedString::new() },
                title: l.of(c.title).into(),
                about: l.of(c.about).into(),
                status: status.into(),
                detail: detail.into(),
                share: c.found.map_or(0.0, |t| t.bytes as f32 / most as f32),
                on: c.on && c.allowed(),
                allowed: c.allowed(),
                blocked: c.blocked,
            }
        });
        put!(ui, get_rules, set_rules, rows.collect());
        let ready = self.ready();
        ui.set_can_clean(!ready.is_empty());
        // Mientras se analiza o se limpia, las cuentas están a medias.
        if ui.get_busy() {
            return;
        }
        let when = match &self.scans.done_at {
            _ if self.scans.stopped => Some(l.pick("Análisis detenido.", "Scan stopped.").to_string()),
            at => at.as_ref().map(|t| format!("{} {t}.", l.pick("Analizado a las", "Scanned at"))),
        };
        if let Some(when) = when {
            let bytes = ready.iter().filter_map(|&i| self.rules[i].found).map(|t| t.bytes).sum();
            if self.scans.done_at.is_some() {
                ui.set_found(l.size(bytes).into());
            }
            ui.set_clean_note(if ready.is_empty() {
                format!("{when} {}", l.pick("No hay nada marcado que limpiar.", "Nothing ticked to clean.")).into()
            } else {
                format!("{when} {} {}", l.pick("Marcado para borrar:", "Ticked to delete:"), l.size(bytes)).into()
            });
        } else {
            ui.set_clean_note(l.pick("Analiza tu equipo para ver cuánto espacio puedes liberar.", "Scan your PC to see how much space you can free up.").into());
        }
    }

    /// Lo marcado que tiene algo y se puede limpiar ahora.
    fn ready(&self) -> Vec<usize> {
        (0..self.rules.len()).filter(|&i| { let c = &self.rules[i]; c.on && c.allowed() && !c.blocked && c.found.is_some_and(|t| t.files > 0) }).collect()
    }

    fn show_drives(&self) {
        let l = self.lang;
        self.ui().set_drives(model(
            sys::disks().iter().take(3).map(|d| Drive {
                name: format!("{} {}:", l.pick("Disco", "Drive"), d.letter).into(),
                free: l.size(d.free).into(),
                total: l.size(d.total).into(),
                level: 1.0 - d.free as f32 / d.total as f32,
            }).collect(),
        ));
    }

    fn show_all(&mut self) {
        let ui = self.ui();
        ui.global::<T>().set_en(self.lang == Lang::En);
        ui.global::<Theme>().set_dark(self.dark);
        ui.invoke_sync_scheme();
        self.show_drives();
        self.show_launcher();
        self.show_rules();
        self.show_programs();
        self.show_left();
        self.show_startup();
        self.show_privacy();
        self.show_look();
        self.show_shop();
        self.show_updates();
        self.show_drivers();
        self.show_perf();
        paint_frame(&ui);
    }

    fn save_settings(&self) {
        self.save("settings.txt", vec![format!("dark={}", self.dark), format!("lang={}", self.lang.pick("es", "en"))]);
    }
}

/// La barra de título toma el color de la ventana.
pub fn paint_frame(ui: &MainWindow) {
    use slint::winit_030::WinitWindowAccessor as _;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let theme = ui.global::<Theme>();
    let rgb = |c: slint::Color| u32::from(c.red()) << 16 | u32::from(c.green()) << 8 | u32::from(c.blue());
    let (dark, back, text) = (theme.get_dark(), rgb(theme.get_bg()), rgb(theme.get_text()));
    ui.window().with_winit_window(|w| {
        if let Ok(h) = w.window_handle()
            && let RawWindowHandle::Win32(h) = h.as_raw() {
                sys::paint_title_bar(h.hwnd.get(), dark, back, text);
            }
    });
}

fn load_apps(state: &Shared) {
    {
        let mut s = state.borrow_mut();
        if std::mem::replace(&mut s.loading, true) {
            return;
        }
    }
    let ui = state.borrow().ui.clone();
    thread::spawn(move || {
        let read = launch::read();
        let ids = read.as_ref().map(|a| a.iter().map(|a| a.id.clone()).collect::<Vec<_>>()).unwrap_or_default();
        let _ = ui.upgrade_in_event_loop(move |_| with_state(|state| received(state, read)));
        // Los iconos llegan por tandas, para no redibujar la lista cien veces.
        let mut batch = Vec::new();
        let send = |batch: Vec<(String, launch::Icon)>| {
            let _ = ui.upgrade_in_event_loop(move |_| with_state(|state| {
                let mut s = state.borrow_mut();
                for (id, icon) in batch {
                    if let Some(i) = s.position(&id) {
                        s.icons[i] = Some(Image::from_rgba8_premultiplied(icon));
                    }
                }
                s.show_launcher();
            }));
        };
        launch::load_icons(ids.iter().map(|i| launch::shell_name(i)).collect(), |i, icon| {
            batch.push((ids[i].clone(), icon));
            if batch.len() == 40 {
                send(std::mem::take(&mut batch));
            }
        });
        send(batch);
        let _ = ui.upgrade_in_event_loop(|_| with_state(|s| s.borrow_mut().loading = false));
    });
}

fn received(state: &Shared, read: windows::core::Result<Vec<App>>) {
    let mut s = state.borrow_mut();
    s.loaded = true;
    match read {
        Ok(mut apps) => {
            let pins: HashSet<String> = s.lines("favourites.txt").into_iter().collect();
            let kinds = s.lines("categories.txt");
            for a in &mut apps {
                a.pinned = pins.contains(&a.id);
                a.chosen = kinds.iter().filter_map(|l| l.split_once('\t')).find(|(_, id)| *id == a.id).and_then(|(k, _)| Kind::from_key(k));
            }
            s.icons = vec![None; apps.len()];
            s.apps = apps;
        }
        Err(e) => s.note = Some(format!("{} {}", s.lang.pick("No se pudieron leer los programas.", "Couldn't read your apps."), e.message())),
    }
    s.show_launcher();
}

type Change = Box<dyn FnOnce(&MainWindow, &mut State) + Send>;

fn scan(state: &Shared) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    if ui.get_busy() {
        return;
    }
    ui.set_busy(true);
    ui.set_scanning(true);
    ui.set_clean_note(s.lang.pick("Analizando…", "Scanning…").into());
    s.scans.turn += 1;
    s.scans.stopped = false;
    s.scans.started = std::time::Instant::now();
    s.scans.stop = Default::default();
    let (weak, turn, stop, source) = (s.ui.clone(), s.scans.turn, s.scans.stop.clone(), s.scans.source.clone());
    thread::spawn(move || {
        let send = |change: Change| {
            let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
                let mut s = state.borrow_mut();
                if s.scans.turn == turn {
                    change(&ui, &mut s);
                    s.show_rules();
                }
            }));
        };
        let mut rules = source();
        let fresh = rules.clone();
        send(Box::new(move |_, s| {
            // Lo que marcó la persona se conserva.
            let old: Vec<_> = s.rules.iter().map(|c| (c.title, c.on)).collect();
            s.rules = fresh;
            for c in &mut s.rules {
                c.on = old.iter().find(|o| o.0 == c.title).map_or(c.on, |o| o.1);
            }
        }));
        // Cada regla mira carpetas distintas; unos pocos hilos bastan y no saturan el disco.
        let next = std::sync::Mutex::new(rules.iter_mut().enumerate());
        thread::scope(|t| {
            for _ in 0..4 {
                t.spawn(|| {
                    loop {
                        let rule = next.lock().unwrap().next();
                        match rule {
                            Some((i, r)) if !stop.load(Ordering::Relaxed) => {
                                r.scan();
                                let (found, blocked) = (r.found, r.blocked);
                                send(Box::new(move |_, s| if let Some(c) = s.rules.get_mut(i) { (c.found, c.blocked) = (found, blocked) }));
                            }
                            _ => break,
                        }
                    }
                });
            }
        });
        send(Box::new(|ui, s| {
            s.scans.done_at = Some(sys::clock());
            ui.set_busy(false);
            ui.set_scanning(false);
        }));
    });
}

/// Deja de esperar al análisis: si una carpeta no responde, se puede volver a empezar. Analizar solo lee.
fn stop_scan(state: &Shared) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    // Un doble clic en «Analizar» no debe detenerlo.
    if !ui.get_scanning() || s.scans.started.elapsed() < std::time::Duration::from_millis(600) {
        return;
    }
    s.scans.turn += 1;
    s.scans.stop.store(true, Ordering::Relaxed);
    s.scans.stopped = true;
    ui.set_busy(false);
    ui.set_scanning(false);
    s.show_rules();
}

fn ask_clean(state: &Shared) {
    let mut s = state.borrow_mut();
    let (l, ready) = (s.lang, s.ready());
    let sizes: Vec<u64> = ready.iter().map(|&i| s.rules[i].found.map_or(0, |t| t.bytes)).collect();
    let mut items: Vec<SharedString> = ready.iter().zip(&sizes).take(7).map(|(&i, b)| format!("{} — {}", l.of(s.rules[i].title), l.size(*b)).into()).collect();
    if ready.len() > 7 {
        items.push(format!("{} {}", l.pick("y otros", "and"), if l == Lang::Es { (ready.len() - 7).to_string() } else { format!("{} more", ready.len() - 7) }).into());
    }
    let q = Question {
        title: format!("{}{}?", l.pick("¿Borrar ", "Delete "), l.size(sizes.iter().sum())).into(),
        warning: l.pick("Se borra de forma permanente, sin pasar por la papelera.", "It is deleted for good, without going to the Recycle Bin.").into(),
        ok: l.pick("Borrar", "Delete").into(),
        cancel: l.pick("Cancelar", "Cancel").into(),
        ..Default::default()
    };
    s.ask(q, items, Ask::Clean);
}

fn clean(state: &Shared) {
    let s = state.borrow();
    let (ui, weak) = (s.ui(), s.ui.clone());
    let chosen: Vec<Category> = s.ready().into_iter().map(|i| s.rules[i].clone()).collect();
    if ui.get_busy() || chosen.is_empty() {
        return;
    }
    ui.set_busy(true);
    ui.set_clean_note(s.lang.pick("Limpiando…", "Cleaning…").into());
    thread::spawn(move || {
        let done: Vec<_> = chosen.iter().map(|c| (c.title, c.app, c.clean())).collect();
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_busy(false);
            {
                let s = state.borrow();
                let l = s.lang;
                let (mut bytes, mut skipped, mut notes) = (0, 0, String::new());
                for (title, app, outcome) in &done {
                    match outcome {
                        Outcome::Done(t) => { bytes += t.bytes; skipped += t.skipped; }
                        Outcome::AppOpen => notes += &format!(" {} {}", app.map_or("", |a| a.0), l.pick("está abierto y no se limpió.", "is open and wasn't cleaned.")),
                        Outcome::Busy => notes += &format!(" {}: {}", l.of(*title), l.pick("Windows lo está usando, inténtalo más tarde.", "Windows is using it, try again later.")),
                    }
                }
                if skipped > 0 {
                    notes += &format!(" {} {}.", l.count(skipped, FILES.0, FILES.1), l.pick("en uso sin tocar", "in use, left alone"));
                }
                CLEANED.with(|c| *c.borrow_mut() = Some(format!("{} {}.{notes}", l.pick("Liberaste", "You freed up"), l.size(bytes))));
                s.show_drives();
            }
            scan(state);
        }));
    });
}

thread_local! {
    static STATE: RefCell<Option<Shared>> = const { RefCell::new(None) };
    /// Lo que se cuenta al terminar de limpiar, cuando acaba el análisis que sigue.
    static CLEANED: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn with_state(f: impl FnOnce(&Shared)) {
    if let Some(s) = STATE.with(|s| s.borrow().clone()) {
        f(&s);
    }
    // El resultado de la limpieza queda a la vista por encima del aviso normal.
    if let Some(s) = STATE.with(|s| s.borrow().clone()) {
        let ui = s.borrow().ui();
        if !ui.get_busy()
            && let Some(text) = CLEANED.with(|c| c.borrow_mut().take()) {
                ui.set_clean_note(text.into());
            }
    }
}

/// Cambia las reglas por otras de prueba.
#[cfg(feature = "shots")]
pub fn use_rules(source: impl Fn() -> Vec<Category> + Send + Sync + 'static) {
    with_state(|s| {
        let mut s = s.borrow_mut();
        s.rules = source();
        s.scans.source = Arc::new(source);
        s.show_rules();
    });
}

/// Abierta dentro de otra aplicación, los cambios podrían no llegar a Windows.
#[cfg_attr(feature = "shots", allow(dead_code))]
pub fn check_launch() {
    if sys::is_admin() || !sys::inside_store_app() {
        return;
    }
    with_state(|s| {
        let mut s = s.borrow_mut();
        let l = s.lang;
        let q = Question {
            title: l.pick("Ábrela desde Windows", "Open it from Windows").into(),
            text: l.pick("Brisa se abrió desde otra aplicación y Windows puede aislar los cambios que hagas. Ábrela de nuevo para que se apliquen de verdad.", "Brisa was opened from another app, and Windows may isolate the changes you make. Open it again so they really apply.").into(),
            ok: l.pick("Abrir de nuevo", "Open again").into(),
            cancel: l.pick("Seguir así", "Carry on").into(),
            ..Default::default()
        };
        s.ask(q, vec![], Ask::Reopen);
    });
}
fn reopen(s: &Shared) {
    let explorer = sys::folders().windows.join("explorer.exe");
    if let Ok(me) = std::env::current_exe()
        && sys::shell_open(&explorer.to_string_lossy(), Some(&format!("\"{}\"", me.display())), windows::core::PCWSTR::null()).is_ok() {
            leave(&s.borrow().ui());
        }
}

fn leave(ui: &MainWindow) {
    surely_end();
    let _ = ui.hide();
}
/// Al irse la ventana, Slint se avisa a sí mismo por otra invisible. Si algo de fuera la cerró antes, el aviso se pierde
/// y Brisa se quedaría abierta sin ventana: pasado un momento, termina igual.
fn surely_end() {
    thread::spawn(|| {
        thread::sleep(std::time::Duration::from_secs(2));
        std::process::exit(0);
    });
}

pub fn build(home: PathBuf) -> Result<MainWindow, slint::PlatformError> {
    let ui = MainWindow::new()?;
    let mut s = State {
        ui: ui.as_weak(), home, lang: if sys::speaks_spanish() { Lang::Es } else { Lang::En }, dark: true,
        apps: Vec::new(), icons: Vec::new(), loaded: false, loading: false, rules: clean::catalogue(), note: None,
        scans: Scans { source: Arc::new(clean::catalogue), turn: 0, stop: Default::default(), started: std::time::Instant::now(), done_at: None, stopped: false },
        pending: None, uninstaller: Default::default(), opened_programs: false, startup: Default::default(), privacy: Default::default(), looks: Default::default(), shop: Default::default(), updates: Default::default(), drivers: Default::default(), perf: Default::default(),
    };
    for line in s.lines("settings.txt") {
        match line.trim() {
            "dark=true" => s.dark = true,
            "dark=false" => s.dark = false,
            "lang=es" => s.lang = Lang::Es,
            "lang=en" => s.lang = Lang::En,
            _ => {}
        }
    }
    // Las versiones de prueba dicen cuál son: `BRISA_TEST=5 cargo build --release`
    ui.set_version(option_env!("BRISA_TEST").map_or(env!("CARGO_PKG_VERSION").into(), |n| slint::format!("{} prueba {n}", env!("CARGO_PKG_VERSION"))));
    ui.global::<crate::Pictures>().on_fit(|p, w, h, cover| {
        let sharp = p.to_rgba8_premultiplied().and_then(|b| crate::art::fit(&b, w.max(0) as u32, h.max(0) as u32, cover));
        sharp.map_or(p, slint::Image::from_rgba8_premultiplied)
    });
    ui.set_admin(sys::is_admin());
    let theme = ui.global::<Theme>();
    theme.set_motion(sys::wants_motion());
    if !sys::folders().windows.join(r"Fonts\SegoeIcons.ttf").is_file() {
        theme.set_icons("Segoe MDL2 Assets".into()); // Windows 10
    }
    s.show_all();
    let state: Shared = Rc::new(RefCell::new(s));
    STATE.with(|x| *x.borrow_mut() = Some(state.clone()));

    macro_rules! on {
        ($event:ident, |$s:ident $(, $a:ident)*| $body:expr) => {{
            let $s = state.clone();
            ui.$event(move |$($a),*| { $body });
        }};
    }
    ui.window().on_close_requested(|| {
        surely_end();
        slint::CloseRequestResponse::HideWindow
    });
    ui.on_stretch(|line, w, h| perf::stretch(&line, w, h).into());
    on!(on_go, |s, page| {
        let ui = s.borrow().ui();
        // Pulsar otra vez «Desinstalar» también vuelve a la lista.
        if page == 3 && ui.get_page() == 3 {
            uninstall::back(&s);
        }
        ui.set_page(page);
        if page == 2 && s.borrow().scans.done_at.is_none() {
            scan(&s);
        }
        if page == 3 && !s.borrow().opened_programs {
            s.borrow_mut().opened_programs = true;
            uninstall::load(&s);
        }
        // Otros programas cambian esta lista a menudo: se lee cada vez que se abre la página.
        if page == 4 {
            startup::load(&s);
        }
        if page == 5 {
            privacy::load(&s);
        }
        if page == 6 {
            look::load(&s);
        }
        if page == 7 {
            shop::load(&s);
        }
        // Los iconos salen del Lanzador, que puede haber llegado después.
        if page == 8 {
            s.borrow().show_updates();
        }
        if page == 9 {
            perf::start(&s);
        }
    });
    on!(on_open, |s, id| { let i = s.borrow().position(&id); if let Some(i) = i { s.borrow_mut().open(i) } });
    on!(on_open_first, |s| {
        let mut s = s.borrow_mut();
        if !s.ui().get_query().trim().is_empty() && let Some(&i) = s.found().0.first() { s.open(i) }
    });
    on!(on_searched, |s| { s.borrow().ui().invoke_launch_top(); s.borrow_mut().show_launcher() });
    on!(on_filtered, |s, k| { let ui = s.borrow().ui(); ui.set_filter(k); ui.invoke_launch_top(); s.borrow_mut().show_launcher() });
    on!(on_reload, |s| load_apps(&s));
    on!(on_pin, |s, id| {
        let mut s = s.borrow_mut();
        if let Some(i) = s.position(&id) {
            s.apps[i].pinned = !s.apps[i].pinned;
            s.save("favourites.txt", s.apps.iter().filter(|a| a.pinned).map(|a| a.id.clone()).collect());
            s.show_launcher();
        }
    });
    on!(on_move, |s, id, k| {
        let mut s = s.borrow_mut();
        if let Some(i) = s.position(&id) {
            let kind = usize::try_from(k).ok().and_then(|k| Kind::ALL.get(k).copied());
            s.apps[i].chosen = kind.filter(|k| *k != s.apps[i].auto);
            s.save("categories.txt", s.apps.iter().filter_map(|a| a.chosen.map(|k| format!("{}\t{}", k.key(), a.id))).collect());
            let l = s.lang;
            s.note = Some(format!("{} {} {}.", s.apps[i].name, l.pick("está ahora en", "is now in"), l.of(s.apps[i].kind().name())));
            s.show_launcher();
        }
    });
    on!(on_scan, |s| scan(&s));
    on!(on_stop_scan, |s| stop_scan(&s));
    on!(on_toggle, |s, i| { let mut s = s.borrow_mut(); if let Some(c) = s.rules.get_mut(i as usize) { c.on = !c.on; s.show_rules(); } });
    on!(on_ask_clean, |s| ask_clean(&s));
    on!(on_answer, |s, yes| {
        s.borrow().ui().set_asking(false);
        let pending = s.borrow_mut().pending.take();
        match pending {
            Some(Ask::Clean) if yes => clean(&s),
            Some(Ask::Protect) if yes => privacy::all(&s),
            Some(Ask::Lower(what)) if yes => privacy::lower(&s, what),
            Some(Ask::Settings(page, what)) if yes => privacy::settings(&s, page, what),
            Some(Ask::Restart) if yes => look::restart(&s),
            Some(Ask::Update(ids)) if yes => updates::install(&s, ids),
            Some(Ask::Drivers(ids, point)) if yes => drivers::install(&s, ids, point),
            Some(Ask::Drivers(..)) => drivers::forget(&s),
            Some(Ask::Release) if yes => { let _ = sys::shell_open(crate::updates::PAGE, None, windows::core::PCWSTR::null()); }
            Some(Ask::Reopen) if yes => reopen(&s),
            Some(Ask::Uninstall(p)) if yes => uninstall::uninstall(&s, *p),
            Some(Ask::Recycle) if yes => uninstall::recycle(&s),
            Some(Ask::Waiting(stop)) => stop.store(true, Ordering::Relaxed),
            _ => {}
        }
    });
    on!(on_uninstall, |s, id| uninstall::ask(&s, &id));
    on!(on_programs_searched, |s| s.borrow().show_programs());
    on!(on_programs_filtered, |s, k| { let s = s.borrow(); s.ui().set_programs_filter(k); s.show_programs() });
    on!(on_reload_programs, |s| uninstall::load(&s));
    on!(on_switch_order, |s| { let s = s.borrow(); let ui = s.ui(); ui.set_by_size(!ui.get_by_size()); s.show_programs() });
    on!(on_left_toggle, |s, path| uninstall::toggle(&s, &path));
    on!(on_left_unfold, |s, path| uninstall::unfold(&s, &path));
    on!(on_left_reveal, |_s, path| { let _ = crate::leftovers::reveal(&path); });
    on!(on_left_recycle, |s| uninstall::recycle(&s));
    on!(on_left_close, |s| uninstall::close(&s));
    on!(on_left_back, |s| uninstall::back(&s));
    on!(on_left_resume, |s, i| uninstall::resume(&s, i));
    on!(on_switch_protection, |s, id| privacy::switch(&s, &id));
    on!(on_protect_all, |s| privacy::ask_all(&s));
    on!(on_guard_tabbed, |s, i| privacy::tab(&s, i));
    on!(on_look_tabbed, |s, i| { s.borrow().ui().set_look_tab(i); look::load(&s) });
    on!(on_choose_look, |s, id| look::choose(&s, &id));
    on!(on_restore_look, |s| look::restore(&s));
    on!(on_windows_look, |s| look::windows(&s));
    on!(on_pick_look, |s| look::pick(&s));
    on!(on_place_wallpaper, |s, p| look::position(&s, p));
    on!(on_switch_colour, |s, id| look::colour(&s, &id));
    on!(on_more_colours, |_s| { let _ = sys::shell_open("ms-settings:colors", None, windows::core::PCWSTR::null()); });
    on!(on_switch_scope, |s, i| {
        let mut s = s.borrow_mut();
        let k = &mut s.looks.scope;
        let one = match i { 0 => &mut k.folders, 1 => &mut k.shortcuts, _ => &mut k.pc };
        *one = !*one;
        s.show_look();
    });
    on!(on_restart_explorer, |s| look::ask_restart(&s));
    on!(on_shop_tabbed, |s, i| shop::tab(&s, i));
    on!(on_shop_topic_chosen, |s, i| shop::topic(&s, i));
    on!(on_shop_next, |s| shop::more(&s));
    on!(on_act_offer, |s, id| shop::act(&s, &id));
    on!(on_open_offer, |s, id| shop::page(&s, &id));
    on!(on_check_updates, |s| updates::check(&s));
    on!(on_update_tabbed, |s, i| drivers::tab(&s, i));
    on!(on_check_drivers, |s| drivers::check(&s));
    on!(on_install_driver, |s, id| drivers::ask(&s, &id));
    on!(on_stop_driver, |s| drivers::stop(&s));
    on!(on_open_part, |s, i| drivers::page(&s, i));
    on!(on_update_app, |s, id| updates::ask(&s, &id));
    on!(on_pick_update, |s, id| updates::pick(&s, &id));
    on!(on_skip_update, |s, id| updates::skip(&s, &id));
    on!(on_stop_updates, |s| updates::stop(&s));
    on!(on_switch_updates_auto, |s| updates::switch_auto(&s));
    on!(on_check_brisa, |s| updates::brisa(&s));
    on!(on_reload_startup, |s| startup::load(&s));
    on!(on_switch_starter, |s, id| startup::switch(&s, &id));
    on!(on_reveal_starter, |s, id| startup::reveal(&s, &id));
    on!(on_switch_theme, |s| { let mut s = s.borrow_mut(); s.dark = !s.dark; s.show_all(); s.save_settings() });
    on!(on_switch_language, |s| {
        let mut s = s.borrow_mut();
        s.lang = if s.lang == Lang::Es { Lang::En } else { Lang::Es };
        s.show_all();
        s.save_settings()
    });
    on!(on_elevate, |s| if sys::relaunch_as_admin() { leave(&s.borrow().ui()); });

    load_apps(&state);
    updates::start(&state);
    Ok(ui)
}

