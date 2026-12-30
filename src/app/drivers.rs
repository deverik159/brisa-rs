//! Los drivers, en la página de actualizaciones.

use super::*;
use crate::{
    DriverRow, Fresh,
    catalog,
    drivers::{self, Device, Offer, Outcome},
    store::Trouble,
};
use windows::core::Error;

const REFUSED: &str = "refused-drivers.txt";
const DRIVERS: ((&str, &str), (&str, &str)) = (("driver", "driver"), ("drivers", "drivers"));

#[derive(Default)]
pub struct Drivers {
    devices: Vec<Device>,
    read: bool,
    offers: Vec<Offer>,
    checked: bool,
    trouble: Option<Error>,
    /// El Catálogo falló para algún aparato.
    partial: bool,
    /// Los que se están instalando.
    now: Vec<String>,
    /// Lo que lleva la descarga, y su total.
    got: Option<(u64, u64)>,
    /// Los de la última vez que Windows rechazó alguno: los que sigan saliendo son esos.
    tried: Vec<String>,
    /// Los que Windows ya rechazó una vez; no se vuelven a ofrecer.
    refused: Vec<String>,
    stop: Arc<AtomicBool>,
}

fn day(l: Lang, date: Option<(i64, u32, u32)>) -> String {
    date.map_or(String::new(), |(y, m, d)| if l == Lang::Es { format!("{d:02}/{m:02}/{y}") } else { format!("{y}-{m:02}-{d:02}") })
}
fn joined(parts: &[&str]) -> SharedString {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("  ·  ").into()
}

impl State {
    /// Lo que salió de la última búsqueda, en una o varias frases.
    fn result(&self) -> String {
        let (l, d) = (self.lang, &self.drivers);
        let mut say: Vec<String> = Vec::new();
        if !d.offers.is_empty() {
            say.push(format!("{}.", l.count(d.offers.len() as u64, ("driver más nuevo", "newer driver"), ("drivers más nuevos", "newer drivers"))));
        }
        if let Some(e) = &d.trouble {
            say.push(format!("{} {}", l.pick("Windows Update no respondió.", "Windows Update didn't answer."), e.message()));
        } else if drivers::blocked() {
            say.push(l.pick("Este equipo tiene bloqueados los drivers de Windows Update.", "This PC blocks drivers from Windows Update.").into());
        } else if d.offers.is_empty() && !d.partial {
            say.push(l.pick("Microsoft no tiene drivers más nuevos para tu equipo.", "Microsoft has no newer drivers for your PC.").into());
        }
        if d.partial {
            say.push(l.pick("El Catálogo de Microsoft no contestó para todos los aparatos: prueba más tarde.", "Microsoft's Catalog didn't answer for every device: try again later.").into());
        }
        say.join(" ")
    }
    pub fn show_drivers(&self) {
        let (ui, l, d) = (self.ui(), self.lang, &self.drivers);
        put!(ui, get_driver_offers, set_driver_offers, d.offers.iter().map(|o| Fresh {
            id: o.id.as_str().into(),
            name: o.name.as_str().into(),
            about: joined(&[&o.maker, &day(l, o.date), &o.size.map_or(String::new(), |n| l.size(n))]),
            initial: o.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into(),
            working: d.now.contains(&o.id),
            ..Default::default()
        }).collect());
        put!(ui, get_parts, set_parts, d.devices.iter().map(|x| {
            let trouble = match x.problem {
                0 => String::new(),
                22 => l.pick("Está desactivado", "It's disabled").into(),
                28 => l.pick("No tiene driver", "It has no driver").into(),
                n => format!("{} {n}", l.pick("Windows marca un problema: código", "Windows reports a problem: code")),
            };
            DriverRow {
                name: x.name.as_str().into(),
                about: joined(&[&trouble, &x.maker, &x.version, &day(l, x.date)]),
                warn: x.problem != 0,
                page: drivers::page(x).map_or(String::new(), |p| format!("{} {}", l.pick("Ver en", "See at"), p.0)).into(),
            }
        }).collect());
        ui.set_drivers_note(if ui.get_seeking() {
            l.pick("Preguntando a Microsoft por cada aparato. Puede tardar un minuto…", "Asking Microsoft about each device. It can take a minute…").into()
        } else if let Some((got, all)) = d.got {
            format!("{} {} {} {}…", l.pick("Descargando de Microsoft:", "Downloading from Microsoft:"), l.size(got), l.pick("de", "of"), l.size(all)).into()
        } else if !d.now.is_empty() {
            l.pick("Windows está instalando. La pantalla puede parpadear; no apagues el equipo.", "Windows is installing. The screen may flicker; don't turn off your PC.").into()
        } else if !d.checked {
            l.pick("Pulsa «Buscar» y Brisa preguntará a Microsoft por cada aparato. Solo le llega su modelo.", "Press “Check” and Brisa will ask Microsoft about each device. Only its model is sent.").into()
        } else {
            self.result().into()
        });
    }
}

pub fn tab(state: &Shared, tab: i32) {
    let read = {
        let mut s = state.borrow_mut();
        s.ui().set_update_tab(tab);
        if tab == 1 && !s.drivers.read {
            s.drivers.refused = s.lines(REFUSED);
        }
        s.show_drivers();
        tab != 1 || std::mem::replace(&mut s.drivers.read, true)
    };
    if !read {
        read_devices(state);
    }
}

fn read_devices(state: &Shared) {
    let weak = state.borrow().ui.clone();
    thread::spawn(move || {
        let list = drivers::devices();
        let _ = weak.upgrade_in_event_loop(move |_| with_state(|state| {
            let mut s = state.borrow_mut();
            s.drivers.devices = list;
            s.show_drivers();
        }));
    });
}

pub fn check(state: &Shared) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    if ui.get_seeking() || ui.get_fitting() {
        return;
    }
    ui.set_seeking(true);
    let _ = fs::remove_dir_all(folder(&s.home));
    s.drivers.trouble = None;
    s.show_drivers();
    let weak = s.ui.clone();
    thread::spawn(move || {
        let found = drivers::check();
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_seeking(false);
            let mut s = state.borrow_mut();
            s.drivers.checked = true;
            s.drivers.offers = found.offers;
            let tried = std::mem::take(&mut s.drivers.tried);
            let kept: Vec<String> = s.drivers.offers.iter().map(|o| o.id.clone()).filter(|id| tried.contains(id)).collect();
            if !kept.is_empty() {
                s.drivers.refused.extend(kept);
                s.save(REFUSED, s.drivers.refused.clone());
            }
            let refused = s.drivers.refused.clone();
            s.drivers.offers.retain(|o| !refused.contains(&o.id));
            s.drivers.trouble = found.windows;
            s.drivers.partial = found.catalog.is_some();
            s.show_drivers();
        }));
    });
}

/// Con un identificador vacío, todos.
pub fn ask(state: &Shared, id: &str) {
    let mut s = state.borrow_mut();
    let (l, ui) = (s.lang, s.ui());
    let chosen: Vec<Offer> = s.drivers.offers.iter().filter(|o| id.is_empty() || o.id == id).cloned().collect();
    if chosen.is_empty() || ui.get_seeking() || ui.get_fitting() {
        return;
    }
    let mut items: Vec<SharedString> = chosen.iter().take(6).map(|o| o.title.as_str().into()).collect();
    if chosen.len() > 6 {
        items.push(format!("{} {}", l.pick("y otros", "and more:"), chosen.len() - 6).into());
    }
    let size: u64 = chosen.iter().filter_map(|o| o.size).sum();
    let mut text = l.pick("Vienen de Microsoft. Windows crea antes un punto de restauración, comprueba cada firma y te pedirá permiso.", "They come from Microsoft. Windows first creates a restore point, checks each signature and asks for permission.").to_string();
    if size > 0 {
        text += &format!(" {} {}.", l.pick("Se descargan", "The download is"), l.size(size));
    }
    let q = Question {
        title: format!("{} {}?", l.pick("¿Instalar", "Install"), if let [one] = chosen.as_slice() { one.name.clone() } else { l.count(chosen.len() as u64, DRIVERS.0, DRIVERS.1) }).into(),
        text: text.into(),
        warning: l.pick("Guarda tu trabajo: la pantalla, el sonido o la red pueden cortarse un momento, y quizá haya que reiniciar.", "Save your work: the screen, sound or network may cut out for a moment, and you may need to restart.").into(),
        ok: l.pick("Instalar", "Install").into(),
        cancel: l.pick("Cancelar", "Cancel").into(),
    };
    s.ask(q, items, Ask::Drivers(chosen.into_iter().map(|o| o.id).collect(), true));
}

pub fn stop(state: &Shared) {
    state.borrow().drivers.stop.store(true, Ordering::Relaxed);
}

fn folder(home: &std::path::Path) -> PathBuf {
    home.join("drivers")
}
/// Borra lo descargado que ya no se va a instalar.
pub fn forget(state: &Shared) {
    let _ = fs::remove_dir_all(folder(&state.borrow().home));
}

pub fn install(state: &Shared, ids: Vec<String>, point: bool) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    let chosen: Vec<Offer> = s.drivers.offers.iter().filter(|o| ids.contains(&o.id)).cloned().collect();
    ui.set_fitting(true);
    s.drivers.now = ids;
    s.drivers.stop = Default::default();
    s.show_drivers();
    let (weak, folder, stop) = (s.ui.clone(), folder(&s.home), s.drivers.stop.clone());
    thread::spawn(move || {
        let show = |got: Option<(u64, u64)>| {
            let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
                ui.set_fetching(got.is_some());
                let mut s = state.borrow_mut();
                s.drivers.got = got;
                s.show_drivers();
            }));
        };
        let missing = fetch(&chosen, &folder, &stop, &show);
        show(None);
        let halted = stop.load(Ordering::Relaxed);
        let ready: Vec<Offer> = chosen.into_iter().filter(|o| !missing.iter().any(|m| m.0 == o.id)).collect();
        let done = if halted || ready.is_empty() { Ok(Outcome::default()) } else { drivers::install(&ready, &folder, point) };
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_fitting(false);
            {
                let mut s = state.borrow_mut();
                s.drivers.now.clear();
                s.show_drivers();
                let l = s.lang;
                if done.as_ref().is_ok_and(|o| o.unsafe_stop) {
                    // Lo descargado se queda por si dice que sí.
                    let q = Question {
                        title: l.pick("No hay punto de restauración", "There's no restore point").into(),
                        text: l.pick("Windows no pudo crearlo; quizá la Protección del sistema esté apagada. No se instaló nada. Sin él, si algo va mal solo podrás volver al driver anterior a mano.", "Windows couldn't create it; System Protection may be off. Nothing was installed. Without it, if something goes wrong you can only roll the driver back by hand.").into(),
                        ok: l.pick("Instalar sin él", "Install without it").into(),
                        cancel: l.pick("No instalar", "Don't install").into(),
                        ..Default::default()
                    };
                    return s.ask(q, vec![], Ask::Drivers(ready.into_iter().map(|o| o.id).collect(), false));
                }
                report(&mut s, done, &ready, &missing, halted);
            }
            read_devices(state);
            check(state);
        }));
    });
}

/// Descarga los del Catálogo. Devuelve los que no llegaron, con el motivo.
fn fetch(chosen: &[Offer], folder: &std::path::Path, stop: &AtomicBool, show: &dyn Fn(Option<(u64, u64)>)) -> Vec<(String, String, Trouble)> {
    let packs: Vec<&Offer> = chosen.iter().filter(|o| o.size.is_some()).collect();
    let all: u64 = packs.iter().filter_map(|o| o.size).sum();
    if packs.is_empty() {
        return Vec::new();
    }
    let mut last = std::time::Instant::now();
    let (mut before, mut missing) = (0, Vec::new());
    show(Some((0, all)));
    let _ = fs::create_dir_all(folder);
    for o in packs {
        let mut step = |n: u64| {
            if last.elapsed().as_millis() > 300 {
                last = std::time::Instant::now();
                show(Some(((before + n).min(all), all)));
            }
            !stop.load(Ordering::Relaxed)
        };
        let to = drivers::package(folder, &o.id);
        // Las pruebas no descargan nada.
        let got = if crate::originals::sandbox::prefix().is_some() {
            Ok((1..40).all(|i| { thread::sleep(std::time::Duration::from_millis(50)); step(i << 25) }))
        } else if to.exists() {
            // Ya estaba de antes de preguntar por el punto de restauración; al instalar se vuelve a comprobar.
            Ok(true)
        } else {
            catalog::download(&o.id, &to, |n, _| step(n))
        };
        match got {
            Ok(true) => before += o.size.unwrap_or(0),
            Ok(false) => return missing,
            Err(e) => missing.push((o.id.clone(), o.name.clone(), e)),
        }
    }
    missing
}

fn report(s: &mut State, done: windows::core::Result<Outcome>, ready: &[Offer], missing: &[(String, String, Trouble)], halted: bool) {
    let l = s.lang;
    if halted {
        return s.tell(l.pick("Descarga detenida", "Download stopped").into(), l.pick("No se instaló nada.", "Nothing was installed.").into(), vec![]);
    }
    let items = missing.iter().map(|(_, name, t)| format!("{name}: {}", shop::explain(l, t)).into()).collect();
    match done {
        // La persona dijo que no al permiso.
        Err(e) if e.code() == sys::CANCELLED => {}
        Err(e) => s.tell(l.pick("No se pudo instalar", "Couldn't install").into(), e.message(), items),
        Ok(o) => {
            let mut say = Vec::new();
            if o.failed {
                say.push(l.pick("Windows no pudo con todos. Los que faltan siguen en la lista.", "Windows couldn't install all of them. The rest are still on the list."));
            } else if o.kept {
                s.drivers.tried = ready.iter().map(|o| o.id.clone()).collect();
                say.push(l.pick("Windows prefirió quedarse con alguno de los que ya tenías.", "Windows preferred to keep some of the ones you already had."));
            }
            if !missing.is_empty() {
                say.push(l.pick("Algunos no se pudieron descargar:", "Some couldn't be downloaded:"));
            }
            if o.reboot {
                say.insert(0, l.pick("Reinicia el equipo para terminar.", "Restart your PC to finish."));
            }
            if say.is_empty() {
                say.push(l.pick("Todo salió bien.", "Everything went well."));
            }
            let title = if o.failed || !missing.is_empty() { l.pick("Faltó alguno", "Some are missing") } else if o.kept { l.pick("Listo", "Done") } else { l.pick("Drivers instalados", "Drivers installed") };
            s.tell(title.into(), say.join(" "), items);
        }
    }
}

/// La página del fabricante, en el navegador.
pub fn page(state: &Shared, i: i32) {
    let s = state.borrow();
    if let Some(url) = usize::try_from(i).ok().and_then(|i| s.drivers.devices.get(i)).and_then(drivers::page).map(|p| p.1) {
        let _ = sys::shell_open(url, None, windows::core::PCWSTR::null());
    }
}
