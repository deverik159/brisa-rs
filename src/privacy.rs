//! Ajustes de privacidad de Windows. Cada uno se aplica entero o no se aplica, y se puede deshacer.

use crate::{
    originals::{self, Hive, Originals, Spot, hex, spot, unhex},
    startup, sys,
};
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, E_INVALIDARG, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, VARIANT_BOOL},
        System::Services::*,
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

type Two = (&'static str, &'static str);

pub enum Action {
    Registry(Spot, u32),
    Service(&'static str),
    Task(&'static str),
}

pub struct Setting {
    pub id: &'static str,
    pub title: Two,
    pub about: Two,
    /// Cambia todo el equipo, no solo esta cuenta.
    pub shared: bool,
    pub actions: Vec<Action>,
}

/// Lo que se apunta cuando Windows no deja leer un estado sin ser administrador.
const UNKNOWN: &str = "unknown";

fn start_type(name: &str) -> Spot {
    spot(Hive::Machine, format!(r"SYSTEM\CurrentControlSet\Services\{name}"), "Start")
}

impl Action {
    pub fn key(&self) -> String {
        match self {
            Action::Registry(s, _) => format!("privacy|{}|{}|{}", if s.hive == Hive::User { "cu" } else { "lm" }, s.path, s.name),
            Action::Service(n) => format!("privacy|service|{n}"),
            Action::Task(n) => format!("privacy|task|{n}"),
        }
    }
    fn exists(&self) -> bool {
        match self {
            Action::Registry(..) => true,
            // Las pruebas no tocan servicios ni tareas.
            _ if originals::sandbox::prefix().is_some() => false,
            Action::Service(n) => start_type(n).number().is_ok_and(|v| v.is_some()),
            Action::Task(n) => !startup::find_task(n).is_err_and(|e| [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].iter().any(|c| c.to_hresult() == e.code())),
        }
    }
    /// `None` si Windows no deja leerlo sin permisos.
    fn applied(&self) -> Option<bool> {
        match self {
            Action::Registry(s, v) => s.number().ok().map(|n| n == Some(*v)),
            Action::Service(n) => start_type(n).number().ok().map(|n| n == Some(SERVICE_DISABLED.0)),
            Action::Task(n) => unsafe { startup::find_task(n).and_then(|t| t.Enabled()) }.ok().map(|on| !on.as_bool()),
        }
    }
    fn capture(&self) -> Result<String> {
        match self {
            Action::Registry(s, _) => s.capture(),
            Action::Service(n) => {
                let delayed = Spot { name: "DelayedAutostart".into(), ..start_type(n) };
                Ok(format!("{}{}", start_type(n).number()?.unwrap_or(SERVICE_DEMAND_START.0), if delayed.number()? == Some(1) { "d" } else { "" }))
            }
            Action::Task(_) => Ok(match self.applied() { Some(true) => "off", Some(false) => "on", None => UNKNOWN }.into()),
        }
    }
    fn apply(&self) -> Result<()> {
        match self {
            Action::Registry(s, v) => s.set_number(*v),
            Action::Service(n) => service(n, |s| unsafe {
                configure(s, SERVICE_DISABLED, false)?;
                // Si no se detiene ahora, ya no arrancará en el próximo inicio.
                let _ = ControlService(s, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default());
                Ok(())
            }),
            Action::Task(n) => unsafe { startup::find_task(n)?.SetEnabled(VARIANT_BOOL::from(false)) },
        }
    }
    /// Sin valor guardado, vuelve a como viene Windows de fábrica.
    fn restore(&self, saved: Option<&str>) -> Result<()> {
        match self {
            Action::Registry(s, _) => s.restore(saved.unwrap_or_default()),
            Action::Service(n) => {
                let saved = saved.unwrap_or("2");
                let kind = SERVICE_START_TYPE(saved.trim_end_matches('d').parse().ok().filter(|n| (2..=4).contains(n)).unwrap_or(2));
                service(n, |s| unsafe {
                    configure(s, kind, saved.ends_with('d'))?;
                    if kind == SERVICE_AUTO_START {
                        let _ = StartServiceW(s, None);
                    }
                    Ok(())
                })
            }
            Action::Task(n) => unsafe { startup::find_task(n)?.SetEnabled(VARIANT_BOOL::from(saved != Some("off"))) },
        }
    }
}

fn service(name: &str, work: impl FnOnce(SC_HANDLE) -> Result<()>) -> Result<()> {
    unsafe {
        let manager = OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?;
        let result = OpenServiceW(manager, &HSTRING::from(name), SERVICE_CHANGE_CONFIG | SERVICE_START | SERVICE_STOP).and_then(|s| {
            let r = work(s);
            let _ = CloseServiceHandle(s);
            r
        });
        let _ = CloseServiceHandle(manager);
        result
    }
}

unsafe fn configure(s: SC_HANDLE, kind: SERVICE_START_TYPE, delayed: bool) -> Result<()> {
    const SAME: u32 = SERVICE_NO_CHANGE;
    unsafe {
        ChangeServiceConfigW(s, ENUM_SERVICE_TYPE(SAME), kind, SERVICE_ERROR(SAME), None, None, None, PCWSTR::null(), None, None, None)?;
        if kind == SERVICE_AUTO_START {
            let info = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: delayed.into() };
            ChangeServiceConfig2W(s, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&info as *const _ as _))?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    On,
    Off,
    /// Solo un administrador puede verlo.
    Hidden,
}

type Saved = Vec<(String, String)>;

impl Setting {
    pub fn needs_admin(&self) -> bool {
        self.shared && !sys::is_admin() && originals::sandbox::prefix().is_none()
    }

    pub fn status(&self, store: &Originals) -> Status {
        // Lo que no se puede leer pero apagó Brisa, se da por apagado.
        let all: Vec<_> = self.actions.iter().map(|a| a.applied().or(store.has(&a.key()).then_some(true))).collect();
        if all.contains(&Some(false)) {
            Status::Off
        } else if all.contains(&None) {
            Status::Hidden
        } else {
            Status::On
        }
    }

    /// Guarda lo que hay en cada sitio que se va a cambiar. Devuelve lo que se ha guardado ahora.
    fn keep(&self, store: &mut Originals) -> Result<Vec<String>> {
        let mut new = Vec::new();
        for a in self.actions.iter().filter(|a| a.applied() != Some(true)) {
            if !store.has(&a.key()) {
                store.set(&a.key(), a.capture()?)?;
                new.push(a.key());
            }
        }
        Ok(new)
    }
    fn saved(&self, store: &Originals) -> Saved {
        self.actions.iter().map(Action::key).filter_map(|k| store.get(&k).map(|v| (k.clone(), v.into()))).collect()
    }

    /// Entero o nada: si algo falla, deja lo demás como estaba.
    fn apply(&self) -> Result<()> {
        let mut done: Vec<(&Action, String)> = Vec::new();
        for a in self.actions.iter().filter(|a| a.applied() != Some(true)) {
            let result = a.capture().and_then(|old| {
                done.push((a, old));
                a.apply()
            });
            if let Err(e) = result {
                for (a, old) in done.iter().rev() {
                    let _ = a.restore(Some(old));
                }
                return Err(e);
            }
        }
        Ok(())
    }
    fn undo(&self, saved: &Saved) -> Result<()> {
        let mut result = Ok(());
        for a in &self.actions {
            let r = match saved.iter().find(|(k, _)| *k == a.key()) {
                Some((_, v)) => a.restore(Some(v)),
                // Ya estaba así antes de Brisa: apagar el interruptor vuelve a lo normal de Windows.
                None if saved.is_empty() && a.applied() == Some(true) => a.restore(None),
                None => Ok(()),
            };
            result = result.and(r);
        }
        result
    }
}

/// Aplica o deshace varios ajustes con un solo permiso de administrador. Devuelve los que fallaron.
pub fn change(settings: &[&Setting], on: bool, store: &mut Originals) -> Vec<(&'static str, Error)> {
    let _com = sys::Com::new();
    let (mut failed, mut asked, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    for s in settings {
        let new = if on { s.keep(store) } else { Ok(Vec::new()) };
        let new = match new {
            Ok(n) => n,
            Err(e) => {
                failed.push((s.id, e));
                continue;
            }
        };
        let saved = s.saved(store);
        if s.needs_admin() {
            lines.push(line(s.id, on, &saved));
            asked.push((*s, new));
        } else {
            finish(s, on, new, if on { s.apply() } else { s.undo(&saved) }, store, &mut failed);
        }
    }
    if !asked.is_empty() {
        let result = elevated(&lines);
        for (s, new) in asked {
            // Lo que se puede leer manda; lo demás, lo que dijo el proceso elevado.
            let seen: Vec<_> = s.actions.iter().map(Action::applied).collect();
            let ok = if on { !seen.contains(&Some(false)) } else { seen.contains(&Some(false)) || seen.iter().all(Option::is_none) };
            let result = match &result {
                Ok(()) if ok => Ok(()),
                Ok(()) => Err(Error::from_hresult(E_ACCESSDENIED)),
                Err(e) if on || !ok => Err(e.clone()),
                Err(_) => Ok(()),
            };
            finish(s, on, new, result, store, &mut failed);
        }
    }
    failed
}

fn finish(s: &Setting, on: bool, new: Vec<String>, result: Result<()>, store: &mut Originals, failed: &mut Vec<(&'static str, Error)>) {
    // Si no se aplicó, no queda nada que deshacer; si se deshizo, tampoco.
    let forget = match (on, result.is_ok()) {
        (true, false) => new,
        (false, true) => s.actions.iter().map(Action::key).collect(),
        _ => Vec::new(),
    };
    let result = forget.iter().fold(result, |r, k| r.and(store.forget(k)));
    if let Err(e) = result {
        failed.push((s.id, e));
    }
}

// ---------- Proceso elevado ----------

pub const HELPER: &str = "--privacy";

fn line(id: &str, on: bool, saved: &Saved) -> String {
    let mut parts = vec![id.to_string(), if on { "on" } else { "off" }.into()];
    parts.extend(saved.iter().map(|(k, v)| format!("{k}={v}")));
    parts.join("\t")
}
fn parse(line: &str) -> Option<(&str, bool, Saved)> {
    let mut parts = line.split('\t');
    let id = parts.next()?;
    let on = match parts.next()? { "on" => true, "off" => false, _ => return None };
    Some((id, on, parts.map(|p| p.rsplit_once('=').map(|(k, v)| (k.into(), v.into()))).collect::<Option<_>>()?))
}

fn elevated(lines: &[String]) -> Result<()> {
    let me = std::env::current_exe()?;
    // La cuenta que autoriza puede ser otra: se le dice de quién son los ajustes.
    let text = format!("{}\n{}", sys::account()?, lines.join("\n"));
    let Some(p) = sys::start(&me.to_string_lossy(), &format!("{HELPER} {}", hex(text.as_bytes())), w!("runas"))? else {
        return Err(Error::from_hresult(E_ACCESSDENIED));
    };
    p.wait();
    if p.code() == Some(0) { Ok(()) } else { Err(Error::from_hresult(E_ACCESSDENIED)) }
}

/// Solo acepta ajustes de la lista, con sus propias claves. Devuelve si todo fue bien.
pub fn helper(argument: &str) -> bool {
    let Some(text) = unhex(argument).and_then(|b| String::from_utf8(b).ok()) else { return false };
    let Some((account, lines)) = text.split_once('\n') else { return false };
    if !account.starts_with("S-1-") || !account[4..].bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return false;
    }
    originals::act_for(account);
    let _com = sys::Com::new();
    let all = catalogue();
    lines.lines().map(|l| work(&all, l)).fold(true, |ok, r| ok & r.is_ok())
}

fn work(all: &[Setting], line: &str) -> Result<()> {
    let bad = || Error::from_hresult(E_INVALIDARG);
    let (id, on, saved) = parse(line).ok_or_else(bad)?;
    let s = all.iter().find(|s| s.id == id && s.shared).ok_or_else(bad)?;
    if on { s.apply() } else { s.undo(&saved) }
}

// ---------- Lista ----------

pub fn catalogue() -> Vec<Setting> {
    use Hive::{Machine, User};
    const CV: &str = r"Software\Microsoft\Windows\CurrentVersion";
    const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows";
    const EDGE: &str = r"SOFTWARE\Policies\Microsoft\Edge";
    let reg = |hive, path: String, name: &str, value| Action::Registry(spot(hive, path, name), value);
    let cv = |path: &str, name: &str, value| reg(User, format!(r"{CV}\{path}"), name, value);
    let user = |path: &str, name: &str, value| reg(User, format!(r"Software\Microsoft\{path}"), name, value);
    let policy = |path: &str, name: &str, value| reg(Machine, format!(r"{POLICY}\{path}"), name, value);
    let own = |id, title, about, actions| Setting { id, title, about, shared: false, actions };
    let all = |id, title, about, actions| Setting { id, title, about, shared: true, actions };
    let mut list = vec![
        own("adid", ("Identificador de publicidad", "Advertising ID"),
            ("Las aplicaciones no pueden usar un identificador para mostrarte anuncios personalizados.", "Apps can't use an ID to show you personalised ads."),
            vec![cv("AdvertisingInfo", "Enabled", 0)]),
        own("suggestions", ("Anuncios y sugerencias de Windows", "Windows ads and suggestions"),
            ("Quita recomendaciones en Inicio y Configuración, y que se instalen aplicaciones promocionadas.", "No recommendations in Start and Settings, and no promoted apps installed for you."),
            ["SilentInstalledAppsEnabled", "SystemPaneSuggestionsEnabled", "SoftLandingEnabled", "SubscribedContent-310093Enabled", "SubscribedContent-338388Enabled",
             "SubscribedContent-338389Enabled", "SubscribedContent-338393Enabled", "SubscribedContent-353694Enabled", "SubscribedContent-353696Enabled"]
                .iter().map(|n| cv("ContentDeliveryManager", n, 0)).collect()),
        own("tailored", ("Experiencias personalizadas", "Tailored experiences"),
            ("Microsoft no usa tus datos de diagnóstico para ofrecerte consejos y anuncios.", "Microsoft doesn't use your diagnostic data to offer tips and ads."),
            vec![cv("Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", 0)]),
        own("typing", ("Datos de escritura", "Typing data"),
            ("No se recopila lo que escribes para mejorar el teclado y la escritura a mano.", "What you type isn't collected to improve typing and handwriting."),
            vec![user(r"Input\TIPC", "Enabled", 0), user("InputPersonalization", "RestrictImplicitInkCollection", 1),
                 user("InputPersonalization", "RestrictImplicitTextCollection", 1), user(r"InputPersonalization\TrainedDataStore", "HarvestContacts", 0)]),
        own("speech", ("Voz en línea", "Online speech"),
            ("Tu voz no se envía a Microsoft. El dictado con Windows + H deja de funcionar.", "Your voice isn't sent to Microsoft. Dictation with Windows + H stops working."),
            vec![user(r"Speech_OneCore\Settings\OnlineSpeechPrivacy", "HasAccepted", 0)]),
        own("tracking", ("Seguimiento de aplicaciones", "App launch tracking"),
            ("Windows no apunta qué programas abres. Inicio deja de mostrar los más usados.", "Windows doesn't note which apps you open. Start stops showing the most used."),
            vec![cv(r"Explorer\Advanced", "Start_TrackProgs", 0)]),
        own("explorer", ("Avisos en el Explorador", "Notices in File Explorer"),
            ("Quita los mensajes promocionales, como los de OneDrive.", "Removes promotional messages, such as those from OneDrive."),
            vec![cv(r"Explorer\Advanced", "ShowSyncProviderNotifications", 0)]),
        own("feedback", ("Solicitudes de opinión", "Feedback requests"),
            ("Windows deja de pedirte comentarios.", "Windows stops asking for your feedback."),
            vec![user(r"Siuf\Rules", "NumberOfSIUFInPeriod", 0)]),

        all("diagnostics", ("Datos de diagnóstico", "Diagnostic data"),
            ("Envía lo mínimo que permite tu edición. Home y Pro siempre mandan los datos obligatorios.", "Sends the least your edition allows. Home and Pro always send required data."),
            vec![policy("DataCollection", "AllowTelemetry", 0), policy("DataCollection", "DoNotShowFeedbackNotifications", 1)]),
        all("telemetry", ("Servicio de telemetría", "Telemetry service"),
            ("Detiene y desactiva DiagTrack, el servicio que envía los datos de uso.", "Stops and disables DiagTrack, the service that sends usage data."),
            vec![Action::Service("DiagTrack")]),
        all("tasks", ("Tareas de recopilación", "Collection tasks"),
            ("Desactiva las tareas que analizan tus programas y cómo usas el equipo.", "Disables the tasks that analyse your apps and how you use the PC."),
            vec![Action::Task(r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser"),
                 Action::Task(r"\Microsoft\Windows\Application Experience\ProgramDataUpdater"),
                 Action::Task(r"\Microsoft\Windows\Customer Experience Improvement Program\Consolidator"),
                 Action::Task(r"\Microsoft\Windows\Customer Experience Improvement Program\UsbCeip")]),
        all("activity", ("Historial de actividad", "Activity history"),
            ("No se guarda ni se sube el registro de documentos y aplicaciones que usas.", "The record of documents and apps you use is neither kept nor uploaded."),
            vec![policy("System", "EnableActivityFeed", 0), policy("System", "PublishUserActivities", 0), policy("System", "UploadUserActivities", 0)]),
        all("recall", ("Capturas de Recall", "Recall snapshots"),
            ("Windows no guarda imágenes de tu pantalla en los equipos compatibles.", "Windows doesn't keep pictures of your screen on supported PCs."),
            vec![policy("WindowsAI", "DisableAIDataAnalysis", 1)]),
        all("bing", ("Bing en el menú Inicio", "Bing in Start"),
            ("Lo que buscas en Inicio se queda en tu equipo.", "What you search for in Start stays on your PC."),
            vec![reg(User, r"Software\Policies\Microsoft\Windows\Explorer".into(), "DisableSearchBoxSuggestions", 1)]),
        all("errors", ("Informes de error", "Error reports"),
            ("Los detalles de los programas que fallan no se envían a Microsoft.", "Details of apps that crash aren't sent to Microsoft."),
            vec![reg(Machine, r"SOFTWARE\Microsoft\Windows\Windows Error Reporting".into(), "Disabled", 1)]),
        all("edge", ("Telemetría de Edge", "Edge telemetry"),
            ("Edge no envía datos de uso. Mostrará «administrado por tu organización».", "Edge doesn't send usage data. It will say “managed by your organisation”."),
            vec![reg(Machine, EDGE.into(), "DiagnosticData", 0), reg(Machine, EDGE.into(), "PersonalizationReportingEnabled", 0)]),
    ];
    for s in &mut list {
        s.actions.retain(Action::exists);
    }
    list.retain(|s| !s.actions.is_empty());
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::originals::sandbox::Branch;

    #[test]
    fn turns_on_and_comes_back() {
        let _b = Branch::new("privacidad");
        let home = std::env::temp_dir().join(format!("brisa-privacidad-{}", std::process::id()));
        let mut store = Originals::open(&home, "privacy");
        let all = catalogue();
        assert!(all.len() == 14, "sin servicios ni tareas: {}", all.len());
        let mut keys: Vec<_> = all.iter().flat_map(|s| s.actions.iter().map(Action::key)).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), all.iter().map(|s| s.actions.len()).sum::<usize>(), "ningún valor lo cambian dos ajustes");

        let s = all.iter().find(|s| s.id == "typing").unwrap();
        let Action::Registry(first, _) = &s.actions[0] else { panic!() };
        first.set_number(5).unwrap();
        let before: Vec<_> = s.actions.iter().map(|a| a.capture().unwrap()).collect();
        assert_eq!(s.status(&store), Status::Off);
        assert!(change(&[s], true, &mut store).is_empty());
        assert_eq!(s.status(&store), Status::On);
        assert!(change(&[s], true, &mut store).is_empty(), "dos veces no cambia nada");
        // Otra sesión de Brisa lee la copia y lo deshace.
        let mut store = Originals::open(&home, "privacy");
        assert!(change(&[s], false, &mut store).is_empty());
        assert_eq!(s.actions.iter().map(|a| a.capture().unwrap()).collect::<Vec<_>>(), before);
        assert!(store.keys("privacy|").is_empty());

        // Si ya estaba puesto antes de Brisa, apagarlo vuelve a lo normal de Windows.
        for a in &s.actions { a.apply().unwrap() }
        assert!(change(&[s], false, &mut store).is_empty());
        assert_eq!(s.status(&store), Status::Off);
        assert_eq!(s.actions[0].capture().unwrap(), "absent");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn all_or_nothing() {
        let _b = Branch::new("entero");
        let good = spot(Hive::User, "Bien", "x");
        // Una ruta demasiado larga para el registro: falla siempre.
        let bad = spot(Hive::User, "y".repeat(300), "x");
        let s = Setting { id: "prueba", title: ("", ""), about: ("", ""), shared: false, actions: vec![Action::Registry(good.clone(), 1), Action::Registry(bad, 1)] };
        assert!(s.apply().is_err());
        assert_eq!(good.capture().unwrap(), "absent");
    }

    #[test]
    fn helper_only_takes_its_own() {
        let _b = Branch::new("ayudante");
        let all = catalogue();
        let saved = vec![("privacy|lm|A=B|c".to_string(), "4:01000000".to_string())];
        assert_eq!(parse(&line("edge", false, &saved)), Some(("edge", false, saved)));
        assert!(work(&all, "edge\ton").is_ok());
        for bad in ["inventado\ton", "adid\ton", "edge", "edge\tquizas", "edge\toff\tsin-igual"] {
            assert!(work(&all, bad).is_err(), "{bad}");
        }
        // Una clave ajena se ignora: no se escribe donde diga quien llama.
        assert!(work(&all, "edge\toff\tprivacy|lm|Software\\Otra|x=4:01000000").is_ok());
        assert_eq!(spot(Hive::Machine, r"Software\Otra", "x").capture().unwrap(), "absent");
        assert!(!helper("00") && !helper("zz") && !helper(&hex(b"S-1-5-x\nedge\ton")));
    }

    /// Solo lee: enseña cómo está este equipo.
    #[test]
    fn reads_this_pc() {
        let store = Originals::open(std::path::Path::new(r"C:\no-existe"), "privacy");
        let _com = sys::Com::new();
        for s in catalogue() {
            println!("{:?}\t{}\t({} valores)", s.status(&store), s.title.0, s.actions.len());
        }
        assert!(sys::account().unwrap().starts_with("S-1-"));
    }
}
