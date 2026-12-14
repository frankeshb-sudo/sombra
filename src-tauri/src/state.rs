// Sombra - estado compartido: pestañas, estadísticas, registros, favoritos y ajustes.
// Copyright (C) 2026 Sombra contributors. Licencia GPL-3.0-or-later.

use crate::blocker::Blocker;
use crate::tor::Tor;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, EventTarget};
use tokio::sync::oneshot;

#[derive(Default)]
pub struct Stats {
    pub ads: AtomicU64,
    pub trackers: AtomicU64,
    pub leaks_blocked: AtomicU64,
    pub page_blocked: AtomicU64,
    pub connections: AtomicU64,
}

#[derive(Clone, Serialize, PartialEq)]
pub struct TabInfo {
    pub id: u32,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub has_view: bool,
    /// Modo solo HTTPS: la web no tiene versión cifrada y se muestra el aviso en lugar de abrirla.
    pub https_warn: bool,
    /// Pestaña en modo Sombra (Tor, anti-huella, nada se guarda). Si no, modo normal: conexión
    /// directa, sesiones y cookies guardadas, para el día a día. Nunca comparten datos.
    pub private: bool,
    /// Icono de la web (PNG pequeño en "data:"), solo en memoria. Vacío si no tiene o es del
    /// modo Sombra (esas pestañas llevan la máscara).
    pub favicon: String,
    /// La web no se pudo abrir: motivo ("dns", "connect", "timeout", "offline", "tor"...) y
    /// Sombra muestra su propia página de error en lugar de la del motor. Vacío si no hay error.
    pub error: String,
    /// Web con un certificado no válido en esta pestaña (el motor mostró su aviso y puede que
    /// el usuario haya seguido): el candado no se pone verde para ella. Vacío si no hay.
    pub cert_bad: String,
}

#[derive(Default)]
pub struct Tabs {
    pub list: Vec<TabInfo>,
    pub active: Option<u32>,
    pub next: u32,
    /// Zona donde se dibuja la web (x, y, ancho, alto) en píxeles lógicos.
    pub rect: (f64, f64, f64, f64),
    /// Pestaña con un vídeo (o algo) a pantalla completa: ocupa toda la pantalla.
    pub fullscreen: Option<u32>,
    /// Pestañas cerradas, la última al final, para reabrirlas (Ctrl+Mayús+T). Solo en memoria:
    /// se pierden al cerrar Sombra y se borran con el limpiador.
    pub closed: Vec<ClosedTab>,
}

#[derive(Clone, Serialize)]
pub struct ClosedTab {
    pub url: String,
    pub title: String,
    pub private: bool,
    /// Sitio que tenía en la barra de pestañas.
    #[serde(skip)]
    pub pos: usize,
}

pub const MAX_CLOSED: usize = 25;

/// Pestañas normales abiertas al cerrar Sombra (session.json). Las del modo Sombra nunca.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Session {
    pub tabs: Vec<SessionTab>,
    /// Posición de la pestaña activa en `tabs`.
    pub active: Option<usize>,
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Debug)]
#[serde(default)]
pub struct SessionTab {
    pub url: String,
    pub title: String,
}

pub const MAX_SESSION: usize = 100;

/// Permiso que una web pidió en una pestaña normal y lo que contestó el usuario
/// (permissions.json). En el modo Sombra no se pide ni se guarda nada: todo se deniega.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct SitePerm {
    /// "https://web.es" (esquema, dominio y puerto).
    pub origin: String,
    /// "camera" | "microphone" | "geolocation" | "notifications"
    pub perm: String,
    pub allow: bool,
}

pub const PERMS: [&str; 4] = ["camera", "microphone", "geolocation", "notifications"];

/// Origen de una dirección (lo que identifica a la web en los permisos). Solo http(s).
pub fn origin_of(u: &str) -> Option<String> {
    let u = url::Url::parse(u).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let o = u.origin().ascii_serialization();
    (o != "null").then_some(o)
}

/// Sesión a partir de la lista de pestañas: solo las normales con una web abierta.
pub fn session_of(list: &[TabInfo], active: Option<u32>) -> Session {
    let normal: Vec<&TabInfo> = list
        .iter()
        .filter(|x| !x.private && (x.url.starts_with("https://") || x.url.starts_with("http://")))
        .take(MAX_SESSION)
        .collect();
    Session {
        active: active.and_then(|a| normal.iter().position(|x| x.id == a)),
        tabs: normal.iter().map(|x| SessionTab { url: x.url.clone(), title: x.title.clone() }).collect(),
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub folder: String,
}

/// Una IA de confianza: su nombre (cabecera X-Sombra-Client) y la huella SHA-256 (hex) de su clave.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrustedAi {
    pub name: String,
    pub key_sha256: String,
    /// Webs exactas (como login.live.com) en las que esta IA puede escribir una contraseña en
    /// «modo clave». Las pone el dueño en settings.json, no la IA: así una IA engañada por una
    /// web no puede escribir tu contraseña en otra. Vacía = en ninguna.
    pub password_hosts: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub control_enabled: bool,
    pub blocking_enabled: bool,
    pub country: Option<String>,
    /// Buscador: URL donde `%s` es el texto buscado.
    pub search: String,
    /// "auto" (idioma del sistema) o un código: es, en, fr...
    pub language: String,
    /// "dark" | "light" | "system"
    pub theme: String,
    /// violet | blue | green | pink | orange
    pub accent: String,
    pub font_size: u8,
    pub compact: bool,
    pub show_bookmarks: bool,
    /// "off" (no se guarda) | "session" (solo mientras Sombra está abierto) | "save" (se guarda en el equipo)
    pub history_mode: String,
    /// Borrar historial al cerrar Sombra (la caché y las cookies se borran siempre).
    pub clean_on_exit: bool,
    /// Guardar también las páginas de resultados de búsqueda en el historial.
    pub history_searches: bool,
    /// Minutos sin usar antes de bloquear las contraseñas (0 = nunca).
    pub vault_lock_min: u32,
    /// Protección reforzada contra la huella digital: las webs ven idioma inglés, hora UTC y
    /// un tamaño de ventana redondeado (como Tor Browser).
    pub fp_strict: bool,
    /// Nivel de seguridad, como Tor Browser: 0 normal, 1 más seguro, 2 el más seguro.
    pub security_level: u8,
    /// Webs (dominios) donde el usuario permite JavaScript aunque el nivel lo bloquee. El nivel
    /// solo se aplica en modo Sombra, así que son webs del modo Sombra: solo en memoria, nunca
    /// en el disco (y una lista guardada por una versión anterior se ignora).
    #[serde(skip)]
    pub js_allow: Vec<String>,
    /// Modo solo HTTPS (como Tor Browser): las webs http se abren por https; si no tienen
    /// versión cifrada, Sombra avisa antes de abrirlas sin cifrar.
    pub https_only: bool,
    /// Las pestañas nuevas se abren en modo Sombra (si no, en modo normal).
    pub default_private: bool,
    /// Modo normal: DNS seguro (cifrado, ver doh.rs) en vez del DNS del sistema.
    pub secure_dns: bool,
    /// Bloquear las cookies de terceros (Linux) / prevención de seguimiento estricta (Windows).
    pub block_3p_cookies: bool,
    /// Al abrir Sombra, recuperar las pestañas normales que había al cerrar.
    pub restore_session: bool,
    /// IAs que no tienen que pedir permiso al abrir Sombra si traen su clave (cabecera X-Sombra-Client-Key).
    /// Sin botón en la interfaz: la registra la propia IA (Iris) con Sombra cerrada. Aquí solo va la huella
    /// SHA-256 de la clave, nunca la clave. «Cortar IA» la vacía. (La lista antigua ai_trusted, solo con
    /// nombres, se ignora: no basta con decir un nombre.)
    pub ai_trusted_keys: Vec<TrustedAi>,
    /// Versión de los ajustes (para cambios de valores por defecto en ajustes ya guardados).
    /// Falta en los archivos antiguos: entonces vale 0.
    #[serde(default)]
    pub version: u32,
}

/// Versión actual de los ajustes. 1: el historial del modo normal se guarda por defecto.
pub const SETTINGS_VERSION: u32 = 1;

/// DuckDuckGo por su dirección dentro de la red Tor: ni el buscador ni ningún
/// nodo de salida ven quién busca.
pub const DDG_CLEARNET: &str = "https://duckduckgo.com/?q=%s";

pub const DDG_ONION: &str = "https://duckduckgogg42xjoc72x3sjasowoarfbgcmvfimaftt6twagswzczad.onion/?q=%s";

impl Settings {
    /// Pone al día unos ajustes guardados por una versión anterior. Devuelve si ha cambiado algo.
    pub fn migrate(&mut self) -> bool {
        if self.version >= SETTINGS_VERSION {
            return false;
        }
        // Antes de la versión 1, "solo mientras está abierto" era lo que venía por defecto;
        // ahora lo es guardar el historial. "No guardar nada" se respeta.
        if self.version < 1 && self.history_mode == "session" {
            self.history_mode = "save".into();
        }
        self.version = SETTINGS_VERSION;
        true
    }

    /// La URL es una búsqueda del buscador elegido, en cualquiera de los dos modos (en modo
    /// normal un buscador .onion se cambia por su versión de internet, ver search_for).
    pub fn is_search_url(&self, url: &str) -> bool {
        [self.search.clone(), self.search_for(false)].iter().any(|s| {
            let prefix = s.split("%s").next().unwrap_or(s);
            prefix.len() > 8 && url.starts_with(prefix)
        })
    }

    /// Buscador para cada modo. Un buscador .onion solo existe dentro de Tor: en modo normal
    /// se usa su versión de internet (DuckDuckGo).
    pub fn search_for(&self, private: bool) -> String {
        if !private && self.search.contains(".onion") {
            DDG_CLEARNET.into()
        } else {
            self.search.clone()
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            control_enabled: false,
            blocking_enabled: true,
            country: None,
            search: DDG_ONION.into(),
            language: "auto".into(),
            theme: "dark".into(),
            accent: "violet".into(),
            font_size: 13,
            compact: false,
            show_bookmarks: true,
            history_mode: "save".into(),
            clean_on_exit: false,
            history_searches: false,
            vault_lock_min: 15,
            fp_strict: true,
            security_level: 0,
            js_allow: Vec::new(),
            https_only: true,
            default_private: false,
            secure_dns: true,
            block_3p_cookies: true,
            restore_session: true,
            ai_trusted_keys: Vec::new(),
            version: SETTINGS_VERSION,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub time: u64,
}

const MAX_HISTORY: usize = 5000;

#[derive(Clone, Serialize)]
pub struct LogEntry {
    pub time: u64,
    pub kind: String,
    /// Código para traducir el mensaje en la interfaz (vacío = mostrar `message`).
    pub code: String,
    pub params: serde_json::Value,
    pub message: String,
}

pub struct Shared {
    pub tor: Arc<Tor>,
    blocker: RwLock<Option<Arc<Blocker>>>,
    pub blocking_enabled: AtomicBool,
    pub stats: Stats,
    pub tabs: Mutex<Tabs>,
    /// Descargas de esta sesión (solo en memoria).
    pub downloads: Mutex<Vec<crate::downloads::Download>>,
    top_hosts: RwLock<HashSet<String>>,
    /// Direcciones locales (router, localhost...) que el usuario ha abierto él mismo desde la
    /// interfaz (barra, favoritos, accesos). Una web no puede añadirlas abriendo una ventana.
    /// Solo en memoria.
    user_local: RwLock<HashMap<(String, u16), std::time::Instant>>,
    pub logs: Mutex<Vec<LogEntry>>,
    pub settings: Mutex<Settings>,
    pub bookmarks: Mutex<Vec<Bookmark>>,
    pub history: Mutex<Vec<HistoryEntry>>,
    approvals: Mutex<HashMap<u64, oneshot::Sender<bool>>>,
    /// Contraseñas que una IA necesita escribir: las escribe el usuario en Sombra (ver ask_password).
    pw_asks: Mutex<HashMap<u64, oneshot::Sender<zeroize::Zeroizing<String>>>>,
    /// Última vez que el usuario canceló una petición de contraseña (para no insistir en bucle).
    pw_cancel: Mutex<Option<std::time::Instant>>,
    /// Webs (en esta sesión de Sombra) que han dado un certificado no válido, aunque sea en una
    /// imagen o un recuadro: con ellas no se usa la bóveda ni se escriben contraseñas.
    pub cert_bad_hosts: Mutex<std::collections::HashSet<String>>,
    /// Webs de redes de anuncios pilladas por una regla propia de Sombra: se bloquea todo lo
    /// que pidan (imágenes, datos, más scripts) hasta cerrar Sombra.
    pub ad_hosts: Mutex<std::collections::HashSet<String>>,
    next_approval: AtomicU64,
    pub app: OnceLock<AppHandle>,
    pub data_dir: PathBuf,
    pub vault: crate::vault::Vault,
    /// Webs que el usuario ha decidido abrir sin cifrar (solo mientras Sombra está abierto):
    /// (modo Sombra, web exacta).
    pub http_ok: Mutex<HashSet<(bool, String)>>,
    /// Webs que ya sabemos que tienen https (solo mientras Sombra está abierto).
    pub https_known: Mutex<HashSet<String>>,
    /// AutoFirma: hasta cuándo y por qué puertos puede la web hablar con ella (ver start_afirma).
    afirma: Mutex<Option<(std::time::Instant, Vec<u16>)>>,
    /// Hay cambios del historial esperando a guardarse (ver save_history_soon).
    history_dirty: AtomicBool,
    /// Guardar y borrar el historial nunca a la vez: un guardado en marcha no puede volver a
    /// escribir lo que se acaba de borrar.
    history_io: Mutex<()>,
    /// Las pestañas han cambiado y la sesión está por guardar (ver save_session).
    pub session_dirty: AtomicBool,
    /// Permisos de las webs (cámara, micrófono, ubicación, notificaciones) en modo normal.
    pub site_perms: Mutex<Vec<SitePerm>>,
    /// Último motivo por el que no se pudo conectar con cada web (ver proxy), para explicarlo
    /// en la página de error. Solo en memoria y solo unos segundos.
    net_fail: Mutex<HashMap<String, (&'static str, std::time::Instant)>>,
    /// Modo pruebas (Burp Suite): adónde salen las pestañas normales. Solo en memoria: al
    /// cerrar Sombra se apaga. Ver burp.rs.
    pub burp: Mutex<Option<crate::burp::Burp>>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Shared {
    pub fn new(data_dir: PathBuf) -> Arc<Self> {
        let mut settings: Settings = read_json(&data_dir.join("settings.json")).unwrap_or_default();
        let migrated = settings.migrate();
        crate::doh::ENABLED.store(settings.secure_dns, std::sync::atomic::Ordering::Relaxed);
        let bookmarks: Vec<Bookmark> = read_json(&data_dir.join("bookmarks.json")).unwrap_or_default();
        let site_perms: Vec<SitePerm> = read_json(&data_dir.join("permissions.json")).unwrap_or_default();
        let history: Vec<HistoryEntry> = if settings.history_mode == "save" {
            read_json(&data_dir.join("history.json")).unwrap_or_default()
        } else {
            let _ = std::fs::remove_file(data_dir.join("history.json"));
            Vec::new()
        };
        let sh = Arc::new(Self {
            history: Mutex::new(history),
            tor: Tor::new(),
            blocker: RwLock::new(None),
            blocking_enabled: AtomicBool::new(settings.blocking_enabled),
            stats: Stats::default(),
            tabs: Mutex::new(Tabs { next: 1, ..Default::default() }),
            downloads: Mutex::new(Vec::new()),
            top_hosts: RwLock::new(HashSet::new()),
            user_local: RwLock::new(HashMap::new()),
            logs: Mutex::new(Vec::new()),
            settings: Mutex::new(settings),
            bookmarks: Mutex::new(bookmarks),
            approvals: Mutex::new(HashMap::new()),
            pw_asks: Mutex::new(HashMap::new()),
            pw_cancel: Mutex::new(None),
            cert_bad_hosts: Mutex::new(Default::default()),
            ad_hosts: Mutex::new(Default::default()),
            next_approval: AtomicU64::new(1),
            app: OnceLock::new(),
            vault: crate::vault::Vault::new(&data_dir),
            data_dir,
            http_ok: Mutex::new(HashSet::new()),
            https_known: Mutex::new(HashSet::new()),
            afirma: Mutex::new(None),
            history_dirty: AtomicBool::new(false),
            history_io: Mutex::new(()),
            session_dirty: AtomicBool::new(false),
            site_perms: Mutex::new(site_perms),
            net_fail: Mutex::new(HashMap::new()),
            burp: Mutex::new(None),
        });
        if migrated {
            sh.save_settings();
        }
        sh
    }

    /// Una pestaña normal ha abierto AutoFirma: durante 10 minutos la web puede hablar con
    /// ella en este mismo PC (127.0.0.1), solo por los puertos que van en el propio enlace
    /// (afirma://websocket?ports=50123,51234,... o afirma://service?ports=...). Fuera de eso,
    /// ninguna web llega a este PC. Sin puertos en el enlace (modo por servidor), nada se abre.
    pub fn start_afirma(&self, uri: &str) {
        let new: Vec<u16> = url::Url::parse(uri)
            .ok()
            .and_then(|u| u.query_pairs().find(|(k, _)| k == "ports").map(|(_, v)| v.split(',').filter_map(|p| p.trim().parse().ok()).collect()))
            .unwrap_or_default();
        let mut new: Vec<u16> = new.into_iter().filter(|p| *p >= 1024).take(8).collect();
        if new.is_empty() {
            return;
        }
        let mut g = self.afirma.lock();
        // Se conservan los puertos de un intento anterior aún vigente (AutoFirma reintenta con
        // puertos nuevos), como mucho 12.
        if let Some((_, old)) = g.as_ref().filter(|(t, _)| std::time::Instant::now() < *t) {
            for p in old {
                if !new.contains(p) && new.len() < 12 {
                    new.push(*p);
                }
            }
        }
        *g = Some((std::time::Instant::now() + Duration::from_secs(600), new));
    }

    pub fn afirma_port(&self, port: u16) -> bool {
        self.afirma.lock().as_ref().is_some_and(|(t, ps)| std::time::Instant::now() < *t && ps.contains(&port))
    }

    pub fn blocker(&self) -> Option<Arc<Blocker>> {
        self.blocker.read().clone()
    }

    pub fn set_blocker(&self, b: Blocker) {
        *self.blocker.write() = Some(Arc::new(b));
    }

    /// ¿Ha aceptado el usuario abrir esta web (o su dominio) sin cifrar?
    /// Solo esa web (con o sin «www.») y en el mismo modo: nunca sus subdominios ni el
    /// resto de un dominio (aceptar `www.com` no abre todo `.com`).
    pub fn http_allowed(&self, host: &str, private: bool) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        // «www.» se ignora solo si lo que queda sigue siendo una web (con punto): www.com ≠ com.
        let bare = |h: &str| -> String { h.strip_prefix("www.").filter(|r| r.contains('.')).unwrap_or(h).to_string() };
        self.http_ok.lock().iter().any(|(p, a)| *p == private && (a == &host || bare(a) == bare(&host)))
    }

    /// Hosts de las webs abiertas en las pestañas: nunca se bloquean.
    pub fn is_top_level_host(&self, host: &str) -> bool {
        self.top_hosts.read().contains(host)
    }

    /// Se puede llegar a esta dirección local y puerto: la has abierto tú y sigue abierta en una
    /// pestaña. Solo ese puerto: abrir localhost:3000 no deja a las webs llegar a localhost:5432.
    pub fn local_opened_by_user(&self, host: &str, port: u16) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.user_local.read().contains_key(&(host.clone(), port)) && self.top_hosts.read().contains(&host)
    }

    /// El usuario abre esta URL desde la interfaz: si es una dirección local, queda permitida
    /// en su puerto (sin puerto escrito: 80 y 443, porque Sombra prueba https y el router
    /// puede pasar a http).
    pub fn user_opens(&self, url: &str) {
        let Ok(u) = url::Url::parse(url) else { return };
        let Some(h) = u.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase()) else { return };
        if !crate::proxy::is_local(&h) {
            return;
        }
        let ports: Vec<u16> = match u.port() {
            Some(p) => vec![p],
            None => vec![80, 443],
        };
        let now = std::time::Instant::now();
        let mut g = self.user_local.write();
        for p in ports {
            g.insert((h.clone(), p), now);
        }
    }

    pub fn refresh_top_hosts(&self) {
        let set: HashSet<String> = self
            .tabs
            .lock()
            .list
            .iter()
            .filter_map(|t| url::Url::parse(&t.url).ok().and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase())))
            .collect();
        // Una dirección local deja de estar permitida al cerrar su última pestaña: después, una
        // web no puede volver a llevarte a ella con una redirección. (Margen de 30 s para la que
        // acabas de abrir y aún no ha llegado a su pestaña.)
        self.user_local.write().retain(|(h, _), t| set.contains(h) || t.elapsed() < Duration::from_secs(30));
        *self.top_hosts.write() = set;
    }

    pub fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) {
        if let Some(app) = self.app.get() {
            let _ = app.emit_to(EventTarget::webview("ui"), event, payload);
        }
    }

    /// Registro traducible: `code` + `params` se traducen en la interfaz; `message` es el texto de reserva.
    pub fn log_code(&self, kind: &str, code: &str, params: serde_json::Value, message: String) {
        let e = LogEntry { time: now(), kind: kind.into(), code: code.into(), params, message };
        self.store_log(e.clone());
        if kind == "intruso" {
            self.emit("intruder", e);
        }
    }

    fn store_log(&self, e: LogEntry) {
        {
            let mut l = self.logs.lock();
            l.push(e.clone());
            let n = l.len();
            if n > 500 {
                l.drain(0..n - 500);
            }
        }
        self.emit("log", e);
    }

    // ---------- Historial ----------

    pub fn add_history(self: &Arc<Self>, url: &str, title: &str) {
        let (mode, skip_search) = {
            let s = self.settings.lock();
            (s.history_mode.clone(), !s.history_searches && s.is_search_url(url))
        };
        if mode == "off" || skip_search || !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        {
            let mut h = self.history.lock();
            if let Some(last) = h.last_mut() {
                if last.url == url {
                    last.time = now();
                    if !title.is_empty() {
                        last.title = title.to_string();
                    }
                    drop(h);
                    self.save_history_as(&mode);
                    return;
                }
            }
            h.push(HistoryEntry { url: url.into(), title: title.into(), time: now() });
            let n = h.len();
            if n > MAX_HISTORY {
                h.drain(0..n - MAX_HISTORY);
            }
        }
        self.save_history_as(&mode);
    }

    /// Guarda solo si el modo leído al principio era "save" Y sigue siéndolo
    /// (evita escribir en disco si el usuario acaba de desactivar el guardado).
    fn save_history_as(self: &Arc<Self>, mode_at_start: &str) {
        if mode_at_start == "save" {
            self.save_history_soon();
        }
    }

    /// Guarda el historial dentro de unos segundos, fuera del hilo de la interfaz: varias
    /// páginas seguidas se guardan de una vez (el archivo puede tener miles de entradas).
    /// Lo que quede pendiente se guarda al cerrar Sombra (save_history_pending).
    fn save_history_soon(self: &Arc<Self>) {
        if self.history_dirty.swap(true, Ordering::SeqCst) {
            return;
        }
        let sh = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            let _ = tauri::async_runtime::spawn_blocking(move || {
                if sh.history_dirty.swap(false, Ordering::SeqCst) {
                    sh.save_history_if_needed();
                }
            })
            .await;
        });
    }

    /// Al cerrar: guarda lo que estaba esperando.
    pub fn save_history_pending(&self) {
        if self.history_dirty.swap(false, Ordering::SeqCst) {
            self.save_history_if_needed();
        }
    }

    pub fn set_history_title(self: &Arc<Self>, url: &str, title: &str) {
        if title.trim().is_empty() {
            return;
        }
        let changed = {
            let mut h = self.history.lock();
            match h.iter_mut().rev().take(300).find(|e| e.url == url) {
                Some(e) if e.title != title => {
                    e.title = title.to_string();
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.save_history_soon();
        }
    }

    pub fn save_history_if_needed(&self) {
        let _io = self.history_io.lock();
        if self.settings.lock().history_mode == "save" {
            let h = self.history.lock().clone();
            write_json(&self.data_dir.join("history.json"), &h);
        }
    }

    // ---------- Sesión (pestañas al cerrar) ----------

    /// Se guarda la sesión si está activado y el usuario no ha pedido "no guardar nada" ni
    /// "borrar al cerrar" (sería guardar en otro archivo lo que quiere que no quede).
    fn session_wanted(&self) -> bool {
        let s = self.settings.lock();
        s.restore_session && s.history_mode != "off" && !s.clean_on_exit
    }

    /// Guarda las pestañas normales abiertas (o borra el archivo si no se quiere guardar).
    pub fn save_session(&self) {
        let _io = self.history_io.lock();
        let p = self.data_dir.join("session.json");
        if !self.session_wanted() {
            let _ = std::fs::remove_file(p);
            return;
        }
        let s = {
            let t = self.tabs.lock();
            session_of(&t.list, t.active)
        };
        write_json(&p, &s);
    }

    /// La sesión guardada al cerrar la última vez (vacía si no hay o no se quiere).
    pub fn take_session(&self) -> Session {
        let p = self.data_dir.join("session.json");
        if !self.session_wanted() {
            let _ = std::fs::remove_file(p);
            return Session::default();
        }
        let mut s: Session = read_json(&p).unwrap_or_default();
        s.tabs.retain(|t| t.url.starts_with("https://") || t.url.starts_with("http://"));
        s.tabs.truncate(MAX_SESSION);
        s
    }

    pub fn clear_session(&self) {
        let _io = self.history_io.lock();
        let _ = std::fs::remove_file(self.data_dir.join("session.json"));
    }

    pub fn clear_history(&self) {
        let _io = self.history_io.lock();
        self.history_dirty.store(false, Ordering::SeqCst);
        self.history.lock().clear();
        let _ = std::fs::remove_file(self.data_dir.join("history.json"));
    }

    fn push_log(&self, kind: &str, message: String) {
        let e = LogEntry { time: now(), kind: kind.into(), code: String::new(), params: serde_json::Value::Null, message };
        self.store_log(e);
    }

    /// Evento de seguridad traducible.
    pub fn sec(&self, code: &str, params: serde_json::Value, fallback: String) {
        self.log_code("seguridad", code, params, fallback);
    }

    /// Alerta de intrusión traducible (se muestra también como aviso).
    pub fn intruder(&self, code: &str, params: serde_json::Value, fallback: String) {
        self.log_code("intruso", code, params, fallback);
    }

    pub fn log_ai(&self, message: String) {
        self.push_log("ia", message);
    }

    pub fn save_settings(&self) {
        let s = self.settings.lock().clone();
        write_json(&self.data_dir.join("settings.json"), &s);
    }

    pub fn save_bookmarks(&self) {
        let b = self.bookmarks.lock().clone();
        write_json(&self.data_dir.join("bookmarks.json"), &b);
    }

    /// Pide permiso al usuario en la interfaz. Si no contesta en 2 minutos, se deniega.
    /// `kind` + `params` se traducen en la interfaz; `message` es el texto de reserva.
    pub async fn ask_user(&self, kind: &str, params: serde_json::Value, message: String) -> bool {
        let id = self.next_approval.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.approvals.lock().insert(id, tx);
        self.emit("approval", serde_json::json!({ "id": id, "kind": kind, "params": params, "message": message }));
        if let Some(app) = self.app.get() {
            use tauri::Manager;
            if let Some(w) = app.get_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }
        let res = tokio::time::timeout(Duration::from_secs(120), rx).await;
        self.approvals.lock().remove(&id);
        let ok = matches!(res, Ok(Ok(true)));
        self.emit("approval-closed", id);
        ok
    }

    /// Como ask_user, pero distingue "no ha contestado" (None) de "no".
    pub async fn ask_user_answer(&self, kind: &str, params: serde_json::Value, message: String) -> Option<bool> {
        let id = self.next_approval.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.approvals.lock().insert(id, tx);
        self.emit("approval", serde_json::json!({ "id": id, "kind": kind, "params": params, "message": message }));
        let res = tokio::time::timeout(Duration::from_secs(120), rx).await;
        self.approvals.lock().remove(&id);
        self.emit("approval-closed", id);
        res.ok().and_then(|r| r.ok())
    }

    // ---------- Fallos de conexión (página de error) ----------

    pub fn note_net_fail(&self, host: &str, why: &'static str) {
        let mut m = self.net_fail.lock();
        if m.len() > 200 {
            m.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(60));
        }
        m.insert(host.trim_end_matches('.').to_ascii_lowercase(), (why, std::time::Instant::now()));
    }

    /// Por qué falló hace un momento la conexión con `host` (si lo sabe el proxy). Se consume:
    /// un fallo viejo (de una imagen, de otra visita) no explica el siguiente.
    pub fn net_fail_reason(&self, host: &str) -> Option<&'static str> {
        let mut m = self.net_fail.lock();
        m.remove(&host.trim_end_matches('.').to_ascii_lowercase()).filter(|(_, t)| t.elapsed() < Duration::from_secs(20)).map(|(w, _)| w)
    }

    // ---------- Permisos de las webs ----------

    pub fn site_perm(&self, origin: &str, perm: &str) -> Option<bool> {
        self.site_perms.lock().iter().find(|p| p.origin == origin && p.perm == perm).map(|p| p.allow)
    }

    fn save_site_perms(&self) {
        let l = self.site_perms.lock().clone();
        write_json(&self.data_dir.join("permissions.json"), &l);
    }

    pub fn set_site_perm(&self, origin: &str, perm: &str, allow: bool) {
        {
            let mut l = self.site_perms.lock();
            l.retain(|p| !(p.origin == origin && p.perm == perm));
            l.push(SitePerm { origin: origin.into(), perm: perm.into(), allow });
        }
        self.save_site_perms();
    }

    /// Olvida un permiso (o todos los de una web si `perm` es None): la próxima vez se pregunta.
    pub fn remove_site_perm(&self, origin: &str, perm: Option<&str>) {
        self.site_perms.lock().retain(|p| !(p.origin == origin && perm.is_none_or(|k| p.perm == k)));
        self.save_site_perms();
    }

    /// Decide un permiso de una pestaña normal: lo que se contestó antes, o se pregunta (y se
    /// recuerda la respuesta). Si no se contesta en 2 minutos, se deniega sin recordarlo.
    pub async fn decide_permission(&self, origin: String, perm: &'static str) -> bool {
        if let Some(a) = self.site_perm(&origin, perm) {
            return a;
        }
        let host = url::Url::parse(&origin).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| origin.clone());
        let msg = format!("{host} quiere usar: {perm}");
        match self.ask_user_answer("perm", serde_json::json!({ "host": host, "perm": perm }), msg).await {
            Some(a) => {
                self.set_site_perm(&origin, perm, a);
                a
            }
            None => false,
        }
    }

    /// Preguntas esperando respuesta (solo para las pruebas).
    #[cfg(debug_assertions)]
    pub fn pending_approvals(&self) -> Vec<u64> {
        self.approvals.lock().keys().copied().collect()
    }

    pub fn resolve_approval(&self, id: u64, allow: bool) {
        if let Some(tx) = self.approvals.lock().remove(&id) {
            let _ = tx.send(allow);
        }
    }

    pub fn deny_all_approvals(&self) {
        for (_, tx) in self.approvals.lock().drain() {
            let _ = tx.send(false);
        }
        self.pw_asks.lock().clear(); // sin respuesta: la IA recibe «no la ha escrito»
    }

    /// Una IA ha llegado a un campo de contraseña en `host`: Sombra le pide la contraseña al
    /// usuario en su propia ventana y la devuelve (None si no la escribe en 3 minutos o cancela).
    /// La IA nunca la ve: la escribe Sombra en la página.
    pub async fn ask_password(&self, client: &str, host: &str) -> Result<zeroize::Zeroizing<String>, &'static str> {
        // Una sola a la vez (dos avisos se quitarían el foco y la contraseña podría acabar en el
        // de la otra web), y si el usuario acaba de cancelar, no se vuelve a preguntar enseguida.
        if self.pw_cancel.lock().is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return Err("El usuario acaba de cancelar: no se le vuelve a pedir todavía.");
        }
        let id = self.next_approval.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut asks = self.pw_asks.lock();
            if !asks.is_empty() {
                return Err("Ya hay una contraseña pedida al usuario. Espera a que conteste.");
            }
            asks.insert(id, tx);
        }
        self.emit("pw-ask", serde_json::json!({ "id": id, "client": client, "host": host }));
        if let Some(app) = self.app.get() {
            use tauri::Manager;
            if let Some(w) = app.get_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }
        let res = tokio::time::timeout(Duration::from_secs(180), rx).await;
        self.pw_asks.lock().remove(&id);
        self.emit("approval-closed", id);
        match res.ok().and_then(|r| r.ok()).filter(|p| !p.is_empty()) {
            Some(p) => Ok(p),
            None => {
                *self.pw_cancel.lock() = Some(std::time::Instant::now());
                Err("El usuario no ha escrito la contraseña.")
            }
        }
    }

    /// Respuesta de la ventana de contraseña: `None` = cancelar.
    pub fn resolve_password(&self, id: u64, pass: Option<zeroize::Zeroizing<String>>) {
        let tx = self.pw_asks.lock().remove(&id);
        if let (Some(tx), Some(p)) = (tx, pass) {
            let _ = tx.send(p);
        }
    }
}

pub fn read_json<T: for<'de> Deserialize<'de>>(p: &PathBuf) -> Option<T> {
    let s = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&s).ok()
}

/// Guarda un archivo de datos de forma segura: primero en uno temporal y luego lo cambia de
/// nombre. En Linux/Android solo lo puede leer tu usuario (permisos 600).
/// Guarda en JSON sin dejar nunca el archivo a medias. Devuelve si se ha guardado.
pub fn write_json<T: Serialize>(p: &PathBuf, v: &T) -> bool {
    if let Ok(s) = serde_json::to_string_pretty(v) {
        // Nombre temporal único: si dos guardados coinciden, no se pisan el archivo a medias.
        let tmp = p.with_extension(format!("{:016x}.tmp", rand::random::<u64>()));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let ok = o.open(&tmp).and_then(|mut f| {
            use std::io::Write;
            f.write_all(s.as_bytes())?;
            f.sync_all()
        });
        if ok.is_ok() && std::fs::rename(&tmp, p).is_ok() {
            return true;
        }
        let _ = std::fs::remove_file(&tmp);
    }
    false
}

/// Linux/Android: la carpeta de datos de Sombra solo es accesible para tu usuario (700).
pub fn protect_dir(p: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = p;
}

// ---------- Sugerencias de la barra de direcciones ----------

#[derive(Serialize, Debug)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
    /// "bookmark" | "history"
    pub kind: &'static str,
}

/// La dirección sin "https://" ni "www.", para comparar con lo que se escribe.
fn bare_url(url: &str) -> &str {
    let u = url.split_once("://").map_or(url, |(_, r)| r);
    u.strip_prefix("www.").unwrap_or(u)
}

/// Sugerencias para lo escrito en la barra: solo con lo que ya hay en este equipo (favoritos e
/// historial), nunca se envía nada a ningún sitio mientras se escribe. Cada palabra tiene que
/// aparecer en la dirección o en el título. Primero lo que empieza por lo escrito, los favoritos
/// y lo más visitado y reciente.
pub fn suggestions(history: &[HistoryEntry], bookmarks: &[Bookmark], query: &str, now: u64, limit: usize) -> Vec<Suggestion> {
    let q = query.trim().to_lowercase();
    let q = bare_url(&q).to_string();
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() || limit == 0 {
        return Vec::new();
    }
    struct Agg<'a> {
        title: &'a str,
        visits: u32,
        last: u64,
        bookmark: bool,
    }
    let mut seen: HashMap<&str, Agg> = HashMap::new();
    for e in history {
        let a = seen.entry(e.url.as_str()).or_insert(Agg { title: "", visits: 0, last: 0, bookmark: false });
        a.visits += 1;
        if e.time >= a.last {
            a.last = e.time;
            if !e.title.is_empty() {
                a.title = &e.title;
            }
        }
    }
    for b in bookmarks {
        let a = seen.entry(b.url.as_str()).or_insert(Agg { title: "", visits: 0, last: 0, bookmark: false });
        a.bookmark = true;
        if !b.title.is_empty() {
            a.title = &b.title;
        }
    }
    let mut out: Vec<(f64, Suggestion)> = seen
        .into_iter()
        .filter_map(|(url, a)| {
            let bare = bare_url(url).to_lowercase();
            let title = a.title.to_lowercase();
            if !words.iter().all(|w| bare.contains(w) || title.contains(w)) {
                return None;
            }
            let mut score = (1.0 + a.visits as f64).ln() * 10.0;
            if a.visits > 0 {
                let days = now.saturating_sub(a.last) as f64 / 86400.0;
                score += 20.0 / (1.0 + days);
            }
            if a.bookmark {
                score += 30.0;
            }
            if bare.starts_with(&q) {
                score += 50.0;
            } else if title.starts_with(&q) || title.split_whitespace().any(|t| t.starts_with(words[0])) {
                score += 10.0;
            }
            // Ante la duda, la página principal antes que una página interior.
            score -= bare.len() as f64 / 100.0;
            Some((score, Suggestion { url: url.to_string(), title: a.title.to_string(), kind: if a.bookmark { "bookmark" } else { "history" } }))
        })
        .collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.url.cmp(&b.1.url)));
    out.into_iter().take(limit).map(|(_, s)| s).collect()
}

#[cfg(test)]
mod tests {

    #[test]
    fn origen_de_los_permisos() {
        assert_eq!(super::origin_of("https://meet.jit.si/sala?x=1").as_deref(), Some("https://meet.jit.si"));
        assert_eq!(super::origin_of("http://localhost:8080/a").as_deref(), Some("http://localhost:8080"));
        assert_eq!(super::origin_of("https://WWW.Ejemplo.ES:443/").as_deref(), Some("https://www.ejemplo.es"));
        assert_eq!(super::origin_of("file:///etc/passwd"), None);
        assert_eq!(super::origin_of("data:text/html,hola"), None);
        assert_eq!(super::origin_of("no es una url"), None);
    }

    #[test]
    fn sesion_solo_normales() {
        let tab = |id, url: &str, private| super::TabInfo { id, url: url.into(), title: format!("t{id}"), loading: false, has_view: true, https_warn: false, private, favicon: String::new(), error: String::new(), cert_bad: String::new() };
        let list = vec![tab(1, "https://a.es/", false), tab(2, "https://secreto.onion/", true), tab(3, "", false), tab(4, "http://b.es/x", false)];
        let s = super::session_of(&list, Some(4));
        assert_eq!(s.tabs.iter().map(|t| t.url.as_str()).collect::<Vec<_>>(), ["https://a.es/", "http://b.es/x"]);
        assert_eq!(s.active, Some(1));
        // La activa es del modo Sombra: no se guarda cuál era.
        assert_eq!(super::session_of(&list, Some(2)).active, None);
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<super::Session>(&json).unwrap(), s);
    }

    #[test]
    fn busquedas_de_los_dos_modos() {
        // Por defecto el buscador es el .onion, y en modo normal se busca en su versión de internet:
        // las dos son búsquedas (no se guardan en el historial si así se ha elegido).
        let s = super::Settings::default();
        assert!(s.is_search_url("https://duckduckgo.com/?q=hola"));
        assert!(s.is_search_url(&super::DDG_ONION.replace("%s", "hola")));
        assert!(!s.is_search_url("https://duckduckgo.com/about"));
        assert!(!s.is_search_url("https://ejemplo.es/?q=hola"));
        let propio = super::Settings { search: "https://buscador.example/s?q=%s".into(), ..Default::default() };
        assert!(propio.is_search_url("https://buscador.example/s?q=x"));
        assert!(!propio.is_search_url("https://duckduckgo.com/?q=x"));
    }

    #[test]
    fn webs_con_javascript_solo_en_memoria() {
        let s = super::Settings { js_allow: vec!["secreto.onion".into()], ..Default::default() };
        assert!(!serde_json::to_string(&s).unwrap().contains("secreto"));
        let viejo: super::Settings = serde_json::from_str(r#"{"js_allow":["secreto.onion"]}"#).unwrap();
        assert!(viejo.js_allow.is_empty());
    }

    #[test]
    fn red_local_solo_el_puerto_abierto() {
        let dir = std::env::temp_dir().join(format!("sombra-local-{}", std::process::id()));
        let sh = super::Shared::new(dir.clone());
        sh.user_opens("http://localhost:3000/");
        sh.user_opens("http://192.168.1.1/");
        sh.top_hosts.write().extend(["localhost".to_string(), "192.168.1.1".to_string()]);
        assert!(sh.local_opened_by_user("localhost", 3000));
        assert!(!sh.local_opened_by_user("localhost", 5432), "otro puerto del mismo PC, no");
        assert!(sh.local_opened_by_user("192.168.1.1", 80));
        assert!(sh.local_opened_by_user("192.168.1.1", 443));
        assert!(!sh.local_opened_by_user("192.168.1.1", 8080));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sin_cifrar_solo_esa_web_y_ese_modo() {
        let dir = std::env::temp_dir().join(format!("sombra-http-{}", std::process::id()));
        let sh = super::Shared::new(dir.clone());
        sh.http_ok.lock().insert((false, "www.com".into()));
        sh.http_ok.lock().insert((false, "viejo.es".into()));
        assert!(sh.http_allowed("www.com", false));
        assert!(!sh.http_allowed("com", false));
        assert!(!sh.http_allowed("google.com", false), "aceptar www.com no abre todo .com");
        assert!(sh.http_allowed("www.viejo.es", false));
        assert!(!sh.http_allowed("sub.viejo.es", false));
        assert!(!sh.http_allowed("viejo.es", true), "el permiso no pasa al modo Sombra");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ajustes_antiguos() {
        // Archivo de antes (sin "version"), con el historial de entonces por defecto.
        let mut a: super::Settings = serde_json::from_str(r#"{"history_mode":"session","theme":"light"}"#).unwrap();
        assert!(a.migrate());
        assert_eq!((a.history_mode.as_str(), a.theme.as_str(), a.version), ("save", "light", super::SETTINGS_VERSION));
        assert!(!a.migrate());
        // "No guardar nada" se respeta.
        let mut b: super::Settings = serde_json::from_str(r#"{"history_mode":"off"}"#).unwrap();
        b.migrate();
        assert_eq!(b.history_mode, "off");
        // Ya al día: "solo mientras está abierto" elegido a propósito se respeta.
        let mut c = super::Settings { history_mode: "session".into(), ..Default::default() };
        assert!(!c.migrate());
        assert_eq!(c.history_mode, "session");
        assert_eq!(super::Settings::default().history_mode, "save");
    }
    use super::*;

    fn h(url: &str, title: &str, time: u64) -> HistoryEntry {
        HistoryEntry { url: url.into(), title: title.into(), time }
    }

    #[test]
    fn sugerencias() {
        let now = 100_000_000;
        let hist = vec![
            h("https://www.youtube.com/", "YouTube", now - 100),
            h("https://www.youtube.com/", "YouTube", now - 50),
            h("https://www.youtube.com/watch?v=1", "Un vídeo", now - 10),
            h("https://es.wikipedia.org/wiki/Tor", "Tor - Wikipedia", now - 86400 * 30),
            h("https://example.com/you", "Otra", now - 5),
        ];
        let bm = vec![Bookmark { url: "https://github.com/".into(), title: "GitHub".into(), folder: String::new() }];
        let r = suggestions(&hist, &bm, "you", now, 8);
        assert_eq!(r[0].url, "https://www.youtube.com/");
        assert_eq!(r.len(), 3);
        // "https://" y "www." escritos no impiden encontrarla.
        assert_eq!(suggestions(&hist, &bm, "https://www.yout", now, 8)[0].url, "https://www.youtube.com/");
        // Varias palabras: todas tienen que aparecer (en la dirección o en el título).
        let r = suggestions(&hist, &bm, "tor wiki", now, 8);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].title, "Tor - Wikipedia");
        // Favorito sin visitas.
        let r = suggestions(&hist, &bm, "git", now, 8);
        assert_eq!((r[0].url.as_str(), r[0].kind), ("https://github.com/", "bookmark"));
        assert!(suggestions(&hist, &bm, "   ", now, 8).is_empty());
        assert!(suggestions(&hist, &bm, "zzz", now, 8).is_empty());
        assert_eq!(suggestions(&hist, &bm, "o", now, 2).len(), 2);
    }
}
