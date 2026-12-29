//! Los drivers, en la página de actualizaciones.

use super::*;
use crate::{
    DriverRow, Fresh,
    drivers::{self, Device, Offer, Outcome},
};
use windows::core::Error;

const DRIVERS: ((&str, &str), (&str, &str)) = (("driver", "driver"), ("drivers", "drivers"));

#[derive(Default)]
pub struct Drivers {
    devices: Vec<Device>,
    read: bool,
    offers: Vec<Offer>,
    checked: bool,
    trouble: Option<Error>,
    /// Los que se están instalando.
    now: Vec<String>,
}

fn day(l: Lang, date: Option<(i64, u32, u32)>) -> String {
    date.map_or(String::new(), |(y, m, d)| if l == Lang::Es { format!("{d:02}/{m:02}/{y}") } else { format!("{y}-{m:02}-{d:02}") })
}
fn joined(parts: &[&str]) -> SharedString {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("  ·  ").into()
}

impl State {
    pub fn show_drivers(&self) {
        let (ui, l, d) = (self.ui(), self.lang, &self.drivers);
        put!(ui, get_driver_offers, set_driver_offers, d.offers.iter().map(|o| Fresh {
            id: o.id.as_str().into(),
            name: o.name.as_str().into(),
            about: joined(&[&o.maker, &day(l, o.date)]),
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
                page: drivers::page(x).is_some(),
            }
        }).collect());
        ui.set_drivers_note(if ui.get_seeking() {
            l.pick("Preguntando a Windows Update. Puede tardar un minuto…", "Asking Windows Update. It can take a minute…").into()
        } else if !d.now.is_empty() {
            l.pick("Windows está descargando e instalando. La pantalla puede parpadear; no apagues el equipo.", "Windows is downloading and installing. The screen may flicker; don't turn off your PC.").into()
        } else if let Some(e) = &d.trouble {
            format!("{} {}", l.pick("Windows Update no respondió.", "Windows Update didn't answer."), e.message()).into()
        } else if !d.checked {
            l.pick("Pulsa «Buscar» y Windows Update dirá si hay drivers más nuevos para tu equipo.", "Press “Check” and Windows Update will say whether there are newer drivers for your PC.").into()
        } else if d.offers.is_empty() {
            l.pick("Windows Update no tiene drivers más nuevos para tu equipo.", "Windows Update has no newer drivers for your PC.").into()
        } else {
            format!("{}.", l.count(d.offers.len() as u64, ("driver más nuevo", "newer driver"), ("drivers más nuevos", "newer drivers"))).into()
        });
    }
}

pub fn tab(state: &Shared, tab: i32) {
    let read = {
        let mut s = state.borrow_mut();
        s.ui().set_update_tab(tab);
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
    s.drivers.trouble = None;
    s.show_drivers();
    let weak = s.ui.clone();
    thread::spawn(move || {
        let found = drivers::check();
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_seeking(false);
            let mut s = state.borrow_mut();
            s.drivers.checked = true;
            match found {
                Ok(l) => s.drivers.offers = l,
                Err(e) => s.drivers.trouble = Some(e),
            }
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
    let q = Question {
        title: format!("{} {}?", l.pick("¿Instalar", "Install"), if let [one] = chosen.as_slice() { one.name.clone() } else { l.count(chosen.len() as u64, DRIVERS.0, DRIVERS.1) }).into(),
        text: l.pick("Los descarga e instala Windows Update. Si algo deja de ir bien, en Administrador de dispositivos puedes elegir «Revertir al controlador anterior».", "Windows Update downloads and installs them. If something stops working well, choose “Roll Back Driver” in Device Manager.").into(),
        warning: l.pick("Guarda tu trabajo: la pantalla, el sonido o la red pueden cortarse un momento, y quizá haya que reiniciar.", "Save your work: the screen, sound or network may cut out for a moment, and you may need to restart.").into(),
        ok: l.pick("Instalar", "Install").into(),
        cancel: l.pick("Cancelar", "Cancel").into(),
    };
    s.ask(q, items, Ask::Drivers(chosen.into_iter().map(|o| o.id).collect()));
}

pub fn install(state: &Shared, ids: Vec<String>) {
    let mut s = state.borrow_mut();
    let ui = s.ui();
    ui.set_fitting(true);
    s.drivers.now = ids.clone();
    s.show_drivers();
    let weak = s.ui.clone();
    thread::spawn(move || {
        let done = drivers::install(&ids);
        let _ = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
            ui.set_fitting(false);
            {
                let mut s = state.borrow_mut();
                s.drivers.now.clear();
                s.show_drivers();
                let l = s.lang;
                let reboot = l.pick("Reinicia el equipo para terminar.", "Restart your PC to finish.");
                match done {
                    Ok(Outcome { all: true, reboot: again }) => s.tell(l.pick("Drivers instalados", "Drivers installed").into(), if again { reboot } else { l.pick("Todo salió bien.", "Everything went well.") }.into(), vec![]),
                    Ok(Outcome { reboot: again, .. }) => {
                        let text = l.pick("Windows no pudo con todos. Los que faltan siguen en la lista.", "Windows couldn't install all of them. The rest are still on the list.");
                        s.tell(l.pick("Faltó alguno", "Some are missing").into(), if again { format!("{text} {reboot}") } else { text.into() }, vec![]);
                    }
                    // La persona dijo que no al permiso.
                    Err(e) if e.code() == sys::CANCELLED => return,
                    Err(e) => s.tell(l.pick("No se pudo instalar", "Couldn't install").into(), e.message(), vec![]),
                }
            }
            read_devices(state);
            check(state);
        }));
    });
}

/// La página del fabricante, en el navegador.
pub fn page(state: &Shared, i: i32) {
    let s = state.borrow();
    if let Some(url) = usize::try_from(i).ok().and_then(|i| s.drivers.devices.get(i)).and_then(drivers::page) {
        let _ = sys::shell_open(url, None, windows::core::PCWSTR::null());
    }
}
