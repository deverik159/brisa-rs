//! Recorre las pantallas con la ventana fuera de la vista, comprueba lo que muestran y guarda capturas.
//! Solo borra y desinstala lo que él mismo crea, y usa una carpeta de ajustes propia.
//! `brisa <carpeta>` recorre lo principal; con `restos` o `arranque` detrás, solo esa página.

use crate::{MainWindow, app, clean, leftovers, originals::sandbox};
use slint::{ComponentHandle, LogicalSize, Model, PhysicalPosition, Timer, TimerMode};
use std::{cell::RefCell, collections::VecDeque, fs, path::{Path, PathBuf}, rc::Rc, time::{Duration, Instant}};

type Act = Box<dyn Fn(&MainWindow)>;
type Until = Box<dyn Fn(&MainWindow) -> bool>;
/// Nombre de la captura, espera en milisegundos, lo que se hace y, si lo hay, lo que se espera antes de seguir.
type Step = (&'static str, u64, Act, Option<Until>);

fn tiles(ui: &MainWindow) -> usize {
    ui.get_sections().iter().map(|s| s.tiles.row_count()).sum()
}

fn check(ok: bool, what: &str) {
    println!("{} {what}", if ok { "OK   " } else { "FALLA" });
}

fn save(ui: &MainWindow, to: PathBuf) {
    let shot = ui.window().take_snapshot().expect("captura");
    crate::art::save_png(&shot, &to).unwrap();
}

pub fn run() -> Result<(), slint::PlatformError> {
    let dir = PathBuf::from(std::env::args().nth(1).expect("carpeta de capturas").replace('/', r"\"));
    let part = std::env::args().nth(2).unwrap_or_default();
    let home = dir.join(format!("ajustes{part}"));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("settings.txt"), "dark=true\nlang=es").unwrap();
    // Estas páginas cambian ajustes de Windows: aquí, solo en una rama inventada del registro.
    let _branch = ["privacidad", "aspecto", "tienda", "versiones"].contains(&part.as_str()).then(sandbox::Branch::for_all);
    let start = Instant::now();
    let ui = app::build(home.clone())?;
    ui.window().set_position(PhysicalPosition::new(-6000, 0));
    ui.show()?;
    println!("      ventana en {} ms", start.elapsed().as_millis());

    match part.as_str() {
        "rendimiento" => return play(&ui, dir, perf_steps()),
        "restos" => return play(&ui, dir, uninstall_steps(&Rc::new(Fake::new()))),
        "aspecto" => return play(&ui, dir, look_steps(home)),
        "versiones" => return play(&ui, dir, update_steps()),
        "tienda" => return play(&ui, dir, shop_steps(home)),
        "privacidad" => return play(&ui, dir, privacy_steps(home)),
        "arranque" => return play(&ui, dir, startup_steps()),
        _ => {}
    }
    let steps = tour_steps(&dir, home);
    play(&ui, dir, steps)
}

fn tour_steps(dir: &Path, h: PathBuf) -> VecDeque<Step> {
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut add = |name, wait, f: Act| steps.push_back((name, wait, f, None));
    add("", 1500, Box::new(|_| ()));
    add("inicio", 2500, Box::new(|ui| check(tiles(ui) > 20, "lee los programas")));
    add("", 0, Box::new(|ui| check(ui.get_favourites_are_games() && ui.get_favourites().row_count() > 0, "sin favoritos, enseña los juegos")));
    add("lanzador", 700, Box::new(|ui| { ui.invoke_go(1); check(ui.get_sections().row_count() == 4, "cuatro categorías") }));
    add("juegos", 500, Box::new(|ui| {
        ui.invoke_filtered(0);
        check(tiles(ui) as i32 == ui.get_counts().row_data(0).unwrap(), "filtra juegos");
    }));
    add("buscar", 500, Box::new(|ui| {
        ui.set_query("CONFIGURACION".into());
        ui.invoke_searched();
        let first = ui.get_sections().row_data(0).unwrap().tiles.row_data(0).unwrap();
        check(first.name == "Configuración", "busca sin acentos, y si no está en la categoría mira en las demás");
    }));
    add("favoritos", 700, Box::new(move |ui| {
        ui.set_query("".into());
        ui.invoke_filtered(-1);
        let ids: Vec<_> = (0..3).map(|i| ui.get_sections().row_data(i).unwrap().tiles.row_data(1).unwrap().id).collect();
        ids.iter().for_each(|i| ui.invoke_pin(i.clone()));
        let s = ui.get_sections().row_data(0).unwrap();
        check(s.title == "Favoritos" && s.tiles.row_count() == 3, "fija favoritos arriba");
        let before = ui.get_counts().row_data(0).unwrap();
        ui.invoke_move(ids[1].clone(), 0);
        check(ui.get_counts().row_data(0).unwrap() == before + 1 && fs::read_to_string(h.join("categories.txt")).unwrap().starts_with("game\t"), "mueve de categoría y lo guarda");
        ui.invoke_move(ids[1].clone(), -1);
        check(ui.get_counts().row_data(0).unwrap() == before && fs::read_to_string(h.join("categories.txt")).unwrap().is_empty(), "vuelve a la automática");
    }));
    steps.push_back(("", 30000, Box::new(|ui: &MainWindow| ui.invoke_go(2)), Some(Box::new(|ui: &MainWindow| !ui.get_busy() && ui.get_found() != ""))));
    let mut add = |name, wait, act: Act| steps.push_back((name, wait, act, None));
    add("limpieza", 900, Box::new(|ui| check(!ui.get_busy() && ui.get_found() != "" && ui.get_can_clean(), "analiza sin borrar")));
    add("confirmar", 400, Box::new(|ui| { ui.invoke_ask_clean(); check(ui.get_asking(), "pide confirmación") }));
    add("claro-limpieza", 500, Box::new(|ui| {
        ui.invoke_answer(false);
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        check(ui.get_rules().row_data(0).unwrap().title == "Temporary files", "cambia a inglés");
    }));
    add("claro-inicio", 5600, Box::new(|ui| ui.invoke_go(0)));
    add("claro-lanzador", 500, Box::new(|ui| ui.invoke_go(1)));
    add("minimo-lanzador", 700, Box::new(|ui| { ui.invoke_switch_theme(); ui.window().set_size(LogicalSize::new(860.0, 580.0)) }));
    add("minimo-limpieza", 500, Box::new(|ui| ui.invoke_go(2)));
    add("minimo-inicio", 2500, Box::new(|ui| ui.invoke_go(0)));

    // Una limpieza de principio a fin, solo sobre archivos creados aquí.
    let l = Rc::new(RefCell::new(None::<PathBuf>));
    let gone = l.clone();
    let trash = dir.join("basura");
    fs::create_dir_all(trash.join("sub")).unwrap();
    fs::write(trash.join("sub").join("a.tmp"), vec![0; 3 << 20]).unwrap();
    fs::write(trash.join("en-uso.tmp"), b"x").unwrap();
    let held = Rc::new(RefCell::new(Some({
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).share_mode(0).open(trash.join("en-uso.tmp")).unwrap()
    })));
    // Una segunda carpeta que aparece después, y una lectura que se puede hacer lenta.
    let later = dir.join("basura-nueva");
    let _ = fs::remove_dir_all(&later);
    let slow = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (t, n, w) = (trash.clone(), later.clone(), slow.clone());
    add("", 1200, Box::new(move |ui| {
        ui.invoke_switch_language();
        let (t, n, w) = (t.clone(), n.clone(), w.clone());
        app::use_rules(move || {
            if w.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(2500));
            }
            let mut other = clean::sample(n.clone());
            other.title = ("Nueva", "New");
            [clean::sample(t.clone())].into_iter().chain(n.is_dir().then_some(other)).collect()
        });
        ui.invoke_go(2);
        ui.invoke_scan();
    }));
    let t = trash.clone();
    add("", 300, Box::new(move |ui| {
        check(ui.get_found() == "3 MB" && t.join("sub").join("a.tmp").exists(), "mide los archivos de prueba");
        check(ui.get_clean_note().starts_with("Analizado a las"), "dice cuándo analizó");
        ui.invoke_toggle(0);
        fs::create_dir_all(&later).unwrap();
        fs::write(later.join("b.tmp"), vec![0; 2 << 20]).unwrap();
        ui.invoke_scan();
        ui.invoke_stop_scan();
        check(ui.get_scanning(), "un doble clic no detiene el análisis");
        l.borrow_mut().replace(later.clone());
    }));
    let v = slow.clone();
    add("limpieza-otra-vez", 1200, Box::new(move |ui| {
        let r: Vec<_> = ui.get_rules().iter().collect();
        check(r.len() == 2 && r[1].status == "2 MB" && ui.get_found() == "2 MB", "al volver a analizar ve la carpeta nueva");
        check(!r[0].on && r[1].on, "conserva lo que estaba desmarcado");
        ui.invoke_toggle(0);
        fs::remove_dir_all(gone.borrow_mut().take().unwrap()).unwrap();
        v.store(true, std::sync::atomic::Ordering::Relaxed);
        ui.invoke_scan();
    }));
    let v = slow.clone();
    add("limpieza-detenida", 300, Box::new(move |ui| {
        check(ui.get_scanning() && ui.get_busy(), "una carpeta lenta sigue analizándose");
        ui.invoke_stop_scan();
        check(!ui.get_scanning() && !ui.get_busy() && ui.get_clean_note().starts_with("Análisis detenido"), "se puede detener");
        v.store(false, std::sync::atomic::Ordering::Relaxed);
        ui.invoke_scan();
    }));
    add("", 2600, Box::new(|ui| check(!ui.get_busy() && ui.get_rules().row_count() == 1 && ui.get_found() == "3 MB", "y empezar otro enseguida")));
    let t = trash.clone();
    add("", 300, Box::new(move |ui| {
        check(ui.get_found() == "3 MB" && ui.get_rules().row_count() == 1 && t.exists(), "lo que llega del análisis detenido se descarta");
        ui.invoke_ask_clean();
        ui.invoke_answer(false);
        ui.invoke_scan();
    }));
    let t = trash.clone();
    add("", 1500, Box::new(move |ui| {
        check(t.join("sub").join("a.tmp").exists(), "cancelar no borra nada");
        ui.invoke_ask_clean();
        ui.invoke_answer(true);
    }));
    add("limpio", 300, Box::new(move |ui| {
        check(!trash.join("sub").exists() && trash.join("en-uso.tmp").exists(), "borra lo marcado y respeta lo que está en uso");
        check(ui.get_clean_note() == "Liberaste 3 MB. 1 archivo en uso sin tocar.", &format!("cuenta lo que hizo: {}", ui.get_clean_note()));
        held.borrow_mut().take();
        let _ = fs::remove_dir_all(&trash);
    }));

    steps
}

/// Un programa que no existe, apuntado en Windows como instalado, con archivos y desinstalador propios.
struct Fake {
    name: String,
    root: PathBuf,
    dir: PathBuf,
    data: PathBuf,
    /// Otro programa que tiene abierto uno de sus archivos.
    busy: RefCell<Option<std::process::Child>>,
}

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

impl Fake {
    fn new() -> Self {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let name = format!("BrisaPrueba{stamp}");
        let root = std::env::temp_dir().join(format!("caja-{name}"));
        let me = Self { dir: root.join(&name), data: crate::sys::folders().local.join(&name), root, name, busy: Default::default() };
        fs::create_dir_all(me.dir.join("resto")).unwrap();
        fs::write(me.dir.join("resto").join("log.txt"), vec![1; 700 << 10]).unwrap();
        fs::write(me.dir.join("config.ini"), vec![1; 300]).unwrap();
        fs::create_dir_all(&me.data).unwrap();
        fs::write(me.data.join("partida.sav"), "x").unwrap();
        fs::write(me.root.join("nada.cmd"), "@exit\r\n").unwrap();
        // Se cierra al instante, se borra de la lista y sigue trabajando, como el de Armoury Crate.
        fs::write(me.root.join("fin.cmd"), format!("@ping -n 4 127.0.0.1 >nul\r\n@reg delete \"HKCU\\{KEY}\\{}\" /f >nul\r\n@ping -n 9 127.0.0.1 >nul\r\n@echo x>\"{}\"\r\n@exit\r\n", me.name, me.root.join("acabado.txt").display())).unwrap();
        fs::write(me.root.join("quitar.cmd"), format!("@start \"\" /min cmd /c \"{}\"\r\n@exit\r\n", me.root.join("fin.cmd").display())).unwrap();
        let k = windows_registry::CURRENT_USER.create(format!("{KEY}\\{}", me.name)).unwrap();
        k.set_string("DisplayName", &me.name).unwrap();
        k.set_string("InstallLocation", me.dir.to_string_lossy()).unwrap();
        me.uninstaller("nada.cmd");
        // Lo que deja roto en Windows: un registro sin nombre y una tarea que no abre nada.
        let gone = me.dir.join("borrado");
        windows_registry::CURRENT_USER.create(format!("{KEY}\\{}-suelto", me.name)).unwrap().set_string("InstallLocation", gone.to_string_lossy()).unwrap();
        me.schtasks(&["/create", "/tn", &me.name, "/tr", &format!("'{}' /x", gone.join("a.exe").display()), "/sc", "daily", "/st", "03:00", "/f"]);
        me
    }
    fn schtasks(&self, args: &[&str]) -> bool {
        std::process::Command::new("schtasks").args(args).output().unwrap().status.success()
    }
    fn pieces(&self) -> [String; 2] {
        [format!("entry|cu|{}-suelto", self.name), format!(r"task|\{}", self.name)]
    }
    fn hold(&self) {
        use std::{os::windows::fs::OpenOptionsExt, process::Stdio};
        let file = fs::OpenOptions::new().append(true).share_mode(3).open(self.dir.join("resto").join("log.txt")).unwrap();
        *self.busy.borrow_mut() = Some(std::process::Command::new("sort").stdin(Stdio::piped()).stdout(file).spawn().unwrap());
    }
    fn release(&self) {
        if let Some(mut p) = self.busy.borrow_mut().take() {
            drop(p.stdin.take());
            let _ = p.wait();
        }
    }
    fn uninstaller(&self, file: &str) {
        let k = windows_registry::CURRENT_USER.create(format!("{KEY}\\{}", self.name)).unwrap();
        k.set_string("UninstallString", format!("\"{}\"", self.root.join(file).display())).unwrap();
    }
    fn id(&self) -> String {
        format!("cu|{}", self.name)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.release();
        let _ = windows_registry::CURRENT_USER.remove_tree(format!("{KEY}\\{}", self.name));
        let _ = windows_registry::CURRENT_USER.remove_tree(format!("{KEY}\\{}-suelto", self.name));
        self.schtasks(&["/delete", "/tn", &self.name, "/f"]);
        let _ = fs::remove_dir_all(&self.data);
        let _ = fs::remove_dir_all(&self.root);
        leftovers::purge_test_items(&self.name);
    }
}

fn uninstall_steps(fake: &Rc<Fake>) -> VecDeque<Step> {
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |name, wait, act: fn(&MainWindow, &Fake), until: fn(&MainWindow, &Fake) -> bool| {
        let (a, b) = (fake.clone(), fake.clone());
        steps.push_back((name, wait, Box::new(move |ui: &MainWindow| act(ui, &a)), Some(Box::new(move |ui: &MainWindow| until(ui, &b)))));
    };
    fn there(ui: &MainWindow, f: &Fake) -> bool {
        ui.get_programs().iter().any(|p| p.id == f.id().as_str())
    }
    /// Si Windows lo tiene en su lista.
    fn there_now(f: &Fake) -> bool {
        windows_registry::CURRENT_USER.open(format!("{KEY}\\{}", f.name)).is_ok()
    }
    fn children(ui: &MainWindow) -> usize {
        ui.get_left_items().iter().filter(|i| i.depth > 0).count()
    }

    step("desinstalar", 30000, |ui, _f| ui.invoke_go(3), |ui, f| there(ui, f) && ui.get_programs_counts().row_data(2) > Some(0) && ui.get_programs().iter().filter(|p| p.has_icon).count() > 10 && ui.get_programs().iter().any(|p| p.id == f.id().as_str() && !p.size.is_empty()));
    step("desinstalar-buscar", 300, |ui, f| {
        check(there(ui, f), "lee los programas instalados");
        let sizes: Vec<_> = ui.get_programs().iter().map(|p| p.share).collect();
        check(sizes.is_sorted_by(|a, b| a >= b), "ordena por tamaño");
        ui.invoke_switch_order();
        let names: Vec<_> = ui.get_programs().iter().map(|p| crate::text::fold(&p.name)).collect();
        check(names.is_sorted(), "ordena por nombre");
        ui.set_programs_query(f.name.to_uppercase().into());
        ui.invoke_programs_searched();
        check(ui.get_programs().row_count() == 1, "busca por nombre");
        ui.invoke_uninstall(f.id().into());
        check(ui.get_asking(), "pregunta antes de desinstalar");
    }, |_ui, _f| false);
    step("", 8000, |ui, f| {
        ui.invoke_answer(false);
        check(!ui.get_removing() && !ui.get_asking(), "cancelar no desinstala");
        ui.invoke_uninstall(f.id().into());
        ui.invoke_answer(true);
    }, |ui, _f| ui.get_asking());
    step("esperando", 1200, |ui, _f| check(ui.get_asking() && ui.get_question().ok.is_empty(), "espera al desinstalador"), |_ui, _f| false);
    step("", 8000, |ui, _f| ui.invoke_answer(false), |ui, _f| !ui.get_removing());
    step("", 3000, |ui, f| {
        check(ui.get_left_title() == "" && f.dir.exists(), "dejar de esperar no toca nada");
        f.uninstaller("quitar.cmd");
        ui.invoke_reload_programs();
    }, |_ui, _f| false);
    step("", 25000, |ui, f| {
        ui.invoke_uninstall(f.id().into());
        ui.invoke_answer(true);
    }, |ui, _f| ui.get_question().ok == "Ya terminó");
    step("sigue-abierto", 25000, |ui, f| {
        check(!there_now(f) && !f.root.join("acabado.txt").exists() && ui.get_asking() && ui.get_left_title() == "", "no lo da por quitado mientras su desinstalador trabaja");
    }, |ui, _f| ui.get_left_title() != "");
    step("", 5000, |ui, f| {
        check(f.root.join("acabado.txt").exists() && ui.get_left_title() == format!("Restos de {}", f.name), "detecta el final real y enseña los restos");
        let items: Vec<_> = ui.get_left_items().iter().collect();
        check(items.len() == 4 && items[0].check == 1 && items[1..].iter().all(|i| i.check == 0), "marca el programa y deja sin marcar los datos");
        check(items.iter().filter(|i| i.kind == 3).count() == 2, "enseña el registro y la tarea que quedaron rotos");
        ui.invoke_left_unfold(f.dir.to_string_lossy().as_ref().into());
    }, |ui, _f| children(ui) == 2);
    step("restos", 5000, |ui, f| {
        check(children(ui) == 2, "abre la carpeta");
        ui.invoke_left_unfold(f.dir.join("resto").to_string_lossy().as_ref().into());
        ui.invoke_left_toggle(f.dir.join("config.ini").to_string_lossy().as_ref().into());
        check(ui.get_left_items().iter().any(|i| i.name == "config.ini" && i.check == 0) && ui.get_left_items().row_data(0).unwrap().check == 2, "quitar un archivo deja la carpeta a medias");
    }, |ui, _f| children(ui) == 3);
    step("restos-piezas", 500, |ui, f| {
        f.pieces().iter().for_each(|p| ui.invoke_left_toggle(p.into()));
        check(ui.get_left_note().contains("2 piezas de Windows"), "cuenta las piezas marcadas");
    }, |_ui, _f| false);
    step("restos-espera", 500, |ui, f| {
        ui.invoke_left_back();
        check(ui.get_left_title() == "" && ui.get_programs().iter().all(|p| p.id != f.id().as_str()) && !ui.get_removing(), "vuelve a la lista sin quitar nada");
        check(ui.get_left_waiting().iter().eq([f.name.as_str()]) && f.dir.join("resto").exists(), "guarda la revisión para después");
        ui.set_programs_query("".into());
        ui.invoke_programs_searched();
        let other = ui.get_programs().row_data(0).unwrap().id;
        ui.invoke_uninstall(other);
        check(ui.get_asking(), "deja elegir otro programa");
        ui.invoke_answer(false);
    }, |_ui, _f| false);
    step("", 500, |ui, _f| {
        ui.invoke_left_resume(0);
        check(ui.get_left_note().contains("2 piezas de Windows") && ui.get_left_waiting().row_count() == 0, "retoma la revisión como estaba");
        ui.invoke_go(3);
        check(ui.get_left_title() == "" && ui.get_left_waiting().row_count() == 1, "el menú también vuelve a la lista");
        ui.invoke_go(0);
        ui.invoke_go(3);
        ui.invoke_left_resume(0);
    }, |_ui, _f| false);
    step("restos-claro", 500, |ui, _f| {
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
    }, |_ui, _f| false);
    step("restos-ocupado", 40000, |ui, f| { f.hold(); ui.invoke_left_recycle() }, |ui, _f| !ui.get_removing() && ui.get_asking());
    step("restos-fin", 40000, |ui, f| {
        let q = ui.get_question();
        check(q.title.contains("sort.exe") && q.ok == "Try again" && f.dir.join("resto").join("log.txt").exists(), "dice qué programa impide borrar");
        f.release();
        ui.invoke_answer(true);
    }, |ui, _f| !ui.get_removing() && ui.get_asking());
    step("desinstalar-claro", 1500, |ui, f| {
        check(!f.dir.join("resto").exists() && f.dir.join("config.ini").exists() && f.data.join("partida.sav").exists(), "quita lo marcado y respeta lo demás");
        check(leftovers::purge_test_items(&f.name) == 1, "lo quitado estaba en la papelera");
        check(!f.pieces().iter().any(|p| leftovers::exists(p)), "quita el registro y la tarea");
        let copy = PathBuf::from(ui.get_question_items().row_data(0).unwrap_or_default().as_str());
        check(fs::read_dir(&copy).is_ok_and(|d| d.count() == 2), "guarda una copia de los dos y dice dónde");
        ui.invoke_answer(true);
        ui.set_programs_query("".into());
        ui.invoke_switch_order();
        check(ui.get_left_title() == "" && !there(ui, f), "vuelve a la lista, ya sin el programa");
    }, |_ui, _f| false);
    steps
}

/// Una entrada de arranque de mentira, que se quita al terminar.
struct Entry(String);
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
impl Drop for Entry {
    fn drop(&mut self) {
        for key in [RUN, APPROVED] {
            let _ = windows_registry::CURRENT_USER.options().read().write().open(key).and_then(|k| k.remove_value(&self.0));
        }
    }
}

fn startup_steps() -> VecDeque<Step> {
    let name = format!("Brisa Prueba {}", std::process::id());
    let me = std::env::current_exe().unwrap();
    windows_registry::CURRENT_USER.create(RUN).unwrap().set_string(&name, format!("\"{}\" icon", me.display())).unwrap();
    let entry = Rc::new(Entry(name));
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |name, wait, act: fn(&MainWindow, &str), until: fn(&MainWindow, &str) -> bool| {
        let (a, b) = (entry.clone(), entry.clone());
        steps.push_back((name, wait, Box::new(move |ui: &MainWindow| act(ui, &a.0)), Some(Box::new(move |ui: &MainWindow| until(ui, &b.0)))));
    };
    fn on(ui: &MainWindow, name: &str) -> Option<bool> {
        ui.get_starters().iter().find(|s| s.name == name).map(|s| s.on)
    }
    fn mark(name: &str) -> Option<u8> {
        windows_registry::CURRENT_USER.open(APPROVED).and_then(|k| k.get_value(name)).ok().and_then(|v| v.first().copied())
    }
    step("", 15000, |ui, _| ui.invoke_go(4), |ui, n| on(ui, n).is_some() && ui.get_starters().iter().filter(|s| s.has_icon).count() > 3);
    step("arranque", 400, |ui, n| check(on(ui, n) == Some(true) && mark(n).is_none(), "enseña lo que se abre con Windows"), |_, _| false);
    step("arranque-apagado", 4000, |ui, n| ui.invoke_switch_starter(format!("run|cu|{n}").into()), |ui, n| !ui.get_switching() && on(ui, n) == Some(false));
    step("", 4000, |ui, n| {
        check(on(ui, n) == Some(false) && mark(n) == Some(3), "lo apaga con un clic");
        check(windows_registry::CURRENT_USER.open(RUN).unwrap().get_string(n).is_ok(), "apagar no lo borra");
        ui.invoke_switch_starter(format!("run|cu|{n}").into());
    }, |ui, n| !ui.get_switching() && on(ui, n) == Some(true));
    step("arranque-claro", 700, |ui, n| {
        check(on(ui, n) == Some(true) && mark(n) == Some(2), "lo vuelve a encender");
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
    }, |_, _| false);
    steps
}

fn chosen(ui: &MainWindow) -> Option<String> {
    ui.get_samples().iter().find(|s| s.current).map(|s| s.id.to_string())
}

fn look_steps(home: PathBuf) -> VecDeque<Step> {
    // Un escritorio de mentira, con un acceso directo.
    let desk = home.join("caja").join("Escritorio");
    fs::create_dir_all(&desk).unwrap();
    let url = "[InternetShortcut]\r\nURL=https://example.com/\r\nIconFile=C:\\Windows\\explorer.exe\r\nIconIndex=0\r\n";
    fs::write(desk.join("web.url"), url).unwrap();
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |name, wait, act: Act, until: fn(&MainWindow) -> bool| steps.push_back((name, wait, act, Some(Box::new(until))));
    let quiet: fn(&MainWindow) -> bool = |ui| !ui.get_dressing() && !ui.get_look_loading();
    let log = |what: &str| crate::desktop::LOG.lock().unwrap().iter().any(|l| l.contains(what));
    step("", 9000, Box::new(|ui| ui.invoke_go(6)), quiet);
    step("aspecto-fondo", 9000, Box::new(|ui| { check(ui.get_samples().row_count() == 7 && !ui.get_look_changed(), "enseña los fondos"); ui.invoke_choose_look("scene:cobre".into()) }), quiet);
    step("", 9000, Box::new(move |ui| {
        check(chosen(ui).as_deref() == Some("scene:cobre") && log("cobre.png") && ui.get_look_changed(), "pone un fondo y guarda el anterior");
        ui.invoke_restore_look();
    }), quiet);
    step("", 9000, Box::new(move |ui| { check(log("antes.jpg") && !ui.get_look_changed() && chosen(ui).is_none(), "recupera el fondo"); ui.invoke_look_tabbed(1) }), quiet);
    step("aspecto-punteros", 9000, Box::new(|ui| { check(ui.get_samples().iter().all(|s| s.images.row_count() == 3), "enseña los punteros"); ui.invoke_choose_look("drawn:menta".into()) }), quiet);
    step("", 9000, Box::new(|ui| { check(chosen(ui).as_deref() == Some("drawn:menta"), "pone unos punteros"); ui.invoke_restore_look() }), quiet);
    step("", 9000, Box::new(|ui| { check(!ui.get_look_changed(), "recupera los punteros"); ui.invoke_look_tabbed(2) }), quiet);
    step("aspecto-iconos", 9000, Box::new(|ui| ui.invoke_choose_look("drawn:grafito".into())), quiet);
    let d = desk.clone();
    step("", 9000, Box::new(move |ui| {
        check(chosen(ui).as_deref() == Some("drawn:grafito") && d.join("desktop.ini").is_file() && fs::read_to_string(d.join("web.url")).unwrap() != url, "pone unos iconos");
        ui.invoke_restore_look();
    }), quiet);
    step("aspecto-colores", 900, Box::new(move |ui| {
        check(!desk.join("desktop.ini").exists() && fs::read_to_string(desk.join("web.url")).unwrap() == url, "recupera los iconos");
        ui.invoke_look_tabbed(3);
        ui.invoke_switch_colour("dark".into());
    }), |_| false);
    step("aspecto-claro", 9000, Box::new(|ui| {
        check(ui.get_colours().row_data(0).unwrap().on && ui.get_look_changed(), "cambia los colores");
        ui.invoke_restore_look();
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
        ui.invoke_look_tabbed(2);
    }), |ui| !ui.get_dressing() && !ui.get_look_changed());
    steps
}

fn shop_steps(home: PathBuf) -> VecDeque<Step> {
    let b = Rc::new(RefCell::new(String::new()));
    let c = b.clone();
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |name, wait, act: Act, until: fn(&MainWindow) -> bool| steps.push_back((name, wait, act, Some(Box::new(until))));
    let quiet: fn(&MainWindow) -> bool = |ui| !ui.get_dressing() && ui.get_offers().iter().all(|o| !o.working);
    step("tienda-fondos", 20000, Box::new(|ui| ui.invoke_go(7)), |ui| ui.get_offers().iter().filter(|o| o.has_preview).count() > 9);
    step("", 700, Box::new(|ui| { check(ui.get_offers().row_count() > 9 && ui.get_shop_more(), "enseña fotos de Wikimedia"); }), |_| false);
    for (i, name) in ["tienda-bosques", "tienda-mar", "tienda-espacio", "tienda-ciudades", "tienda-aves"].into_iter().enumerate() {
        step(name, 20000, Box::new(move |ui| {
            ui.invoke_shop_topic_chosen(i as i32 + 1);
            check(ui.get_offers().row_count() >= 20 && !ui.get_shop_loading(), "el tema enseña sus fotos al momento");
        }), |ui| ui.get_offers().iter().all(|o| o.has_preview));
        step("", 0, Box::new(|ui| check(ui.get_offers().iter().all(|o| o.has_preview) && !ui.get_shop_again(), "llegan todas las miniaturas")), |_| true);
    }
    step("", 0, Box::new(|ui| ui.invoke_shop_tabbed(1)), |_| true);
    step("tienda-punteros", 20000, Box::new(|ui| {
        check(ui.get_offers().row_count() == 10, "diez juegos de punteros");
        ui.invoke_act_offer("punto-negro".into());
        check(ui.get_offers().iter().any(|o| o.working), "avisa de que está descargando");
    }), quiet);
    step("", 9000, Box::new(move |ui| {
        check(ui.get_offers().iter().any(|o| o.id == "punto-negro" && o.installed) && home.join("store").join("punto-negro").join("Arrow.cur").is_file(), "instala un juego");
        ui.invoke_act_offer("punto-negro".into());
    }), quiet);
    fn arrow() -> String {
        crate::originals::spot(crate::originals::Hive::User, r"Control Panel\Cursors", "Arrow").capture().unwrap()
    }
    let before = arrow();
    step("tienda-puesto", 9000, Box::new(|ui| {
        check(ui.get_shop_changed() && ui.get_shop_note().starts_with("Hecho"), "al usarlo, deja volver atrás desde la tienda");
        ui.invoke_windows_look();
    }), quiet);
    step("", 9000, Box::new(move |ui| {
        check(arrow() != before && ui.get_shop_changed() && ui.get_shop_note().contains("originales de Windows"), "pone los punteros de Windows");
        ui.invoke_restore_look();
        *b.borrow_mut() = before.clone();
    }), quiet);
    step("", 9000, Box::new(move |ui| {
        check(arrow() == *c.borrow() && !ui.get_shop_changed(), "recupera los punteros de antes");
        ui.invoke_act_offer("punto-negro".into());
    }), quiet);
    step("", 9000, Box::new(|ui| { ui.invoke_go(6); ui.invoke_look_tabbed(1) }), |ui| !ui.get_look_loading() && ui.get_samples().row_count() > 7);
    step("tienda-claro", 600, Box::new(|ui| {
        check(chosen(ui).as_deref() == Some("pack:punto-negro") && ui.get_look_changed(), "lo usa y aparece en Personalizar");
        ui.invoke_go(7);
        ui.invoke_shop_tabbed(2);
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
    }), |_| false);
    // Un juego completo, dibujado aquí a partir de los SVG de su autor.
    step("tienda-iconos", 20000, Box::new(|ui| {
        check(ui.get_offers().row_count() == 20, "veinte juegos de iconos");
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(1120.0, 740.0));
        ui.invoke_act_offer("mac-azul".into());
    }), quiet);
    step("", 9000, Box::new(|ui| {
        check(ui.get_offers().iter().any(|o| o.id == "mac-azul" && o.installed), "instala un juego de SVG");
        ui.invoke_act_offer("mac-azul".into());
    }), quiet);
    step("tienda-iconos-puesto", 9000, Box::new(|ui| {
        check(ui.get_shop_changed() && ui.get_shop_note().contains("como administrador"), "lo pone y dice qué falta");
        ui.invoke_go(6);
        ui.invoke_look_tabbed(2);
    }), |ui| !ui.get_look_loading() && ui.get_samples().row_count() == 3);
    steps
}

fn perf_steps() -> VecDeque<Step> {
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |name, wait, act: Act, until: fn(&MainWindow) -> bool| steps.push_back((name, wait, act, Some(Box::new(until))));
    let points = |ui: &MainWindow| ui.get_cpu_line().split_whitespace().count() / 2;
    step("", 700, Box::new(move |ui| check(ui.get_gauges().row_count() == 0 && points(ui) == 0, "no lee nada antes de abrir la página")), |_| false);
    step("rendimiento", 14000, Box::new(|ui| ui.invoke_go(9)), |ui| ui.get_cpu_line().split_whitespace().count() >= 18);
    step("rendimiento-claro", 2500, Box::new(|ui| {
        let g: Vec<_> = ui.get_gauges().iter().collect();
        check(g.len() >= 2 && g.iter().all(|g| (0.0..=1.0).contains(&g.level)) && g[1].level > 0.0, "enseña el uso");
        check(ui.get_heats().iter().any(|h| h.name.contains("C:")), "enseña los discos");
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
    }), |_| false);
    step("", 1500, Box::new(|ui| ui.invoke_go(8)), |_| false);
    let seen = Rc::new(RefCell::new(String::new()));
    let s = seen.clone();
    step("", 2500, Box::new(move |ui| *s.borrow_mut() = ui.get_cpu_line().into()), |_| false);
    step("", 3500, Box::new(move |ui| {
        check(*seen.borrow() == ui.get_cpu_line().as_str(), "deja de leer al salir");
        ui.invoke_go(9);
    }), |ui| (2..12).contains(&ui.get_cpu_line().split_whitespace().count()));
    step("", 100, Box::new(move |ui| check((1..6).contains(&points(ui)), "vuelve a empezar al entrar")), |_| false);
    steps
}

fn update_steps() -> VecDeque<Step> {
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |name, wait, act: Act, until: fn(&MainWindow) -> bool| steps.push_back((name, wait, act, Some(Box::new(until))));
    step("versiones", 9000, Box::new(|ui| { ui.invoke_go(8); check(ui.get_updates().row_count() == 0 && !ui.get_checking(), "no busca hasta que se le pide"); ui.invoke_check_updates() }), |ui| !ui.get_checking() && ui.get_updates().row_count() > 0);
    step("versiones-elegir", 400, Box::new(|ui| {
        check(ui.get_updates().row_count() == 3 && ui.get_updates_ready() == 3 && ui.get_updates_picked() == 0, "enseña las versiones nuevas");
        ui.invoke_skip_update("Prueba.Editor".into());
        ui.invoke_pick_update("Prueba.Musica".into());
        let last = ui.get_updates().row_data(2).unwrap();
        check(ui.get_updates_ready() == 2 && last.id == "Prueba.Editor" && last.skipped && !last.group.is_empty(), "lo excluido baja a su propia lista");
        check(ui.get_updates_picked() == 1 && ui.get_updates().iter().any(|u| u.id == "Prueba.Musica" && u.picked), "marca lo elegido");
    }), |_| false);
    step("versiones-elegidas", 400, Box::new(|ui| {
        ui.invoke_update_app("".into());
        check(ui.get_asking() && ui.get_question_items().row_count() == 1 && ui.get_question().title.contains("Música"), "con algo marcado solo actualiza eso");
        ui.invoke_answer(false);
        ui.invoke_pick_update("Prueba.Musica".into());
        ui.invoke_update_app("".into());
        check(ui.get_question_items().row_count() == 2 && !ui.get_question_items().iter().any(|t| t.contains("Editor")), "sin nada marcado, todos menos lo excluido");
        ui.invoke_answer(false);
        ui.invoke_check_updates();
    }), |ui| !ui.get_checking());
    step("versiones-todas", 400, Box::new(|ui| {
        check(ui.get_updates_ready() == 2, "recuerda lo excluido al buscar otra vez");
        ui.invoke_skip_update("Prueba.Editor".into());
        check(ui.get_updates_ready() == 3 && ui.get_updates().iter().all(|u| !u.skipped), "se puede volver a incluir");
        ui.invoke_update_app("".into()); check(ui.get_asking() && ui.get_question_items().row_count() == 3, "pregunta antes") }), |_| false);
    step("versiones-va", 300, Box::new(|ui| ui.invoke_answer(true)), |_| false);
    step("versiones-fin", 9000, Box::new(|ui| check(ui.get_updating() && ui.get_updates().iter().any(|u| u.working), "dice cuál está actualizando")), |ui| !ui.get_updating() && !ui.get_checking());
    step("", 300, Box::new(|ui| {
        check(ui.get_question().title == "2 programas actualizados" && ui.get_question_items().row_count() == 1 && ui.get_updates().row_count() == 1, "cuenta lo que salió bien y lo que no");
        ui.invoke_answer(true);
    }), |_| false);
    step("drivers", 9000, Box::new(|ui| ui.invoke_update_tabbed(1)), |ui| ui.get_parts().row_count() > 0);
    step("", 9000, Box::new(|ui| {
        check(ui.get_parts().row_count() > 0 && ui.get_driver_offers().row_count() == 0 && !ui.get_seeking(), "enseña los drivers del equipo sin usar internet");
        ui.invoke_check_drivers();
    }), |ui| !ui.get_seeking());
    step("drivers-pregunta", 400, Box::new(|ui| {
        check(ui.get_driver_offers().row_count() == 2, "enseña los drivers más nuevos");
        ui.invoke_install_driver("".into());
        check(ui.get_asking() && ui.get_question_items().row_count() == 2 && ui.get_question().text.contains("punto de restauración") && ui.get_question().text.contains("GB") && !ui.get_question().warning.is_empty(), "avisa y pregunta antes de instalar");
    }), |_| false);
    step("", 9000, Box::new(|ui| { ui.invoke_answer(true); check(ui.get_fitting() && ui.get_driver_offers().iter().all(|o| o.working), "dice cuáles está instalando") }), |ui| ui.get_fetching());
    step("drivers-descarga", 700, Box::new(|ui| check(ui.get_fetching(), "deja parar la descarga")), |_| false);
    step("", 9000, Box::new(|ui| { check(ui.get_drivers_note().contains("GB") || ui.get_drivers_note().contains("MB"), "dice cuánto lleva"); ui.invoke_stop_driver() }), |ui| !ui.get_fitting() && !ui.get_seeking());
    step("", 9000, Box::new(|ui| {
        check(ui.get_question().title == "Descarga detenida" && ui.get_driver_offers().row_count() == 2, "si se para, no instala nada");
        ui.invoke_answer(true);
        ui.invoke_install_driver("".into());
        ui.invoke_answer(true);
    }), |ui| !ui.get_fitting());
    step("drivers-sin-punto", 400, Box::new(|ui| check(ui.get_asking() && ui.get_question().ok == "Instalar sin él" && ui.get_driver_offers().row_count() == 2, "sin punto de restauración, pregunta antes de seguir")), |_| false);
    step("", 9000, Box::new(|ui| ui.invoke_answer(false)), |_| true);
    step("", 9000, Box::new(|ui| {
        check(!ui.get_fitting() && !ui.get_asking(), "decir que no lo deja todo como está");
        ui.invoke_install_driver(ui.get_driver_offers().row_data(0).unwrap().id);
        ui.invoke_answer(true);
    }), |ui| !ui.get_fitting() && !ui.get_seeking());
    step("", 9000, Box::new(|ui| {
        check(ui.get_question().title == "Drivers instalados" && ui.get_question().text.contains("Reinicia") && ui.get_driver_offers().row_count() == 1, "instala el elegido y pide reiniciar");
        ui.invoke_answer(true);
        ui.invoke_install_driver("".into());
        ui.invoke_answer(true);
    }), |ui| !ui.get_fitting() && !ui.get_seeking());
    step("drivers-fin", 300, Box::new(|ui| check(ui.get_question().title == "Faltó alguno" && ui.get_driver_offers().row_count() == 1, "cuenta lo que faltó")), |_| false);
    step("drivers-ingles", 500, Box::new(|ui| {
        ui.invoke_answer(true);
        ui.invoke_switch_language();
        ui.invoke_switch_theme();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
    }), |_| false);
    step("", 300, Box::new(|ui| {
        ui.invoke_switch_language();
        ui.invoke_switch_theme();
        ui.invoke_update_tabbed(0);
    }), |_| false);
    step("versiones-claro", 700, Box::new(|ui| {
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
    }), |_| false);
    steps
}

fn privacy_steps(home: PathBuf) -> VecDeque<Step> {
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |name, wait, act: Act, until: fn(&MainWindow) -> bool| steps.push_back((name, wait, act, Some(Box::new(until))));
    fn on(ui: &MainWindow) -> usize {
        ui.get_protections().iter().filter(|p| p.on).count()
    }
    step("", 5000, Box::new(|ui| ui.invoke_go(5)), |ui| ui.get_protections().row_count() == 14);
    step("privacidad", 5000, Box::new(|ui| { check(on(ui) == 0, "lee los ajustes"); ui.invoke_switch_protection("adid".into()) }), |ui| !ui.get_protecting());
    let h = home.clone();
    step("privacidad-todo", 400, Box::new(move |ui| {
        check(on(ui) == 1 && fs::read_to_string(h.join("originals-privacy.txt")).unwrap().contains("AdvertisingInfo|Enabled\tabsent"), "activa uno y guarda cómo estaba");
        ui.invoke_protect_all();
        check(ui.get_asking() && ui.get_question().title == "¿Activar 13 protecciones?", "pregunta antes de activar todas");
    }), |_| false);
    step("", 5000, Box::new(|ui| { ui.invoke_answer(true) }), |ui| !ui.get_protecting() && ui.get_asking());
    step("", 5000, Box::new(|ui| {
        check(on(ui) == 14 && !ui.get_can_protect(), "activa todas");
        ui.invoke_answer(true);
        ui.invoke_switch_protection("edge".into());
    }), |ui| !ui.get_protecting());
    step("privacidad-claro", 700, Box::new(move |ui| {
        check(on(ui) == 13 && !fs::read_to_string(home.join("originals-privacy.txt")).unwrap().contains("Edge"), "deshace una y deja las demás");
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        ui.window().set_size(LogicalSize::new(860.0, 580.0));
    }), |_| false);
    step("optimizar-ingles", 400, Box::new(|ui| ui.invoke_guard_tabbed(1)), |_| false);
    step("optimizar", 400, Box::new(|ui| {
        ui.window().set_size(LogicalSize::new(1080.0, 720.0));
        ui.invoke_switch_theme();
        ui.invoke_switch_language();
        check(ui.get_protections().row_count() == 7 && on(ui) == 0 && ui.get_can_protect(), "la otra pestaña trae los ajustes de optimización");
    }), |_| false);
    step("optimizar-widgets", 400, Box::new(|ui| {
        ui.invoke_switch_protection("widgets".into());
        check(ui.get_asking() && ui.get_question().ok == "Abrir Configuración" && !ui.get_protecting(), "los widgets se cambian en Configuración, sin error");
    }), |_| false);
    step("", 5000, Box::new(|ui| {
        ui.invoke_answer(false);
        ui.invoke_protect_all();
        check(ui.get_asking() && ui.get_question_items().row_count() == 4 && !ui.get_question_items().iter().any(|t| t.contains("núcleo")), "lo recomendado no baja la protección");
        ui.invoke_answer(true);
    }), |ui| !ui.get_protecting() && ui.get_asking());
    step("optimizar-nucleo", 400, Box::new(|ui| {
        check(on(ui) == 4 && !ui.get_can_protect(), "activa lo recomendado");
        ui.invoke_answer(true);
        ui.invoke_switch_protection("integrity".into());
        check(ui.get_asking() && ui.get_question().warning.contains("programa malicioso") && on(ui) == 4, "avisa antes de tocar el aislamiento del núcleo");
    }), |_| false);
    step("", 5000, Box::new(|ui| { ui.invoke_answer(false); check(on(ui) == 4, "decir que no lo deja como está"); ui.invoke_switch_protection("integrity".into()); ui.invoke_answer(true) }), |ui| !ui.get_protecting() && ui.get_asking());
    step("", 5000, Box::new(|ui| { check(on(ui) == 5 && ui.get_question().title.starts_with("Reinicia"), "pide reiniciar"); ui.invoke_answer(true); ui.invoke_switch_protection("integrity".into()) }), |ui| !ui.get_protecting() && ui.get_asking());
    step("", 300, Box::new(|ui| { check(on(ui) == 4, "se puede deshacer"); ui.invoke_answer(true) }), |_| false);
    steps
}

fn play(ui: &MainWindow, dir: PathBuf, steps: VecDeque<Step>) -> Result<(), slint::PlatformError> {
    let steps = Rc::new(RefCell::new(steps));
    let (timer, weak) = (Timer::default(), ui.as_weak());
    let mut current: Option<(&'static str, Instant, Option<Until>)> = None;
    timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        let ui = weak.unwrap();
        if let Some((name, due, until)) = &current {
            if Instant::now() < *due && !until.as_ref().is_some_and(|u| u(&ui)) {
                return;
            }
            if !name.is_empty() {
                save(&ui, dir.join(format!("{name}.png")));
            }
        }
        match steps.borrow_mut().pop_front() {
            Some((name, wait, f, until)) => {
                f(&ui);
                current = Some((name, Instant::now() + Duration::from_millis(wait), until));
            }
            None => {
                let _ = slint::quit_event_loop();
            }
        }
    });
    slint::run_event_loop()
}

/// Vuelve a crear `ui/brisa.ico` a partir de `ui/brisa.svg`.
pub fn icon() {
    let svg = fs::read_to_string("ui/brisa.svg").unwrap();
    let images: Vec<(u32, Vec<u8>)> = [256u32, 64, 48, 32, 24, 16].map(|n| {
        let sized = svg.replacen("<svg ", &format!("<svg width=\"{n}\" height=\"{n}\" "), 1);
        let image = slint::Image::load_from_svg_data(sized.as_bytes()).unwrap();
        let p = image.to_rgba8().expect("el SVG se puede dibujar");
        assert_eq!(p.width(), n);
        (n, crate::art::png(&p))
    }).into();
    let mut out: Vec<u8> = [0u16, 1, images.len() as u16].iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut at = 6 + 16 * images.len() as u32;
    for (n, png) in &images {
        out.extend([*n as u8, *n as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((png.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        at += png.len() as u32;
    }
    images.iter().for_each(|(_, png)| out.extend(png));
    fs::write("ui/brisa.ico", out).unwrap();
}
