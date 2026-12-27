//! Recorre las pantallas con la ventana fuera de la vista, comprueba lo que muestran y guarda capturas.
//! No abre programas ni borra nada: usa una carpeta de ajustes propia y nunca confirma la limpieza.

use crate::{MainWindow, app, clean};
use slint::{ComponentHandle, LogicalSize, Model, PhysicalPosition, Timer, TimerMode};
use std::{cell::RefCell, collections::VecDeque, fs, path::PathBuf, rc::Rc, time::{Duration, Instant}};

type Step = (&'static str, u64, Box<dyn Fn(&MainWindow)>);

fn tiles(ui: &MainWindow) -> usize {
    ui.get_sections().iter().map(|s| s.tiles.row_count()).sum()
}

fn check(ok: bool, what: &str) {
    println!("{} {what}", if ok { "OK   " } else { "FALLA" });
}

fn save(ui: &MainWindow, to: PathBuf) {
    let shot = ui.window().take_snapshot().expect("captura");
    let mut e = png::Encoder::new(fs::File::create(to).unwrap(), shot.width(), shot.height());
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(shot.as_bytes()).unwrap();
}

pub fn run() -> Result<(), slint::PlatformError> {
    let dir = PathBuf::from(std::env::args().nth(1).expect("carpeta de capturas"));
    let home = dir.join("ajustes");
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("settings.txt"), "dark=true\nlang=es").unwrap();
    let start = Instant::now();
    let ui = app::build(home.clone())?;
    ui.window().set_position(PhysicalPosition::new(-6000, 0));
    ui.show()?;
    println!("      ventana en {} ms", start.elapsed().as_millis());

    let h = home.clone();
    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut add = |name, wait, f: Box<dyn Fn(&MainWindow)>| steps.push_back((name, wait, f));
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
    add("", 6000, Box::new(|ui| ui.invoke_go(2)));
    add("limpieza", 900, Box::new(|ui| check(!ui.get_busy() && ui.get_found() != "" && ui.get_can_clean(), "analiza sin borrar")));
    add("confirmar", 400, Box::new(|ui| { ui.invoke_ask_clean(); check(ui.get_confirming(), "pide confirmación") }));
    add("claro-limpieza", 500, Box::new(|ui| {
        ui.set_confirming(false);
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
    let trash = dir.join("basura");
    fs::create_dir_all(trash.join("sub")).unwrap();
    fs::write(trash.join("sub").join("a.tmp"), vec![0; 3 << 20]).unwrap();
    fs::write(trash.join("en-uso.tmp"), b"x").unwrap();
    let held = Rc::new(RefCell::new(Some({
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).share_mode(0).open(trash.join("en-uso.tmp")).unwrap()
    })));
    let t = trash.clone();
    add("", 1200, Box::new(move |ui| {
        ui.invoke_switch_language();
        app::use_rules(vec![clean::sample(t.clone())]);
        ui.invoke_go(2);
        ui.invoke_scan();
    }));
    let t = trash.clone();
    add("", 300, Box::new(move |ui| {
        check(ui.get_found() == "3 MB" && t.join("sub").join("a.tmp").exists(), "mide los archivos de prueba");
        ui.invoke_ask_clean();
        ui.set_confirming(false);
        ui.invoke_scan();
    }));
    let t = trash.clone();
    add("", 1500, Box::new(move |ui| {
        check(t.join("sub").join("a.tmp").exists(), "cancelar no borra nada");
        ui.invoke_clean();
    }));
    add("limpio", 300, Box::new(move |ui| {
        check(!trash.join("sub").exists() && trash.join("en-uso.tmp").exists(), "borra lo marcado y respeta lo que está en uso");
        check(ui.get_clean_note() == "Liberaste 3 MB. 1 archivo en uso sin tocar.", &format!("cuenta lo que hizo: {}", ui.get_clean_note()));
        held.borrow_mut().take();
        let _ = fs::remove_dir_all(&trash);
    }));

    let steps = Rc::new(RefCell::new(steps));
    let (timer, weak) = (Timer::default(), ui.as_weak());
    let mut current: Option<(&'static str, Instant)> = None;
    timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        let ui = weak.unwrap();
        if let Some((name, due)) = current {
            if Instant::now() < due {
                return;
            }
            if !name.is_empty() {
                save(&ui, dir.join(format!("{name}.png")));
            }
        }
        match steps.borrow_mut().pop_front() {
            Some((name, wait, f)) => {
                f(&ui);
                current = Some((name, Instant::now() + Duration::from_millis(wait)));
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
        let mut png = Vec::new();
        let mut e = png::Encoder::new(&mut png, n, n);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(p.as_bytes()).unwrap();
        (n, png)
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
