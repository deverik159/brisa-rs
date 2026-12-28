//! La página de rendimiento. Lee una vez por segundo y solo mientras está a la vista.

use super::*;
use crate::{
    Gauge, Heat,
    perf::{Reader, Sample},
};
use std::collections::VecDeque;

/// Un minuto.
const SPAN: usize = 60;

#[derive(Default)]
pub struct Perf {
    last: Option<Sample>,
    cpu: VecDeque<f32>,
    gpu: VecDeque<f32>,
    /// Ya hay un hilo leyendo.
    awake: bool,
}

/// La línea de la gráfica, en un cuadro de 60 × 100 que empieza por la derecha.
fn line(values: &VecDeque<f32>) -> String {
    let first = SPAN + 1 - values.len().min(SPAN + 1);
    let mut path = String::new();
    for (i, v) in values.iter().enumerate() {
        path += &format!("{}{} {:.1} ", if i == 0 { "M" } else { "L" }, first + i, 98.0 - v * 96.0);
    }
    path
}

/// La misma línea, al tamaño que tenga la gráfica en la ventana.
pub fn stretch(line: &str, width: f32, height: f32) -> String {
    let mut out = String::new();
    let mut parts = line.split_whitespace();
    while let (Some(x), Some(y)) = (parts.next(), parts.next()) {
        let (step, x) = x.split_at(1);
        let n = |v: &str| v.parse::<f32>().unwrap_or_default();
        out += &format!("{step}{:.1} {:.1} ", n(x) * width / SPAN as f32, n(y) * height / 100.0);
    }
    out
}

impl State {
    pub fn show_perf(&self) {
        let (ui, l) = (self.ui(), self.lang);
        let Some(s) = &self.perf.last else { return };
        let sign = l.pick(" %", "%");
        let percent = |v: f32| format!("{:.0}{sign}", v * 100.0);
        let mut gauges = vec![Gauge { name: l.pick("Procesador", "Processor").into(), value: percent(s.cpu).into(), about: s.cpu_name.as_str().into(), level: s.cpu }];
        let share = |m: (u64, u64)| if m.1 == 0 { 0.0 } else { m.0 as f32 / m.1 as f32 };
        let of = |m: (u64, u64)| format!("{} {} {}", l.size(m.0), l.pick("de", "of"), l.size(m.1));
        gauges.push(Gauge { name: l.pick("Memoria", "Memory").into(), value: percent(share(s.memory)).into(), about: of(s.memory).into(), level: share(s.memory) });
        let mut heats = Vec::new();
        if let Some(g) = &s.gpu {
            if let Some(u) = g.used {
                let about = g.memory.map_or(g.name.clone(), of);
                gauges.push(Gauge { name: l.pick("Gráfica", "Graphics").into(), value: format!("{u}{sign}").into(), about: about.into(), level: u as f32 / 100.0 });
            }
            if let Some(c) = g.celsius {
                let mut about = Vec::new();
                about.extend(g.fan.map(|f| format!("{} {f}{sign}", l.pick("Ventilador", "Fan"))));
                about.extend(g.watts.map(|w| format!("{w} W")));
                heats.push(Heat { name: g.name.as_str().into(), value: format!("{c} °C").into(), about: about.join("  ·  ").into(), hot: c >= 85 });
            }
        }
        for d in &s.drives {
            let busy = d.busy.map(|b| format!("{} {b}{sign}", l.pick("Trabajando", "Working"))).unwrap_or_default();
            heats.push(Heat {
                name: if d.letters.is_empty() { d.name.as_str().into() } else { format!("{}  ·  {}", d.letters, d.name).into() },
                value: d.celsius.map_or(l.pick("Sin dato", "No data").into(), |c| format!("{c} °C")).into(),
                about: busy.into(),
                hot: d.celsius.is_some_and(|c| c >= d.warn),
            });
        }
        put!(ui, get_gauges, set_gauges, gauges);
        put!(ui, get_heats, set_heats, heats);
        ui.set_cpu_line(line(&self.perf.cpu).into());
        ui.set_gpu_line(line(&self.perf.gpu).into());
    }
}

pub fn start(state: &Shared) {
    let mut s = state.borrow_mut();
    if std::mem::replace(&mut s.perf.awake, true) {
        return;
    }
    s.perf.cpu.clear();
    s.perf.gpu.clear();
    let weak = s.ui.clone();
    thread::spawn(move || {
        let mut reader = Reader::new();
        let on = Arc::new(AtomicBool::new(true));
        thread::sleep(std::time::Duration::from_millis(400));
        while on.load(Ordering::Relaxed) {
            let (sample, on) = (reader.read(), on.clone());
            let sent = weak.upgrade_in_event_loop(move |ui| with_state(|state| {
                let mut s = state.borrow_mut();
                // Fuera de la página no se lee nada: Brisa no gasta por mirar cuánto se gasta.
                if ui.get_page() != 10 {
                    s.perf.awake = false;
                    on.store(false, Ordering::Relaxed);
                    return;
                }
                let gpu = sample.gpu.as_ref().and_then(|g| g.used);
                let p = &mut s.perf;
                for (list, v) in [(&mut p.cpu, Some(sample.cpu)), (&mut p.gpu, gpu.map(|u| u as f32 / 100.0))] {
                    list.extend(v);
                    while list.len() > SPAN + 1 {
                        list.pop_front();
                    }
                }
                p.last = Some(sample);
                if !ui.window().is_minimized() {
                    s.show_perf();
                }
            }));
            if sent.is_err() {
                return;
            }
            thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_the_last_minute() {
        assert_eq!(line(&VecDeque::new()), "");
        assert_eq!(line(&[0.0, 1.0].into()), "M59 98.0 L60 2.0 ");
        assert_eq!(stretch("M0 50.0 L60 100.0 ", 600.0, 50.0), "M0.0 25.0 L600.0 50.0 ");
        assert_eq!(stretch("", 600.0, 50.0), "");
        assert!(line(&vec![0.5; SPAN + 1].into()).starts_with("M0 50.0 "));
    }
}
