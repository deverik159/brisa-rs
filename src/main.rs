#![windows_subsystem = "windows"]

mod app;
mod art;
mod catalog;
mod clean;
mod desktop;
mod drivers;
mod holders;
mod launch;
mod leftovers;
mod look;
mod originals;
mod perf;
mod privacy;
mod programs;
#[cfg(feature = "shots")]
mod shots;
mod startup;
mod store;
mod sys;
mod text;
mod traces;
mod updates;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    // Brisa se llama a sí misma, con permiso de administrador, para mandar restos a la papelera.
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, list] = args.as_slice()
        && flag == leftovers::HELPER
    {
        leftovers::helper(list);
        return Ok(());
    }
    // Y para apagar o encender algo que se abre con Windows para todos los usuarios.
    if let [_, flag, on, id] = args.as_slice()
        && flag == startup::HELPER
    {
        // Quien lo pidió comprueba después cómo quedó.
        let _ = startup::helper(on, id);
        return Ok(());
    }
    // Y para los ajustes de privacidad de todo el equipo.
    if let [_, flag, what] = args.as_slice()
        && flag == privacy::HELPER
    {
        std::process::exit(i32::from(!privacy::helper(what)));
    }
    // Y para instalar los drivers elegidos.
    if let [_, flag, ids, folder] = args.as_slice()
        && flag == drivers::HELPER
    {
        std::process::exit(drivers::helper(ids, folder));
    }
    #[cfg(feature = "shots")]
    return if std::env::args().nth(1).as_deref() == Some("icon") { shots::icon(); Ok(()) } else { shots::run() };
    #[cfg(not(feature = "shots"))]
    {
        let ui = app::build(sys::folders().local.join("Brisa-rs"))?;
        ui.show()?;
        // La ventana ya existe: ahora se puede pintar su barra de título.
        app::paint_frame(&ui);
        app::check_launch();
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
            if let Some(ui) = weak.upgrade() {
                app::paint_frame(&ui);
            }
        });
        slint::run_event_loop()
    }
}
