#![windows_subsystem = "windows"]

mod app;
mod clean;
mod launch;
#[cfg(feature = "shots")]
mod shots;
mod sys;
mod text;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    #[cfg(feature = "shots")]
    return if std::env::args().nth(1).as_deref() == Some("icon") { shots::icon(); Ok(()) } else { shots::run() };
    #[cfg(not(feature = "shots"))]
    {
        let ui = app::build(sys::folders().local.join("Brisa-rs"))?;
        ui.show()?;
        // La ventana ya existe: ahora se puede pintar su barra de título.
        app::paint_frame(&ui);
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
            if let Some(ui) = weak.upgrade() {
                app::paint_frame(&ui);
            }
        });
        slint::run_event_loop()
    }
}
