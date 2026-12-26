//! Brisa: navegador para Windows en Rust, con WebView2 como motor.
//!
//! Regla de la casa: los eventos de WebView2 y de la ventana nunca tocan `App`; solo encolan un
//! `Msg`. La cola se procesa después, desde el bucle de mensajes. Así una llamada COM que dispara
//! otro evento no encuentra `App` prestada. Lo que hay que decidir en el acto (bloquear, cancelar)
//! usa `Comun`, con préstamos cortos.
#![windows_subsystem = "windows"]

mod privacidad;
mod urls;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use privacidad::{Fallo, Privacidad, host_de, sitio_de};
use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result, w};

const ALTO_BARRA: i32 = 86;
const ALTO_FRANJA: i32 = 44;
const MARGEN: i32 = 6;
const BORDE_SUPERIOR: i32 = 4;
const WM_COLA: u32 = WM_APP + 1;
const WM_FILTROS: u32 = WM_APP + 2;
const INTERFAZ: &str = "https://brisa.interfaz/";
/// Chromium no envía, guarda ni deja leer cookies de terceros. Se comprueba en test/e2e.mjs.
const SIN_COOKIES_AJENAS: &str = "--test-third-party-cookie-phaseout";
/// Segundos sin usar una pestaña antes de dormirla.
const SUENO: u64 = 10 * 60;
/// Segundos sin verse antes de pedirle al motor que suelte la memoria que una página no está usando. La página sigue corriendo.
const AHORRO: u64 = 30;
/// Las pestañas de un mismo sitio comparten proceso; sitios distintos siguen separados.
const UN_PROCESO_POR_SITIO: &str = "--process-per-site";
/// No se duerme lo que reproduce video (aunque no suene) ni los sitios con permiso para avisar, como un chat o el correo.
const PUEDE_DORMIR: PCWSTR = w!("!document.pictureInPictureElement && ![...document.querySelectorAll('video,audio')].some((m) => !m.paused && !m.ended) && !(window.Notification && Notification.permission === 'granted')");
/// Ancho y alto del video más grande de la página, o nada, y las calidades que ofrece Netflix.
const VIDEO: PCWSTR = w!("(() => { const v = [...document.querySelectorAll('video')].filter((v) => v.videoWidth).sort((a, b) => b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight)[0]; return { medidas: v ? [v.videoWidth, v.videoHeight] : null, calidades: window.__brisaCalidades?.() ?? [], visto: window.__brisaVisto?.() ?? 9 }; })()");
const TRES_DIAS: u64 = 3 * 24 * 3600;

type Emergente = (ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral);

enum Msg {
    Entorno(ICoreWebView2Environment),
    UiLista(ICoreWebView2Controller),
    VistaLista(u32, ICoreWebView2Controller, Option<Emergente>),
    Orden(Value),
    Empieza(u32, String, u64),
    Direccion(u32, bool),
    Titulo(u32),
    Icono(u32, String),
    Termina(u32, u64, bool, COREWEBVIEW2_WEB_ERROR_STATUS, i32),
    Refrescar,
    Bloqueo(u32, String),
    Reenviar(u32, String, Option<String>),
    Emergente(u32, Emergente),
    EmergenteBloqueada(String),
    Cerrar(u32),
    FocoPagina,
    PantallaCompleta(u32),
    Audio(u32),
    /// La página contestó si se puede dormir.
    PuedeDormir(u32, bool),
    Durmio(u32, bool),
    Inactivas,
    /// Respuesta a una orden que tuvo que esperar a la página.
    Respuesta(Value),
    Caida(u32),
    Atajo(&'static str),
    Acomodar,
    Tema,
    Filtros,
    Salir,
}

/// Lo que comparten los eventos que deben responder en el acto.
struct Comun {
    ventana: Cell<HWND>,
    cola: RefCell<VecDeque<Msg>>,
    privacidad: RefCell<Privacidad>,
    /// Calidad elegida para Netflix, en líneas de alto. 0 es automática.
    calidad: Cell<u32>,
}

thread_local! {
    static COMUN: RefCell<Option<Rc<Comun>>> = const { RefCell::new(None) };
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn comun() -> Rc<Comun> {
    COMUN.with_borrow(|c| c.clone().expect("Comun se crea al arrancar"))
}

fn encolar(m: Msg) {
    let c = comun();
    c.cola.borrow_mut().push_back(m);
    unsafe { let _ = PostMessageW(Some(c.ventana.get()), WM_COLA, WPARAM(0), LPARAM(0)); }
}

fn procesar_cola() {
    // Con un préstamo activo estamos dentro de otra vuelta, que terminará de vaciar la cola.
    APP.with(|app| {
        let Ok(mut app) = app.try_borrow_mut() else { return };
        let Some(app) = app.as_mut() else { return };
        // Enviar el estado también puede traer eventos: se repite hasta que no quede ninguno.
        while !comun().cola.borrow().is_empty() {
            loop {
                let m = comun().cola.borrow_mut().pop_front();
                let Some(m) = m else { break };
                if let Err(e) = app.atender(m) {
                    eprintln!("Error al atender un evento: {e}");
                }
            }
            app.enviar_estado();
        }
    });
}

// ---------- Ayudas ----------

fn texto(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    if f(&mut p).is_ok() { take_pwstr(p) } else { String::new() }
}

fn si(f: impl FnOnce(*mut BOOL) -> Result<()>) -> bool {
    let mut b = BOOL(0);
    f(&mut b).is_ok() && b.as_bool()
}

/// Milisegundos desde 1970.
fn ahora() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn leer_flujo(s: &IStream, maximo: usize) -> Vec<u8> {
    let mut todo = Vec::new();
    let mut parte = [0u8; 8192];
    loop {
        let mut n = 0u32;
        let r = unsafe { s.Read(parte.as_mut_ptr().cast(), parte.len() as u32, Some(&mut n)) };
        if r.is_err() || n == 0 || todo.len() > maximo {
            return todo;
        }
        todo.extend_from_slice(&parte[..n as usize]);
    }
}

fn carpeta() -> PathBuf {
    if let Some(p) = std::env::var_os("BRISA_PERFIL") {
        return p.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or(Path::new(".")).join("perfil")
}

fn leer_json(nombre: &str, inicial: Value) -> Value {
    let ruta = carpeta().join(nombre);
    match std::fs::read_to_string(&ruta) {
        Ok(t) => serde_json::from_str(&t).unwrap_or_else(|_| {
            // Si está dañado se conserva una copia en vez de pisarlo.
            let _ = std::fs::copy(&ruta, ruta.with_extension("danado"));
            inicial
        }),
        Err(_) => inicial,
    }
}

fn guardar_json(nombre: &str, v: &Value) {
    let ruta = carpeta().join(nombre);
    let tmp = ruta.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, v.to_string()).and_then(|()| std::fs::rename(&tmp, &ruta)) {
        eprintln!("No se pudo guardar {nombre}: {e}");
    }
}

fn windows_oscuro() -> bool {
    use windows::Win32::System::Registry::*;
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n));
    }
    v == 0
}

fn atajo(vk: u32, ctrl: bool, mayus: bool, alt: bool) -> Option<&'static str> {
    let c = char::from_u32(vk).unwrap_or(' ');
    if vk == u32::from(VK_F11.0) { return Some("completa"); }
    if !ctrl || alt { return None; }
    Some(match (c, mayus) {
        ('T', false) | ('N', false) => "nueva",
        ('N', true) => "privada",
        ('T', true) => "reabrir",
        ('W', false) => "cerrar",
        ('L', false) => "enfocar",
        ('D', false) => "favorito",
        ('H', false) => "historial",
        ('J', false) => "descargas",
        ('\t', false) => "siguiente",
        ('\t', true) => "anterior",
        ('1'..='9', false) => ["1", "2", "3", "4", "5", "6", "7", "8", "9"][(vk - 0x31) as usize],
        _ => return None,
    })
}

// ---------- Pestañas ----------

struct Vista {
    marco: HWND,
    ctl: ICoreWebView2Controller,
    wv: ICoreWebView2,
    ahorra: Cell<bool>,
}

impl Vista {
    fn ahorrar(&self, si: bool) {
        if self.ahorra.replace(si) == si { return; }
        if let Ok(w) = self.wv.cast::<ICoreWebView2_19>() {
            let nivel = if si { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
            unsafe { let _ = w.SetMemoryUsageTargetLevel(nivel); }
        }
    }

    fn cerrar(self) {
        unsafe {
            let _ = self.ctl.Close();
            let _ = DestroyWindow(self.marco);
        }
    }
}

/// Datos de la pestaña que leen los eventos inmediatos.
#[derive(Default)]
struct Rapido {
    /// Página que se está viendo.
    pagina: RefCell<String>,
    /// Página principal que se está pidiendo.
    pedida: RefCell<String>,
    /// Identificador del guion de video registrado en el motor.
    guion: RefCell<String>,
}

#[derive(Default)]
struct Pestana {
    id: u32,
    url: String,
    titulo: String,
    icono: String,
    privada: bool,
    cargando: bool,
    sonido: bool,
    silencio: bool,
    /// Última vez que se usó, en milisegundos.
    uso: u64,
    dormida: bool,
    error: Value,
    bloqueados: HashMap<String, u32>,
    vista: Option<Vista>,
    creando: bool,
    /// Número de la carga en curso.
    carga: u64,
    /// Dirección http original, si se pasó a HTTPS.
    subida: Option<String>,
    rapido: Rc<Rapido>,
}

struct App {
    ventana: HWND,
    marco_ui: HWND,
    env: Option<ICoreWebView2Environment>,
    ui: Option<ICoreWebView2Controller>,
    ui_lista: bool,
    pestanas: Vec<Pestana>,
    activa: u32,
    siguiente: u32,
    cerradas: Vec<(String, String, String)>,
    encima: Vec<RECT>,
    franja: bool,
    completa: bool,
    lugar: WINDOWPLACEMENT,
    ajustes: Value,
    favoritos: Value,
    historial: Value,
    sucio: Cell<bool>,
    sueno: u64,
    ultimo: String,
}

impl App {
    fn i(&self, id: u32) -> Option<usize> {
        self.pestanas.iter().position(|p| p.id == id)
    }

    fn act(&self) -> Option<&Pestana> {
        self.pestanas.iter().find(|p| p.id == self.activa)
    }

    fn wv(&self) -> Option<&ICoreWebView2> {
        self.act()?.vista.as_ref().map(|v| &v.wv)
    }

    fn escala(&self) -> f64 {
        f64::from(unsafe { GetDpiForWindow(self.ventana) }.max(96)) / 96.0
    }

    fn oscuro(&self) -> bool {
        match self.ajustes["tema"].as_str() {
            Some("dark") => true,
            Some("light") => false,
            _ => windows_oscuro(),
        }
    }

    // ----- Eventos -----

    fn atender(&mut self, m: Msg) -> Result<()> {
        match m {
            Msg::Entorno(env) => {
                self.env = Some(env);
                self.crear_vista(None, None)?;
                // Se adelanta la página pendiente mientras aparece la interfaz.
                self.activar(self.activa)?;
            }
            Msg::UiLista(ctl) => self.preparar_ui(ctl)?,
            Msg::VistaLista(id, ctl, emergente) => self.preparar_vista(id, ctl, emergente)?,
            Msg::Orden(v) => self.orden(&v)?,
            Msg::Empieza(id, url, carga) => if let Some(i) = self.i(id) {
                let p = &mut self.pestanas[i];
                p.carga = carga;
                p.cargando = true;
                p.error = Value::Null;
                p.bloqueados.clear();
                if p.subida.as_deref().is_some_and(|s| host_de(s) != host_de(&url)) { p.subida = None; }
                p.url = url;
            },
            Msg::Direccion(id, nueva) => if let Some(i) = self.i(id) {
                let p = &mut self.pestanas[i];
                let Some(v) = &p.vista else { return Ok(()) };
                let url = texto(|s| unsafe { v.wv.Source(s) });
                if url == "about:blank" && !p.url.is_empty() { return Ok(()); }
                if nueva && sitio_de(&url) != sitio_de(&p.rapido.pagina.borrow()) { p.icono.clear(); }
                p.rapido.pagina.replace(url.clone());
                p.url = url;
                if nueva && id == self.activa { self.evento(json!({"tipo": "cambio"})); }
                self.acomodar();
                self.guardar_sesion();
            },
            Msg::Titulo(id) => if let Some(i) = self.i(id) {
                let p = &mut self.pestanas[i];
                if let Some(v) = &p.vista { p.titulo = texto(|s| unsafe { v.wv.DocumentTitle(s) }); }
                let (url, titulo) = (p.url.clone(), p.titulo.clone());
                if !p.privada && let Some(h) = self.historial.as_array_mut().and_then(|h| h.last_mut()) && h["url"] == url.as_str() {
                    h["titulo"] = titulo.into();
                    self.sucio.set(true);
                }
            },
            Msg::Icono(id, datos) => if let Some(i) = self.i(id) {
                self.pestanas[i].icono = datos;
                let p = &self.pestanas[i];
                if let Some(f) = self.favoritos.as_array_mut().and_then(|l| l.iter_mut().find(|f| f["url"] == p.url.as_str())) {
                    f["icono"] = p.icono.as_str().into();
                    self.sucio.set(true);
                }
            },
            // Solo cuenta la última carga: una redirección abandona la anterior a medias.
            Msg::Termina(id, carga, bien, estado, http) => if self.i(id).is_some_and(|i| self.pestanas[i].carga == carga) { self.termino(id, bien, estado, http)?; },
            Msg::Refrescar => {}
            Msg::Bloqueo(id, sitio) => {
                if let Some(i) = self.i(id) { *self.pestanas[i].bloqueados.entry(sitio).or_default() += 1; }
                self.ajustes["bloqueados"] = (self.ajustes["bloqueados"].as_u64().unwrap_or(0) + 1).into();
                self.sucio.set(true);
            }
            Msg::Reenviar(id, url, original) => if let Some(i) = self.i(id) {
                self.pestanas[i].subida = original;
                self.navegar(id, &url)?;
            },
            Msg::Emergente(id, e) => {
                let privada = self.i(id).is_some_and(|i| self.pestanas[i].privada);
                let url = texto(|s| unsafe { e.0.Uri(s) });
                let nueva = self.nueva(&url, privada, true, true)?;
                self.crear_vista(Some(nueva), Some(e))?;
                self.activar(nueva)?;
            }
            Msg::EmergenteBloqueada(url) => self.evento(json!({"tipo": "emergente", "url": url})),
            Msg::Cerrar(id) => self.cerrar(id)?,
            Msg::FocoPagina => self.evento(json!({"tipo": "foco"})),
            Msg::PantallaCompleta(id) => if id == self.activa {
                let quiere = self.wv().is_some_and(|w| si(|b| unsafe { w.ContainsFullScreenElement(b) }));
                self.pantalla_completa(quiere, quiere);
            },
            Msg::Audio(id) => if let Some(i) = self.i(id) {
                let p = &mut self.pestanas[i];
                if let Some(w) = p.vista.as_ref().and_then(|v| v.wv.cast::<ICoreWebView2_8>().ok()) {
                    p.sonido = si(|b| unsafe { w.IsDocumentPlayingAudio(b) });
                    p.uso = ahora();
                }
            },
            Msg::Respuesta(v) => self.enviar(&v),
            Msg::Inactivas => self.revisar_inactivas(),
            Msg::PuedeDormir(id, puede) => if puede && let Some(p) = self.pestanas.iter().find(|p| p.id == id && self.ociosa(p)) && let Some(v) = &p.vista {
                unsafe {
                    v.wv.cast::<ICoreWebView2_3>()?.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(move |r, bien| {
                        encolar(Msg::Durmio(id, r.is_ok() && bien));
                        Ok(())
                    })))?;
                }
            },
            // Si se abrió mientras se dormía, el motor ya la despertó.
            Msg::Durmio(id, bien) => if let Some(i) = self.i(id) && !self.se_ve(&self.pestanas[i]) { self.pestanas[i].dormida = bien; },
            Msg::Caida(id) => if let Some(i) = self.i(id) {
                let p = &mut self.pestanas[i];
                p.cargando = false;
                p.error = json!({"codigo": 0, "desc": "El proceso de la página terminó", "url": p.url});
                if let Some(v) = p.vista.take() { v.cerrar(); }
                self.acomodar();
            },
            Msg::Atajo(a) => self.atajo(a)?,
            Msg::Acomodar => self.acomodar(),
            Msg::Tema => self.pintar(),
            Msg::Filtros => self.renovar_guiones()?,
            Msg::Salir => self.guardar(),
        }
        Ok(())
    }

    fn termino(&mut self, id: u32, bien: bool, estado: COREWEBVIEW2_WEB_ERROR_STATUS, http: i32) -> Result<()> {
        let Some(i) = self.i(id) else { return Ok(()) };
        let p = &mut self.pestanas[i];
        p.cargando = false;
        // Detener la carga o recibir un archivo para descargar no es un error que mostrar.
        if !bien && [COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED].contains(&estado) { return Ok(()); }
        let subida = p.subida.take();
        // Las respuestas 4xx y 5xx traen su propia página: no son un error de conexión.
        if bien || http >= 400 {
            if bien && !p.privada && p.url.starts_with("http") {
                let (url, titulo) = (p.url.clone(), p.titulo.clone());
                if let Some(h) = self.historial.as_array_mut() {
                    if h.last().is_some_and(|x| x["url"] == url.as_str()) { h.pop(); }
                    h.push(json!({"url": url, "titulo": titulo, "t": ahora()}));
                    let sobran = h.len().saturating_sub(10_000);
                    h.drain(..sobran);
                }
                self.sucio.set(true);
            }
            return Ok(());
        }
        if let Some(original) = subida {
            comun().privacidad.borrow_mut().sin_https.insert(host_de(&original));
            return self.navegar(id, &original);
        }
        let codigo = match estado {
            COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => -105,
            COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => -106,
            COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => -7,
            COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED
            | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED => -200,
            _ => -2,
        };
        p.error = json!({"codigo": codigo, "desc": format!("WebView2 {}", estado.0), "url": p.url});
        if id == self.activa { self.acomodar(); }
        Ok(())
    }

    // ----- Vistas -----

    /// `id` vacío crea la vista de la interfaz.
    fn crear_vista(&mut self, id: Option<u32>, emergente: Option<Emergente>) -> Result<()> {
        let Some(env) = self.env.clone() else { return Ok(()) };
        let mut privada = false;
        if let Some(i) = id.and_then(|id| self.i(id)) {
            let p = &mut self.pestanas[i];
            if p.creando || p.vista.is_some() { return Ok(()); }
            p.creando = true;
            privada = p.privada;
        }
        unsafe {
            let marco = match id {
                None => self.marco_ui,
                Some(_) => crear_marco(self.ventana)?,
            };
            let env = env.cast::<ICoreWebView2Environment10>()?;
            let op = env.CreateCoreWebView2ControllerOptions()?;
            op.SetProfileName(if id.is_none() { w!("interfaz") } else { w!("web") })?;
            op.SetIsInPrivateModeEnabled(privada)?;
            env.CreateCoreWebView2ControllerWithOptions(marco, &op, &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |r, ctl| {
                if let (Ok(()), Some(ctl)) = (r, ctl) {
                    encolar(match id {
                        None => Msg::UiLista(ctl),
                        Some(id) => Msg::VistaLista(id, ctl, emergente),
                    });
                }
                Ok(())
            })))
        }
    }

    fn preparar_ui(&mut self, ctl: ICoreWebView2Controller) -> Result<()> {
        unsafe {
            let wv = ctl.CoreWebView2()?;
            let s = wv.Settings()?;
            s.SetAreDefaultContextMenusEnabled(false)?;
            s.SetIsStatusBarEnabled(false)?;
            s.SetIsZoomControlEnabled(false)?;
            s.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
            let mut t = 0i64;
            let env = self.env.clone();
            wv.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            wv.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
                let (Some(a), Some(env)) = (a, &env) else { return Ok(()) };
                let url = texto(|s| a.Request()?.Uri(s));
                let (cuerpo, tipo): (&[u8], _) = match url.strip_prefix(INTERFAZ) {
                    Some("") => (include_bytes!("../ui/index.html"), "text/html"),
                    Some("ui.js") => (include_bytes!("../ui/ui.js"), "text/javascript"),
                    Some("puente.js") => (include_bytes!("../ui/puente.js"), "text/javascript"),
                    Some("estilo.css") => (include_bytes!("../ui/estilo.css"), "text/css"),
                    // La interfaz nunca sale a internet.
                    _ => return a.SetResponse(&env.CreateWebResourceResponse(None, 404, w!("No"), w!(""))?),
                };
                let flujo = SHCreateMemStream(Some(cuerpo));
                a.SetResponse(&env.CreateWebResourceResponse(flujo.as_ref(), 200, w!("OK"), &HSTRING::from(format!("Content-Type: {tipo}; charset=utf-8")))?)
            })), &mut t)?;
            wv.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a && !texto(|s| a.Uri(s)).starts_with(INTERFAZ) { a.SetCancel(true)?; }
                Ok(())
            })), &mut t)?;
            wv.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a { a.SetHandled(true)?; }
                Ok(())
            })), &mut t)?;
            wv.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(|_, a| {
                if let Some(a) = a
                    && texto(|s| a.Source(s)).starts_with(INTERFAZ)
                    && let Ok(v) = serde_json::from_str(&texto(|s| a.WebMessageAsJson(s))) { encolar(Msg::Orden(v)); }
                Ok(())
            })), &mut t)?;
            atajos_de(&ctl)?;
            ctl.SetIsVisible(true)?;
            wv.Navigate(&HSTRING::from(INTERFAZ))?;
        }
        self.ui = Some(ctl);
        self.pintar();
        self.acomodar();
        Ok(())
    }

    fn preparar_vista(&mut self, id: u32, ctl: ICoreWebView2Controller, emergente: Option<Emergente>) -> Result<()> {
        let mut marco = HWND::default();
        unsafe { ctl.ParentWindow(&mut marco)?; }
        let Some(i) = self.i(id) else {
            // Se cerró mientras se creaba.
            unsafe { ctl.Close()?; DestroyWindow(marco)?; }
            return Ok(());
        };
        let wv = unsafe { ctl.CoreWebView2()? };
        conectar(id, &ctl, &wv, self.env.as_ref(), self.pestanas[i].rapido.clone())?;
        let p = &mut self.pestanas[i];
        p.creando = false;
        p.vista = Some(Vista { marco, ctl, wv: wv.clone(), ahorra: Cell::new(false) });
        let url = p.url.clone();
        self.pintar();
        self.acomodar();
        match emergente {
            Some((args, espera)) => unsafe {
                args.SetNewWindow(&wv)?;
                args.SetHandled(true)?;
                espera.Complete()?;
            },
            None => if !url.is_empty() { self.navegar(id, &url)?; },
        }
        if id == self.activa { self.enfocar_pagina(); }
        Ok(())
    }

    fn navegar(&mut self, id: u32, url: &str) -> Result<()> {
        let Some(i) = self.i(id) else { return Ok(()) };
        let p = &mut self.pestanas[i];
        p.url = url.into();
        p.error = Value::Null;
        p.cargando = true;
        let r = match &p.vista {
            Some(v) => unsafe { v.wv.Navigate(&HSTRING::from(url)) },
            None => self.crear_vista(Some(id), None),
        };
        self.acomodar();
        r
    }

    fn nueva(&mut self, url: &str, privada: bool, fondo: bool, junto: bool) -> Result<u32> {
        let id = self.siguiente;
        self.siguiente += 1;
        let i = if junto { self.i(self.activa).map_or(self.pestanas.len(), |i| i + 1) } else { self.pestanas.len() };
        self.pestanas.insert(i, Pestana { id, url: url.into(), privada, ..Default::default() });
        if !fondo { self.activar(id)?; }
        self.guardar_sesion();
        Ok(id)
    }

    fn activar(&mut self, id: u32) -> Result<()> {
        let Some(i) = self.i(id) else { return Ok(()) };
        if self.activa != id {
            if self.completa { self.pantalla_completa(false, false); }
            self.evento(json!({"tipo": "cambio"}));
        }
        let t = ahora();
        if let Some(a) = self.i(self.activa) { self.pestanas[a].uso = t; }
        self.activa = id;
        let p = &mut self.pestanas[i];
        p.uso = t;
        // Al mostrarla, el motor la despierta.
        p.dormida = false;
        let (url, vacia) = (p.url.clone(), p.vista.is_none());
        // Las pestañas restauradas se cargan recién al abrirlas.
        if !url.is_empty() && vacia && p.error.is_null() { self.crear_vista(Some(id), None)?; }
        self.acomodar();
        if url.is_empty() { self.enfocar_barra(); } else { self.enfocar_pagina(); }
        self.guardar_sesion();
        Ok(())
    }

    fn se_ve(&self, p: &Pestana) -> bool {
        p.id == self.activa && p.error.is_null() && !p.url.is_empty() && !unsafe { IsIconic(self.ventana) }.as_bool()
    }

    fn ociosa(&self, p: &Pestana) -> bool {
        !self.se_ve(p) && p.vista.is_some() && p.error.is_null() && !p.dormida && !p.cargando && !p.sonido
    }

    /// Duerme las pestañas sin uso: el motor las congela y suelta memoria, pero conserva la página tal como estaba.
    fn revisar_inactivas(&mut self) {
        let t = ahora();
        for i in 0..self.pestanas.len() {
            if self.se_ve(&self.pestanas[i]) || self.pestanas[i].uso == 0 { self.pestanas[i].uso = t; }
            if !self.ociosa(&self.pestanas[i]) { continue; }
            let quieta = t.saturating_sub(self.pestanas[i].uso);
            if quieta >= AHORRO.min(self.sueno) * 1000 && let Some(v) = &self.pestanas[i].vista { v.ahorrar(true); }
            if quieta < self.sueno * 1000 { continue; }
            // Si no se puede dormir, se vuelve a preguntar después de otro plazo.
            let p = &mut self.pestanas[i];
            p.uso = t;
            let (id, Some(v)) = (p.id, &p.vista) else { continue };
            unsafe {
                let _ = v.wv.ExecuteScript(PUEDE_DORMIR, &ExecuteScriptCompletedHandler::create(Box::new(move |r, s| {
                    encolar(Msg::PuedeDormir(id, r.is_ok() && s == "true"));
                    Ok(())
                })));
            }
        }
    }

    fn cerrar(&mut self, id: u32) -> Result<()> {
        let Some(i) = self.i(id) else { return Ok(()) };
        let mut p = self.pestanas.remove(i);
        if let Some(v) = p.vista.take() { v.cerrar(); }
        if !p.privada && !p.url.is_empty() { self.cerradas.push((p.url, p.titulo, p.icono)); }
        if self.activa == id {
            if self.pestanas.is_empty() { self.nueva("", false, false, false)?; }
            else { self.activar(self.pestanas[i.min(self.pestanas.len() - 1)].id)?; }
        }
        self.guardar_sesion();
        Ok(())
    }

    fn enfocar_pagina(&self) {
        if let Some(v) = self.act().filter(|p| p.error.is_null()).and_then(|p| p.vista.as_ref()) {
            unsafe { let _ = v.ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC); }
        }
    }

    fn enfocar_barra(&self) {
        if let Some(ui) = &self.ui { unsafe { let _ = ui.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC); } }
        self.evento(json!({"tipo": "enfocar"}));
    }

    // ----- Ventana -----

    /// La interfaz va siempre arriba y se recorta con una región: el hueco deja ver la página.
    fn acomodar(&mut self) {
        unsafe {
            // Minimizada no se dibuja nada; el video y la música siguen.
            let minimizada = IsIconic(self.ventana).as_bool();
            if let Some(ui) = &self.ui { let _ = ui.SetIsVisible(!minimizada); }
            if minimizada {
                if let Some(v) = self.act().and_then(|p| p.vista.as_ref()) { let _ = v.ctl.SetIsVisible(false); }
                return;
            }
            // Al mostrarla, el motor despierta la página.
            let activa = self.activa;
            if let Some(p) = self.pestanas.iter_mut().find(|p| p.id == activa) { p.dormida = false; }
            let mut c = RECT::default();
            if GetClientRect(self.ventana, &mut c).is_err() || c.right == 0 { return; }
            let e = self.escala();
            let px = |v: i32| (f64::from(v) * e).round() as i32;
            let arriba = if self.completa || IsZoomed(self.ventana).as_bool() { 0 } else { px(BORDE_SUPERIOR) };
            let (ancho, alto) = (c.right, c.bottom - arriba);
            let techo = px(ALTO_BARRA + if self.franja { ALTO_FRANJA } else { 0 });
            let hueco = if self.completa { RECT { left: 0, top: 0, right: ancho, bottom: alto } }
                else { RECT { left: px(MARGEN), top: techo, right: ancho - px(MARGEN), bottom: alto - px(MARGEN) } };

            for p in &self.pestanas {
                let Some(v) = &p.vista else { continue };
                let ver = self.se_ve(p);
                if ver {
                    v.ahorrar(false);
                    let (w, h) = ((hueco.right - hueco.left).max(1), (hueco.bottom - hueco.top).max(1));
                    let _ = SetWindowPos(v.marco, Some(HWND_BOTTOM), hueco.left, hueco.top + arriba, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    let _ = v.ctl.SetBounds(RECT { left: 0, top: 0, right: w, bottom: h });
                } else {
                    let _ = ShowWindow(v.marco, SW_HIDE);
                }
                let _ = v.ctl.SetIsVisible(ver);
            }

            let _ = SetWindowPos(self.marco_ui, Some(HWND_TOP), 0, arriba, ancho, alto,
                SWP_NOACTIVATE | if self.completa { SWP_HIDEWINDOW } else { SWP_SHOWWINDOW });
            if let Some(ui) = &self.ui { let _ = ui.SetBounds(RECT { left: 0, top: 0, right: ancho, bottom: alto }); }
            let con_pagina = self.act().is_some_and(|p| p.vista.is_some() && p.error.is_null() && !p.url.is_empty());
            let region = con_pagina.then(|| {
                let r = CreateRectRgn(0, 0, ancho, alto);
                let radio = px(16);
                let h = CreateRoundRectRgn(hueco.left, hueco.top, hueco.right + 1, hueco.bottom + 1, radio, radio);
                CombineRgn(Some(r), Some(r), Some(h), RGN_DIFF);
                let _ = DeleteObject(h.into());
                for o in &self.encima {
                    let radio = px(24);
                    let o = CreateRoundRectRgn(px(o.left), px(o.top), px(o.right) + 1, px(o.bottom) + 1, radio, radio);
                    CombineRgn(Some(r), Some(r), Some(o), RGN_OR);
                    let _ = DeleteObject(o.into());
                }
                r
            });
            // Windows pasa a ser dueño de la región.
            SetWindowRgn(self.marco_ui, region, true);
        }
    }

    fn pintar(&self) {
        let oscuro = self.oscuro();
        let fondo = if oscuro { (0x17, 0x21, 0x1f) } else { (0xdb, 0xe5, 0xe1) };
        unsafe {
            let valor = BOOL::from(oscuro);
            let _ = DwmSetWindowAttribute(self.ventana, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const valor).cast(), 4);
            let brocha = CreateSolidBrush(COLORREF(fondo.0 | fondo.1 << 8 | fondo.2 << 16));
            let vieja = SetClassLongPtrW(self.ventana, GCLP_HBRBACKGROUND, brocha.0 as isize);
            if vieja != 0 { let _ = DeleteObject(HGDIOBJ(vieja as *mut _)); }
            let _ = InvalidateRect(Some(self.ventana), None, true);
            let esquema = match self.ajustes["tema"].as_str() {
                Some("dark") => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
                Some("light") => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
                _ => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
            };
            for ctl in self.ui.iter().chain(self.pestanas.iter().filter_map(|p| p.vista.as_ref().map(|v| &v.ctl))) {
                if let Ok(w) = ctl.CoreWebView2().and_then(|w| w.cast::<ICoreWebView2_13>()) && let Ok(p) = w.Profile() {
                    let _ = p.SetPreferredColorScheme(esquema);
                }
            }
            if let Some(c) = self.ui.as_ref().and_then(|u| u.cast::<ICoreWebView2Controller2>().ok()) {
                let _ = c.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: fondo.0 as u8, G: fondo.1 as u8, B: fondo.2 as u8 });
            }
        }
    }

    /// `solo_pagina`: la pidió la página (un video) y esconde también la barra.
    fn pantalla_completa(&mut self, si: bool, solo_pagina: bool) {
        unsafe {
            let estilo = GetWindowLongPtrW(self.ventana, GWL_STYLE) as u32;
            let esta = estilo & WS_CAPTION.0 == 0;
            self.completa = solo_pagina;
            if si && !esta {
                self.lugar.length = size_of::<WINDOWPLACEMENT>() as u32;
                let _ = GetWindowPlacement(self.ventana, &mut self.lugar);
                let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(self.ventana, MONITOR_DEFAULTTONEAREST), &mut m);
                SetWindowLongPtrW(self.ventana, GWL_STYLE, (estilo & !WS_OVERLAPPEDWINDOW.0) as isize);
                let r = m.rcMonitor;
                let _ = SetWindowPos(self.ventana, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOZORDER);
            } else if !si && esta {
                SetWindowLongPtrW(self.ventana, GWL_STYLE, (estilo | WS_OVERLAPPEDWINDOW.0) as isize);
                let _ = SetWindowPlacement(self.ventana, &self.lugar);
                let _ = SetWindowPos(self.ventana, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE);
            }
        }
        self.acomodar();
    }

    // ----- Datos -----

    fn guardar_sesion(&self) { self.sucio.set(true); }

    fn guardar(&self) {
        if !self.sucio.replace(false) { return; }
        let lista: Vec<_> = self.pestanas.iter().filter(|p| !p.privada && !p.url.is_empty()).collect();
        guardar_json("sesion.json", &json!({
            "activa": lista.iter().position(|p| p.id == self.activa).unwrap_or(0),
            "pestanas": lista.iter().map(|p| json!({"url": p.url, "titulo": p.titulo, "icono": p.icono})).collect::<Vec<_>>(),
        }));
        guardar_json("ajustes.json", &self.ajustes);
        guardar_json("favoritos.json", &self.favoritos);
        guardar_json("historial.json", &self.historial);
    }

    fn enviar(&self, v: &Value) {
        if !self.ui_lista { return; }
        if let Some(w) = self.ui.as_ref().and_then(|u| unsafe { u.CoreWebView2() }.ok()) {
            unsafe { let _ = w.PostWebMessageAsJson(&HSTRING::from(v.to_string())); }
        }
    }

    fn evento(&self, v: Value) { self.enviar(&json!({"evento": v})); }

    fn enviar_estado(&mut self) {
        if !self.ui_lista { return; }
        let v = json!({"estado": self.estado()});
        let t = v.to_string();
        if t != self.ultimo {
            self.enviar(&v);
            self.ultimo = t;
        }
    }

    fn estado(&self) -> Value {
        let p = self.act();
        let url = p.map_or("", |p| p.url.as_str());
        let mut bloqueados: Vec<_> = p.map(|p| p.bloqueados.iter().collect()).unwrap_or_default();
        bloqueados.sort_by(|a: &(&String, &u32), b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        json!({
            "pestanas": self.pestanas.iter().map(|p| json!({
                "id": p.id, "titulo": p.titulo, "url": p.url, "icono": p.icono, "cargando": p.cargando,
                "privada": p.privada, "sonido": p.sonido, "silencio": p.silencio, "dormida": p.dormida,
            })).collect::<Vec<_>>(),
            "activa": self.activa,
            "error": p.map_or(&Value::Null, |p| &p.error),
            "atras": self.wv().is_some_and(|w| si(|b| unsafe { w.CanGoBack(b) })),
            "adelante": self.wv().is_some_and(|w| si(|b| unsafe { w.CanGoForward(b) })),
            "sitio": sitio_de(url),
            "protegida": comun().privacidad.borrow().protegido(url),
            "bloqueados": bloqueados,
            "favorita": self.favoritos.as_array().is_some_and(|l| l.iter().any(|f| f["url"] == url)),
            "favoritos": self.favoritos,
            "ajustes": {"buscador": self.ajustes["buscador"], "tema": self.ajustes["tema"], "calidad": self.ajustes["calidad"].as_u64().unwrap_or(0)},
            "buscadores": urls::BUSCADORES.iter().map(|b| json!([b.0, b.1])).collect::<Vec<_>>(),
            "total": self.ajustes["bloqueados"],
        })
    }

    fn sugerir(&self, q: &str) -> Value {
        let q = q.trim().to_lowercase();
        let palabras: Vec<_> = q.split_whitespace().collect();
        if palabras.is_empty() { return json!([]); }
        let mut vistos: HashMap<String, (f64, &Value)> = HashMap::new();
        let ahora = ahora() as f64;
        let favoritos = self.favoritos.as_array().into_iter().flatten().map(|f| (f, 6.0));
        let historial = self.historial.as_array().into_iter().flatten()
            .map(|h| (h, 1.0 / (1.0 + (ahora - h["t"].as_f64().unwrap_or(0.0)) / 6.048e8)));
        for (x, puntos) in favoritos.chain(historial) {
            let url = x["url"].as_str().unwrap_or("");
            let corta = url.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").to_lowercase();
            let donde = format!("{corta} {}", x["titulo"].as_str().unwrap_or("").to_lowercase());
            if !palabras.iter().all(|w| donde.contains(w)) { continue; }
            let base = if corta.starts_with(&q) { 8.0 } else { 0.0 };
            let v = vistos.entry(corta).or_insert((base, x));
            v.0 += puntos;
            v.1 = x;
        }
        let mut r: Vec<_> = vistos.into_values().collect();
        r.sort_by(|a, b| b.0.total_cmp(&a.0));
        r.iter().take(6).map(|(_, x)| json!({"url": x["url"], "titulo": x["titulo"]})).collect()
    }

    // ----- Órdenes -----

    fn atajo(&mut self, a: &str) -> Result<()> {
        let n = self.pestanas.len();
        let i = self.i(self.activa).unwrap_or(0);
        match a {
            "nueva" => { self.nueva("", false, false, false)?; }
            "privada" => { self.nueva("", true, false, false)?; }
            "reabrir" => if let Some((url, ..)) = self.cerradas.pop() { self.nueva(&url, false, false, false)?; },
            "cerrar" => self.cerrar(self.activa)?,
            "enfocar" => self.enfocar_barra(),
            "favorito" => self.favorito(),
            "historial" => self.evento(json!({"tipo": "panel", "panel": "historial"})),
            "descargas" => if let Some(w) = self.wv() { unsafe { w.cast::<ICoreWebView2_9>()?.OpenDefaultDownloadDialog()?; } },
            "siguiente" => self.activar(self.pestanas[(i + 1) % n].id)?,
            "anterior" => self.activar(self.pestanas[(i + n - 1) % n].id)?,
            "completa" => {
                let esta = unsafe { GetWindowLongPtrW(self.ventana, GWL_STYLE) } as u32 & WS_CAPTION.0 == 0;
                self.pantalla_completa(!esta, false);
            }
            "9" => self.activar(self.pestanas[n - 1].id)?,
            d => if let Some(p) = d.parse::<usize>().ok().and_then(|d| self.pestanas.get(d - 1)) { self.activar(p.id)?; },
        }
        Ok(())
    }

    fn favorito(&mut self) {
        let Some(p) = self.act().filter(|p| !p.url.is_empty()) else { return };
        let nuevo = json!({"url": p.url, "titulo": if p.titulo.is_empty() { &p.url } else { &p.titulo }, "icono": p.icono});
        if let Some(l) = self.favoritos.as_array_mut() {
            match l.iter().position(|f| f["url"] == nuevo["url"]) {
                Some(i) => { l.remove(i); }
                None => l.push(nuevo),
            }
        }
        self.sucio.set(true);
    }

    fn orden(&mut self, v: &Value) -> Result<()> {
        let a = &v["args"];
        let id = a[0].as_u64().unwrap_or(0) as u32;
        let mut r = Value::Null;
        match v["accion"].as_str().unwrap_or("") {
            "listo" => {
                self.ui_lista = true;
                self.ultimo.clear();
                self.enviar_estado();
                if self.act().is_some_and(|p| p.url.is_empty()) { self.enfocar_barra(); }
            }
            "nueva" => self.atajo("nueva")?,
            "privada" => self.atajo("privada")?,
            "reabrir" => self.atajo("reabrir")?,
            "completa" => self.atajo("completa")?,
            "descargas" => self.atajo("descargas")?,
            "favorito" => self.favorito(),
            "activar" => self.activar(id)?,
            "cerrar" => self.cerrar(id)?,
            "mover" => if let Some(i) = self.i(id) {
                let p = self.pestanas.remove(i);
                let a = (a[1].as_u64().unwrap_or(0) as usize).min(self.pestanas.len());
                self.pestanas.insert(a, p);
                self.sucio.set(true);
            },
            "silenciar" => if let Some(i) = self.i(id) {
                let p = &mut self.pestanas[i];
                if let Some(v) = &p.vista {
                    p.silencio = !p.silencio;
                    unsafe { v.wv.cast::<ICoreWebView2_8>()?.SetIsMuted(p.silencio)?; }
                }
            },
            "ir" => if let Some(url) = urls::interpretar(a[0].as_str().unwrap_or(""), self.ajustes["buscador"].as_str().unwrap_or("")) {
                if a[1].as_bool() == Some(true) {
                    let privada = self.act().is_some_and(|p| p.privada);
                    self.nueva(&url, privada, false, true)?;
                } else {
                    self.navegar(self.activa, &url)?;
                    self.enfocar_pagina();
                }
            },
            "atras" => if let Some(w) = self.wv() { unsafe { w.GoBack()?; } },
            "adelante" => if let Some(w) = self.wv() { unsafe { w.GoForward()?; } },
            "detener" => if let Some(w) = self.wv() { unsafe { w.Stop()?; } },
            "recargar" => self.recargar()?,
            "imprimir" => if let Some(w) = self.wv() { unsafe { w.cast::<ICoreWebView2_16>()?.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER)?; } },
            "video" => if let Some(w) = self.wv() {
                let n = v["id"].clone();
                return unsafe { w.ExecuteScript(VIDEO, &ExecuteScriptCompletedHandler::create(Box::new(move |_, s| {
                    // Lo que dice la página no es de fiar: solo pasan números.
                    let v: Value = serde_json::from_str(&s).unwrap_or_default();
                    let medidas: Option<(u32, u32)> = serde_json::from_value(v["medidas"].clone()).ok();
                    let mut calidades: Vec<u32> = serde_json::from_value(v["calidades"].clone()).unwrap_or_default();
                    calidades.truncate(20);
                    encolar(Msg::Respuesta(json!({"id": n, "resultado": {"medidas": medidas, "calidades": calidades, "visto": v["visto"].as_u64()}})));
                    Ok(())
                }))) };
            },
            "sugerir" => r = self.sugerir(a[0].as_str().unwrap_or("")),
            "encima" => {
                self.encima = a[0].as_array().into_iter().flatten().map(|q| {
                    let n = |i: usize| q[i].as_f64().unwrap_or(0.0).round() as i32;
                    RECT { left: n(0), top: n(1), right: n(2), bottom: n(3) }
                }).collect();
                self.acomodar();
            }
            "franja" => { self.franja = a[0].as_bool() == Some(true); self.acomodar(); }
            "enfocarPagina" => self.enfocar_pagina(),
            "proteccion" => {
                let sitio = sitio_de(self.act().map_or("", |p| &p.url));
                if !sitio.is_empty() {
                    let c = comun();
                    let mut p = c.privacidad.borrow_mut();
                    if !p.excepciones.remove(&sitio) { p.excepciones.insert(sitio); }
                    self.ajustes["excepciones"] = p.excepciones.iter().cloned().collect();
                    drop(p);
                    self.sucio.set(true);
                    self.renovar_guiones()?;
                    self.recargar()?;
                }
            }
            "historial" => {
                let q = a[0].as_str().unwrap_or("").to_lowercase();
                r = self.historial.as_array().into_iter().flatten().rev().filter(|h| {
                    let donde = format!("{} {}", h["url"].as_str().unwrap_or(""), h["titulo"].as_str().unwrap_or("")).to_lowercase();
                    q.split_whitespace().all(|w| donde.contains(w))
                }).take(200).cloned().collect();
            }
            "borrarDatos" => {
                self.historial = json!([]);
                self.cerradas.clear();
                self.sucio.set(true);
                if let Some(w) = self.pestanas.iter().find(|p| !p.privada && p.vista.is_some()).and_then(|p| p.vista.as_ref()) {
                    unsafe { w.wv.cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile2>()?
                        .ClearBrowsingDataAll(&ClearBrowsingDataCompletedHandler::create(Box::new(|r| r)))?; }
                    r = true.into();
                } else { r = false.into(); }
            }
            "calidad" => {
                let alto = a[0].as_u64().unwrap_or(0).min(9999) as u32;
                comun().calidad.set(alto);
                self.ajustes["calidad"] = alto.into();
                self.sucio.set(true);
                self.renovar_guiones()?;
                // Netflix lee las calidades al abrir el título, y sigue desde donde iba.
                self.recargar()?;
            }
            "ajuste" => {
                let valor = a[1].as_str().unwrap_or("");
                let vale = match a[0].as_str() {
                    Some("buscador") => urls::BUSCADORES.iter().any(|b| b.0 == valor),
                    Some("tema") => ["system", "light", "dark"].contains(&valor),
                    _ => false,
                };
                if vale {
                    self.ajustes[a[0].as_str().unwrap_or("")] = valor.into();
                    self.sucio.set(true);
                    self.pintar();
                }
            }
            "ventana" => unsafe {
                let w = Some(self.ventana);
                let grande = IsZoomed(self.ventana).as_bool();
                match a[0].as_str() {
                    Some("minimizar") => PostMessageW(w, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0))?,
                    Some("maximizar") => PostMessageW(w, WM_SYSCOMMAND, WPARAM(if grande { SC_RESTORE } else { SC_MAXIMIZE } as usize), LPARAM(0))?,
                    Some("cerrar") => PostMessageW(w, WM_CLOSE, WPARAM(0), LPARAM(0))?,
                    Some("arrastrar") => {
                        ReleaseCapture()?;
                        let mut p = POINT::default();
                        GetCursorPos(&mut p)?;
                        PostMessageW(w, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(((p.y << 16) | (p.x & 0xffff)) as isize))?;
                    }
                    _ => {}
                }
            },
            otra => eprintln!("Orden desconocida: {otra}"),
        }
        self.enviar(&json!({"id": v["id"], "resultado": r}));
        Ok(())
    }

    fn renovar_guiones(&self) -> Result<()> {
        self.pestanas.iter().filter_map(|p| Some((p.vista.as_ref()?, &p.rapido))).try_for_each(|(v, r)| poner_guion(&v.wv, r))
    }

    fn recargar(&mut self) -> Result<()> {
        let Some(p) = self.act() else { return Ok(()) };
        if !p.error.is_null() {
            let url = p.url.clone();
            return self.navegar(self.activa, &url);
        }
        if let Some(w) = self.wv() { unsafe { w.Reload()?; } }
        Ok(())
    }
}

// ---------- Eventos de cada página ----------

fn atajos_de(ctl: &ICoreWebView2Controller) -> Result<()> {
    let mut t = 0i64;
    unsafe {
        ctl.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(Box::new(|_, a| {
            let Some(a) = a else { return Ok(()) };
            let (mut tipo, mut vk) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0u32);
            a.KeyEventKind(&mut tipo)?;
            a.VirtualKey(&mut vk)?;
            if tipo != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && tipo != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN { return Ok(()); }
            let abajo = |k: VIRTUAL_KEY| GetKeyState(i32::from(k.0)) < 0;
            if let Some(x) = atajo(vk, abajo(VK_CONTROL), abajo(VK_SHIFT), abajo(VK_MENU)) {
                a.SetHandled(true)?;
                encolar(Msg::Atajo(x));
            }
            Ok(())
        })), &mut t)
    }
}

fn tipo_de(c: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match c {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "sub_frame",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT => "csp_report",
        _ => "other",
    }
}

const GUION_PAGINA: &str = "try{Object.defineProperty(Navigator.prototype,'globalPrivacyControl',{get:()=>true,configurable:true})}catch{}";

/// Registra el código que quita los anuncios de los videos, en lugar del anterior si lo había.
fn poner_guion(wv: &ICoreWebView2, rapido: &Rc<Rapido>) -> Result<()> {
    let c = comun();
    let js = format!("{}\n(()=>{{const LIMITE={};\n{}\n}})();", c.privacidad.borrow().guion_video(), c.calidad.get(), include_str!("../recursos/netflix.js"));
    let anterior = rapido.guion.take();
    let r = rapido.clone();
    unsafe {
        if !anterior.is_empty() { wv.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(anterior))?; }
        wv.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(js), &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, id| {
            r.guion.replace(id);
            Ok(())
        })))
    }
}

fn conectar(id: u32, ctl: &ICoreWebView2Controller, wv: &ICoreWebView2, env: Option<&ICoreWebView2Environment>, rapido: Rc<Rapido>) -> Result<()> {
    let mut t = 0i64;
    let t = &mut t;
    unsafe {
        let s = wv.Settings()?;
        s.SetIsStatusBarEnabled(true)?;
        s.SetIsBuiltInErrorPageEnabled(false)?;
        s.SetIsWebMessageEnabled(false)?;
        s.SetAreHostObjectsAllowed(false)?;
        // El autocompletado de formularios de Edge queda apagado.
        let s4 = s.cast::<ICoreWebView2Settings4>()?;
        s4.SetIsGeneralAutofillEnabled(false)?;
        s4.SetIsPasswordAutosaveEnabled(false)?;
        // La prevención de Edge se apaga: solo conoce algunos rastreadores, no bloquea las demás cookies de
        // terceros y se adelanta a nuestro bloqueo, con lo que el escudo no podría contar ni exceptuar sitios.
        wv.cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile3>()?
            .SetPreferredTrackingPreventionLevel(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE)?;
        // Segunda barrera para las cookies de terceros, por si una versión futura del motor quita SIN_COOKIES_AJENAS.
        // Sin los límites en 0, el motor retiene hasta 200 MB de lo descargado en cada pestaña.
        wv.CallDevToolsProtocolMethod(w!("Network.enable"), w!("{\"maxTotalBufferSize\":0,\"maxResourceBufferSize\":0}"), None)?;
        wv.CallDevToolsProtocolMethod(w!("Network.setCookieControls"), w!("{\"enableThirdPartyCookieRestriction\":true}"), None)?;
        wv.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(GUION_PAGINA), None)?;
        poner_guion(wv, &rapido)?;
        atajos_de(ctl)?;
        ctl.add_GotFocus(&FocusChangedEventHandler::create(Box::new(|_, _| { encolar(Msg::FocoPagina); Ok(()) })), t)?;

        // Navegación: limpiar enlaces y pasar a HTTPS.
        let r = rapido.clone();
        wv.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, a| {
            let Some(a) = a else { return Ok(()) };
            let url = texto(|s| a.Uri(s));
            let con_datos = a.RequestHeaders().is_ok_and(|h| si(|b| h.Contains(w!("Content-Type"), b)));
            if !con_datos && url.starts_with("http") {
                let limpia = urls::limpiar_url(&url);
                let mut destino = limpia.clone();
                if let Ok(mut u) = url::Url::parse(&limpia)
                    && u.scheme() == "http" && u.port().is_none()
                    && u.host_str().is_some_and(|h| !urls::es_local(h) && !comun().privacidad.borrow().sin_https.contains(&h.to_lowercase()))
                    && u.set_scheme("https").is_ok() { destino = u.into(); }
                if destino != url {
                    a.SetCancel(true)?;
                    let original = (destino != limpia).then_some(limpia);
                    encolar(Msg::Reenviar(id, destino, original));
                    return Ok(());
                }
            }
            r.pedida.replace(url.clone());
            let mut carga = 0u64;
            a.NavigationId(&mut carga)?;
            encolar(Msg::Empieza(id, url, carga));
            Ok(())
        })), t)?;

        // Cada petición: bloquear o dejar pasar.
        let r = rapido.clone();
        let env = env.cloned();
        wv.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
            w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)?;
        wv.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
            let (Some(a), Some(env)) = (a, &env) else { return Ok(()) };
            let q = a.Request()?;
            let url = texto(|s| q.Uri(s));
            if !url.starts_with("http") && !url.starts_with("ws") { return Ok(()); }
            let h = q.Headers()?;
            let mut tipo = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
            a.ResourceContext(&mut tipo)?;
            let principal = tipo == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT && url == *r.pedida.borrow();
            if !principal {
                let pagina = r.pagina.borrow();
                let origen = texto(|s| h.GetHeader(w!("Referer"), s));
                let fallo = comun().privacidad.borrow().revisar(&url, &pagina, &origen, tipo_de(tipo));
                if fallo != Fallo::Pasa { encolar(Msg::Bloqueo(id, sitio_de(&url))); }
                match fallo {
                    Fallo::Pasa => {}
                    Fallo::Bloquea => return a.SetResponse(&env.CreateWebResourceResponse(None, 403, w!("Bloqueado"), w!(""))?),
                    Fallo::Reemplaza(tipo, datos) => {
                        let flujo = SHCreateMemStream(Some(&datos));
                        let cabeceras = HSTRING::from(format!("Content-Type: {tipo}\r\nAccess-Control-Allow-Origin: *"));
                        return a.SetResponse(&env.CreateWebResourceResponse(flujo.as_ref(), 200, w!("OK"), &cabeceras)?);
                    }
                }
            }
            h.SetHeader(w!("Sec-GPC"), w!("1"))?;
            h.SetHeader(w!("DNT"), w!("1"))
        })), t)?;

        wv.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |_, a| {
            encolar(Msg::Direccion(id, a.is_some_and(|a| si(|b| a.IsNewDocument(b)))));
            Ok(())
        })), t)?;
        wv.add_ContentLoading(&ContentLoadingEventHandler::create(Box::new(move |w, _| {
            let Some(w) = w else { return Ok(()) };
            let url = texto(|s| w.Source(s));
            let css = comun().privacidad.borrow().cosmetica(&url);
            if let Some(css) = css {
                let js = format!("(()=>{{const s=new CSSStyleSheet();for(const r of {}.split('\\n'))try{{r&&s.insertRule(r)}}catch{{}};document.adoptedStyleSheets.push(s)}})()", Value::from(css));
                w.ExecuteScript(&HSTRING::from(js), None)?;
            }
            Ok(())
        })), t)?;
        wv.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, a| {
            let Some(a) = a else { return Ok(()) };
            let (mut e, mut http) = (COREWEBVIEW2_WEB_ERROR_STATUS::default(), 0i32);
            a.WebErrorStatus(&mut e)?;
            a.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?.HttpStatusCode(&mut http)?;
            let mut carga = 0u64;
            a.NavigationId(&mut carga)?;
            encolar(Msg::Termina(id, carga, si(|b| a.IsSuccess(b)), e, http));
            Ok(())
        })), t)?;
        wv.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(move |_, _| { encolar(Msg::Titulo(id)); Ok(()) })), t)?;
        wv.add_HistoryChanged(&HistoryChangedEventHandler::create(Box::new(|_, _| { encolar(Msg::Refrescar); Ok(()) })), t)?;
        wv.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, a| {
            let mut k = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(a) = a { a.ProcessFailedKind(&mut k)?; }
            if k == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED { encolar(Msg::Caida(id)); }
            Ok(())
        })), t)?;
        wv.add_WindowCloseRequested(&WindowCloseRequestedEventHandler::create(Box::new(move |_, _| { encolar(Msg::Cerrar(id)); Ok(()) })), t)?;
        wv.add_ContainsFullScreenElementChanged(&ContainsFullScreenElementChangedEventHandler::create(Box::new(move |_, _| { encolar(Msg::PantallaCompleta(id)); Ok(()) })), t)?;
        wv.cast::<ICoreWebView2_8>()?.add_IsDocumentPlayingAudioChanged(&IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |_, _| { encolar(Msg::Audio(id)); Ok(()) })), t)?;
        wv.cast::<ICoreWebView2_15>()?.add_FaviconChanged(&FaviconChangedEventHandler::create(Box::new(move |w, _| {
            let Some(w) = w else { return Ok(()) };
            w.cast::<ICoreWebView2_15>()?.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &GetFaviconCompletedHandler::create(Box::new(move |r, f| {
                if let (Ok(()), Some(f)) = (r, f) {
                    let d = leer_flujo(&f, 60_000);
                    encolar(Msg::Icono(id, if d.is_empty() || d.len() > 60_000 { String::new() } else { format!("data:image/png;base64,{}", BASE64_STANDARD.encode(&d)) }));
                }
                Ok(())
            })))
        })), t)?;
        wv.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |_, a| {
            let Some(a) = a else { return Ok(()) };
            if si(|b| a.IsUserInitiated(b)) {
                let espera = a.GetDeferral()?;
                encolar(Msg::Emergente(id, (a, espera)));
            } else {
                a.SetHandled(true)?;
                encolar(Msg::EmergenteBloqueada(texto(|s| a.Uri(s))));
            }
            Ok(())
        })), t)
    }
}

// ---------- Ventana ----------

fn crear_marco(padre: HWND) -> Result<HWND> {
    unsafe {
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("BrisaMarco"), None, WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN, 0, 0, 10, 10, Some(padre), None, None, None)
    }
}

extern "system" fn proceso(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let normal = || DefWindowProcW(h, m, wp, lp);
        if COMUN.with_borrow(|c| c.is_none()) { return normal(); }
        match m {
            WM_COLA => { procesar_cola(); LRESULT(0) }
            WM_FILTROS => {
                comun().privacidad.borrow_mut().cargar(&carpeta().join("filtros.bin"));
                encolar(Msg::Filtros);
                LRESULT(0)
            }
            WM_TIMER => { encolar(Msg::Inactivas); encolar(Msg::Salir); LRESULT(0) }
            WM_SIZE => { encolar(Msg::Acomodar); LRESULT(0) }
            WM_SETTINGCHANGE => { encolar(Msg::Tema); normal() }
            WM_DPICHANGED => {
                let r = *(lp.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let e = GetDpiForWindow(h).max(96) as i32;
                (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 480 * e / 96, y: 360 * e / 96 };
                LRESULT(0)
            }
            // Sin barra de título de Windows: se conservan los bordes laterales para cambiar el tamaño.
            WM_NCCALCSIZE if wp.0 != 0 && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 != 0 => {
                let p = lp.0 as *mut NCCALCSIZE_PARAMS;
                let arriba = (*p).rgrc[0].top;
                let r = normal();
                let dpi = GetDpiForWindow(h);
                let borde = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                (*p).rgrc[0].top = arriba + if IsZoomed(h).as_bool() { borde } else { 0 };
                r
            }
            WM_NCHITTEST => {
                let r = normal();
                // La franja libre sobre la interfaz sirve para estirar por arriba.
                if r.0 as u32 == HTCLIENT { LRESULT(HTTOP as isize) } else { r }
            }
            WM_ACTIVATE if wp.0 & 0xffff != 0 => normal(),
            WM_CLOSE => {
                encolar(Msg::Salir);
                procesar_cola();
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => { PostQuitMessage(0); LRESULT(0) }
            _ => normal(),
        }
    }
}

fn crear_ventana() -> Result<HWND> {
    unsafe {
        let modulo = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW_), lpszClassName: w!("BrisaMarco"), hInstance: modulo, ..Default::default() });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proceso), lpszClassName: w!("Brisa"), hInstance: modulo,
            hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default()
        });
        let e = f64::from(GetDpiForSystem()) / 96.0;
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("Brisa"), w!("Brisa"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT, (1280.0 * e) as i32, (820.0 * e) as i32, None, None, Some(modulo), None)
    }
}

fn poner_icono(ventana: HWND) {
    let ico: &[u8] = include_bytes!("../recursos/icono.ico");
    let n = |i: usize, largo: usize| ico[i..i + largo].iter().rev().fold(0usize, |t, b| t << 8 | usize::from(*b));
    // Cabecera de 6 bytes y luego una ficha de 16 por tamaño: ancho en el 0, largo en el 8, posición en el 12.
    for (cual, lado) in [(ICON_SMALL, 16), (ICON_BIG, 48)] {
        for f in (0..n(4, 2)).map(|i| 6 + 16 * i).filter(|f| n(*f, 1) == lado) {
            let datos = &ico[n(f + 12, 4)..][..n(f + 8, 4)];
            unsafe {
                if let Ok(i) = CreateIconFromResourceEx(datos, true, 0x0003_0000, lado as i32, lado as i32, LR_DEFAULTCOLOR) {
                    SendMessageW(ventana, WM_SETICON, Some(WPARAM(cual as usize)), Some(LPARAM(i.0 as isize)));
                }
            }
        }
    }
}

#[allow(non_snake_case)]
extern "system" fn DefWindowProcW_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn actualizar_filtros(ventana: HWND) {
    let ruta = carpeta().join("filtros.bin");
    let viejo = std::fs::metadata(&ruta).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|e| e.as_secs() > TRES_DIAS);
    if !viejo { return; }
    let ventana = ventana.0 as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(15));
        match privacidad::construir(&ruta, false) {
            Ok(_) => unsafe { let _ = PostMessageW(Some(HWND(ventana as *mut _)), WM_FILTROS, WPARAM(0), LPARAM(0)); },
            Err(e) => eprintln!("Filtros sin actualizar: {e}"),
        }
    });
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--filtros") {
        let destino = args.get(2).map_or("recursos/filtros.bin", String::as_str);
        if let Err(e) = privacidad::construir(Path::new(destino), true) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let _ = std::fs::create_dir_all(carpeta());
    let mut ajustes = json!({"buscador": "duckduckgo", "tema": "system", "excepciones": [], "bloqueados": 0});
    if let (Some(a), Value::Object(b)) = (ajustes.as_object_mut(), leer_json("ajustes.json", json!({}))) { a.extend(b); }
    let excepciones = ajustes["excepciones"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    let sesion = leer_json("sesion.json", json!({}));

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let ventana = crear_ventana()?;
    COMUN.set(Some(Rc::new(Comun {
        ventana: Cell::new(ventana),
        cola: RefCell::default(),
        privacidad: RefCell::new(Privacidad::nueva(&carpeta().join("filtros.bin"), excepciones)),
        calidad: Cell::new(ajustes["calidad"].as_u64().unwrap_or(0) as u32),
    })));

    let mut app = App {
        ventana, marco_ui: crear_marco(ventana)?, env: None, ui: None, ui_lista: false, pestanas: Vec::new(), activa: 0, siguiente: 1,
        cerradas: Vec::new(), encima: Vec::new(), franja: false, completa: false, lugar: WINDOWPLACEMENT::default(), ajustes,
        favoritos: leer_json("favoritos.json", json!([])), historial: leer_json("historial.json", json!([])), sucio: Cell::new(false),
        sueno: std::env::var("BRISA_SUENO").ok().and_then(|s| s.parse().ok()).unwrap_or(SUENO), ultimo: String::new(),
    };
    for p in sesion["pestanas"].as_array().into_iter().flatten() {
        let t = |k: &str| p[k].as_str().unwrap_or("").to_owned();
        app.pestanas.push(Pestana { id: app.siguiente, url: t("url"), titulo: t("titulo"), icono: t("icono"), ..Default::default() });
        app.siguiente += 1;
    }
    let cual = sesion["activa"].as_u64().unwrap_or(0) as usize;
    let pedidas: Vec<_> = args[1..].iter().filter(|a| a.starts_with("http://") || a.starts_with("https://")).collect();
    if let Some(p) = app.pestanas.get(cual) { app.activa = p.id; }
    for u in &pedidas { app.activa = app.nueva(u, false, true, false)?; }
    if app.pestanas.is_empty() { app.activa = app.nueva("", false, true, false)?; }
    app.pintar();
    APP.set(Some(app));

    let opciones = CoreWebView2EnvironmentOptions::default();
    // Las fallas del motor no se envían a Microsoft.
    unsafe { opciones.set_is_custom_crash_reporting_enabled(true); }
    let extra = std::env::var("BRISA_ARGS").unwrap_or_default();
    unsafe { opciones.set_additional_browser_arguments(format!("{SIN_COOKIES_AJENAS} {UN_PROCESO_POR_SITIO} --no-pings --disable-domain-reliability {extra}")); }
    let opciones: ICoreWebView2EnvironmentOptions = opciones.into();
    unsafe {
        let creado = CreateCoreWebView2EnvironmentWithOptions(None, &HSTRING::from(carpeta().join("motor").as_os_str()), &opciones,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|r, env| {
                if let (Ok(()), Some(env)) = (r, env) { encolar(Msg::Entorno(env)); }
                Ok(())
            })));
        if let Err(e) = creado {
            MessageBoxW(None, &HSTRING::from(format!("No se pudo iniciar WebView2.\n{e}")), w!("Brisa"), MB_ICONERROR);
            return Err(e);
        }
        // Recalcula el marco: al crear la ventana, `proceso` todavía no atendía WM_NCCALCSIZE.
        SetWindowPos(ventana, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)?;
        poner_icono(ventana);
        let _ = ShowWindow(ventana, SW_SHOWDEFAULT);
        // Los datos se guardan en tandas, cada 3 segundos si algo cambió.
        SetTimer(Some(ventana), 1, 3000, None);
        actualizar_filtros(ventana);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    APP.set(None);
    Ok(())
}
