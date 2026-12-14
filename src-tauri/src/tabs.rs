// Sombra - pestañas: cada web se abre en su propia vista, aislada y sin acceso a Sombra.
// Copyright (C) 2026 Sombra contributors. Licencia GPL-3.0-or-later.

use crate::state::{Shared, TabInfo};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::webview::{PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl};

pub struct Engine {
    pub args: String,
    pub proxy_port: u16,
    pub data_dir: PathBuf,
    /// Modo normal: su propio perfil del motor (carpeta que se conserva: sesiones y cookies),
    /// sus argumentos y su puerto del proxy (salida directa, sin Tor).
    pub normal_args: String,
    pub normal_port: u16,
    pub normal_dir: PathBuf,
    /// Semilla aleatoria (por sesión y modo) del ruido de canvas, WebGL y audio. Nunca se expone.
    pub fp_seed: [u32; 2],
}

/// Cambia con cada «Nueva identidad»: se mezcla con la semilla del modo Sombra para que la
/// huella de las pestañas nuevas no se parezca a la de antes.
static PRIVATE_EPOCH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn rotate_private_seed() {
    PRIVATE_EPOCH.store(rand::random(), std::sync::atomic::Ordering::Relaxed);
}

/// ¿Se pueden usar contraseñas (bóveda o las que escribe el usuario para una IA) en esta web?
/// No con el modo pruebas encendido (todo pasa por Burp) ni si la web ha dado en esta sesión un
/// certificado no válido (podría ser una copia falsa que se lleve la contraseña).
pub fn secrets_ok(sh: &Shared, host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let bad = sh.cert_bad_hosts.lock();
    // Lista llena (una web puede llenarla a propósito): ya no se sabe qué webs son seguras, así
    // que no se usan contraseñas en ninguna hasta reiniciar Sombra.
    sh.burp.lock().is_none() && !h.is_empty() && bad.len() < CERT_BAD_MAX && !bad.contains(&h)
}
pub const CERT_BAD_MAX: usize = 1000;

/// Dirección real de la pestaña según el motor (no la de la lista, que va un poco por detrás).
pub fn engine_url(app: &AppHandle, id: u32) -> Option<url::Url> {
    app.get_webview(&label(id))?.url().ok()
}

/// Semilla del ruido de huella para una pestaña de este modo.
pub fn fp_seed(private: bool) -> u32 {
    let base = ENGINE.get().map(|e| e.fp_seed[private as usize]).unwrap_or(0);
    if private {
        base ^ PRIVATE_EPOCH.load(std::sync::atomic::Ordering::Relaxed)
    } else {
        base
    }
}

/// Linux con huella reforzada: las webs ven Safari en Mac. Es el mismo motor (WebKit), así que
/// casi todo encaja, y Safari en Mac tiene muchísimos usuarios (WebKitGTK en Ubuntu, muy pocos).
pub const SAFARI_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Safari/605.1.15";

pub static ENGINE: OnceLock<Engine> = OnceLock::new();

/// Argumentos del motor (WebView2/Chromium): proxy obligatorio, sin WebRTC por fuera de Tor,
/// sin QUIC (UDP), sin precargas ni conexiones de fondo de Microsoft.
pub fn browser_args(proxy_port: u16, strict: bool, level: u8) -> String {
    let proxy = format!("--proxy-server=socks5://127.0.0.1:{proxy_port}");
    let mut a: Vec<&str> = vec![
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,NetworkPrediction,InterestFeedContentSuggestions,OptimizationHints,MediaRouter,WebRtcHideLocalIpsWithMdns,AutofillServerCommunication,msEdgeEnhanceSecurityMode,msImplicitSignin,msDiagnosticDataForwarding",
        &proxy,
        "--proxy-bypass-list=<-loopback>",
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--disable-quic",
        "--dns-prefetch-disable",
        "--no-pings",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-domain-reliability",
        "--disable-sync",
        "--disable-breakpad",
        "--no-first-run",
    ];
    // Huella reforzada: las webs se piden en inglés (cabecera Accept-Language).
    if strict {
        a.push("--accept-lang=en-US,en");
    }
    // Niveles "más seguro" y "el más seguro": JavaScript sin compilador JIT (ni WebAssembly),
    // sin WebGL y sin vídeos ni audios que se reproducen solos. Se aplica al abrir Sombra.
    if level >= 1 {
        a.extend(["--js-flags=--jitless", "--disable-3d-apis", "--autoplay-policy=user-gesture-required"]);
    }
    a.join(" ")
}

/// Argumentos del motor en modo normal: proxy de Sombra (bloqueador, solo HTTPS) con salida
/// directa. Sin QUIC (iría por UDP, sin pasar por el bloqueador). WebRTC sí funciona
/// (videollamadas), sin revelar las direcciones de la red local.
pub fn browser_args_normal(proxy_port: u16) -> String {
    let proxy = format!("--proxy-server=socks5://127.0.0.1:{proxy_port}");
    [
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,NetworkPrediction,InterestFeedContentSuggestions,OptimizationHints,MediaRouter,AutofillServerCommunication,msImplicitSignin,msDiagnosticDataForwarding",
        &proxy,
        "--proxy-bypass-list=<-loopback>",
        "--force-webrtc-ip-handling-policy=default_public_interface_only",
        "--webrtc-ip-handling-policy=default_public_interface_only",
        "--disable-quic",
        "--no-pings",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-domain-reliability",
        "--disable-sync",
        "--disable-breakpad",
        "--no-first-run",
    ]
    .join(" ")
}

/// ¿Es de modo Sombra esta pestaña?
pub fn tab_private(sh: &Shared, id: u32) -> bool {
    sh.tabs.lock().list.iter().find(|t| t.id == id).map(|t| t.private).unwrap_or(true)
}

/* ---------- niveles de seguridad: JavaScript por web ---------- */

/// ¿Puede esta dirección usar JavaScript? Normal: siempre. Más seguro: solo en webs cifradas
/// (https o .onion), como Tor Browser. El más seguro: nunca. En todos los niveles, salvo las
/// webs que el usuario haya permitido (y sus subdominios).
pub fn js_allowed(sh: &Shared, u: &url::Url, private: bool) -> bool {
    let s = sh.settings.lock();
    // Los niveles de seguridad son del modo Sombra; en modo normal las webs funcionan enteras.
    if s.security_level == 0 || !private {
        return true;
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if s.js_allow.iter().any(|a| host == *a || host.ends_with(&format!(".{a}"))) {
        return true;
    }
    s.security_level == 1 && (u.scheme() == "https" || host.ends_with(".onion"))
}

/* ---------- modo solo HTTPS ---------- */

/// ¿Hay que pasar esta dirección a https? Solo webs http normales: los .onion ya van cifrados
/// dentro de Tor y la red local está bloqueada de todas formas.
pub fn needs_upgrade(sh: &Shared, u: &url::Url, private: bool) -> bool {
    if u.scheme() != "http" || !sh.settings.lock().https_only {
        return false;
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    !host.is_empty() && !host.ends_with(".onion") && !crate::proxy::is_local(&host) && !sh.http_allowed(&host, private)
}

/// Versión https de una dirección http, si la web la tiene. Se comprueba de verdad: conexión
/// al puerto 443 por Tor (por el mismo circuito que usará la web) y saludo TLS con un
/// certificado válido para esa web. Si falla (puerto cerrado, sin cifrado, certificado caducado
/// o de otra web) o la dirección usa otro puerto, devuelve `None` y Sombra muestra el aviso.
async fn https_version(sh: &Shared, u: &url::Url, private: bool) -> Option<url::Url> {
    if u.port().is_some() {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    if !sh.https_known.lock().contains(&host) {
        if !tls_ok(sh, &host, private).await {
            return None;
        }
        sh.https_known.lock().insert(host);
    }
    let mut h = u.clone();
    h.set_scheme("https").ok()?;
    Some(h)
}

/// ¿Responde la web por https con un certificado válido? (raíces de Mozilla, webpki-roots).
async fn tls_ok(sh: &Shared, host: &str, private: bool) -> bool {
    static CFG: OnceLock<Option<Arc<rustls::ClientConfig>>> = OnceLock::new();
    let cfg = CFG.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .ok()
            .map(|b| Arc::new(b.with_root_certificates(roots).with_no_client_auth()))
    });
    let (Some(cfg), Ok(name)) = (cfg.clone(), rustls::pki_types::ServerName::try_from(host.to_string())) else {
        return false;
    };
    let tls = tokio_rustls::TlsConnector::from(cfg);
    let check = async {
        if private {
            let (stream, _) = sh.tor.connect(host, 443).await.ok()?;
            tls.connect(name, stream).await.ok().map(|_| ())
        } else {
            // Modo normal: directo, sin llegar nunca a la red local.
            let stream = crate::proxy::connect_direct(host, 443, false).await?;
            tls.connect(name, stream).await.ok().map(|_| ())
        }
    };
    matches!(tokio::time::timeout(Duration::from_secs(if private { 25 } else { 15 }), check).await, Ok(Some(_)))
}

/// Evita pasar a https dos veces la misma carga (llega el aviso de inicio y el de fin).
static UPGRADING: OnceLock<Mutex<std::collections::HashMap<u32, (String, std::time::Instant)>>> = OnceLock::new();

fn first_upgrade(id: u32, url: &str) -> bool {
    let mut m = UPGRADING.get_or_init(Default::default).lock();
    m.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(5));
    if let Some((u, t)) = m.get(&id) {
        if u == url && t.elapsed() < Duration::from_secs(5) {
            return false;
        }
    }
    m.insert(id, (url.to_string(), std::time::Instant::now()));
    true
}

/// La web no tiene https: la pestaña se queda sin vista y la interfaz muestra el aviso
/// ("Continuar sin cifrar" / "Volver").
fn show_https_warn(app: &AppHandle, sh: &Shared, id: u32, u: &url::Url) {
    let id = if app.get_webview(&label(id)).is_some() { go_home(app, sh, id) } else { Some(id) };
    if let Some(id) = id {
        update_tab(sh, id, |t| {
            t.url = u.to_string();
            t.title = u.host_str().unwrap_or("").to_string();
            t.loading = false;
            t.https_warn = true;
        });
    }
}

/// JavaScript activado o no en cada vista abierta (no se puede cambiar en una vista ya creada:
/// si una web necesita lo contrario, la pestaña se vuelve a abrir con otra vista).
static VIEW_JS: OnceLock<Mutex<std::collections::HashMap<u32, bool>>> = OnceLock::new();

fn view_js() -> &'static Mutex<std::collections::HashMap<u32, bool>> {
    VIEW_JS.get_or_init(Default::default)
}

/// ¿Tiene JavaScript la vista de esta pestaña? (None si no tiene vista).
pub fn tab_js(id: u32) -> Option<bool> {
    view_js().lock().get(&id).copied()
}

/// Configuración común del motor para la interfaz y todas las pestañas.
/// Windows (WebView2): argumentos de Chromium con el proxy. Linux/Android (WebKit): proxy nativo.
/// `private`: modo Sombra (perfil temporal, salida por Tor). Si no, modo normal (perfil propio
/// que se conserva, salida directa). Cada modo usa su carpeta: no comparten cookies ni caché.
pub fn engine_setup(b: WebviewBuilder<tauri::Wry>, private: bool) -> WebviewBuilder<tauri::Wry> {
    let eng = ENGINE.get().expect("motor no iniciado");
    let (dir, args, port) = if private { (&eng.data_dir, &eng.args, eng.proxy_port) } else { (&eng.normal_dir, &eng.normal_args, eng.normal_port) };
    let b = b.incognito(private).data_directory(dir.clone());
    #[cfg(windows)]
    {
        let _ = port;
        b.additional_browser_args(args)
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        let u = url::Url::parse(&format!("socks5://127.0.0.1:{port}")).expect("url proxy");
        b.proxy_url(u)
    }
}

pub fn label(id: u32) -> String {
    format!("tab-{id}")
}

/// Script que se ejecuta en cada página (y en cada iframe) antes que el código de la web.
/// JavaScript que encuentra el contador anti-huella de la página (nombre al azar) y llama a
/// `{m}` (read o take). Lo busca por su forma: objeto congelado con solo `read` y `take`, que la
/// página no puede borrar ni cambiar. Una web que imitara esa forma solo engañaría a Sombra
/// sobre sí misma (la web de las contraseñas se toma del motor, no de la página).
pub fn fp_call(m: &str) -> String {
    format!(
        "(() => {{ for (const k of Object.getOwnPropertyNames(window)) {{ const d = Object.getOwnPropertyDescriptor(window, k); const v = d && !d.configurable && d.value; \
         if (v && typeof v === 'object' && Object.isFrozen(v) && Object.keys(v).join() === 'read,take') return v.{m}(); }} return null; }})()"
    )
}

/// Ruido de huella dentro de los Web Workers (el script de privacidad no llega a ellos). Sombra
/// lo mete por el protocolo del motor antes de que arranque el Worker (ver worker_hooks). Mismo
/// ruido que en la página: canvas fuera de pantalla y WebGL.
const WORKER_FP_JS: &str = r#"(() => { try {
  const NAT = new WeakMap(), FTS = Function.prototype.toString;
  const mask = (fn, orig) => { try { NAT.set(fn, orig); } catch (e) {} return fn; };
  try { const ts = { toString() { return FTS.call(NAT.get(this) || this); } }.toString; mask(ts, FTS);
    Object.defineProperty(Function.prototype, 'toString', { value: ts, writable: true, configurable: true }); } catch (e) {}
  const wrap = (o, k, impl) => { try { const orig = o[k]; if (typeof orig !== 'function') return; const f = impl(orig);
    const fn = { m(...a) { return f.apply(this, a); } }.m;
    Object.defineProperty(fn, 'name', { value: orig.name }); Object.defineProperty(fn, 'length', { value: orig.length });
    const d = Object.getOwnPropertyDescriptor(o, k) || { writable: true, enumerable: false, configurable: true };
    Object.defineProperty(o, k, { value: mask(fn, orig), writable: d.writable !== false, enumerable: !!d.enumerable, configurable: true }); } catch (e) {} };
  const site = (self.location && self.location.hostname) || '';
  const SEED = (() => { let h = 2166136261 ^ __SEED__; for (const ch of site) { h ^= ch.charCodeAt(0); h = Math.imul(h, 16777619); } return h >>> 0; })();
  const rng = (s) => () => { s = (s + 0x6D2B79F5) | 0; let t = Math.imul(s ^ (s >>> 15), 1 | s); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
  // Ruido según la posición de cada píxel: leer a trozos, de uno en uno o a otro tamaño da
  // siempre el mismo resultado (no se puede quitar comparando lecturas), y aplicarlo dos veces
  // (exportar, volver a cargar y exportar) no lo deshace: se fija el bit, no se invierte.
  const pn = (data, x0, y0, w) => { if (!(w > 0)) return; for (let i = 0, n = data.length >> 2; i < n; i++) { const x = x0 + i % w, y = y0 + ((i / w) | 0); let h = Math.imul(SEED ^ Math.imul(x, 0x27d4eb2d) ^ Math.imul(y, 0x165667b1), 0x9e3779b1); h ^= h >>> 15; h = Math.imul(h, 0x85ebca6b); h ^= h >>> 13; if ((h & 7) === 0) { const j = i * 4 + ((h >>> 4) % 3); data[j] = (data[j] & 254) | ((h >>> 8) & 1); } } };
  const gidN = (r, a) => { const sw = +a[2], sh = +a[3]; pn(r.data, Math.floor(sw < 0 ? a[0] + sw : a[0]), Math.floor(sh < 0 ? a[1] + sh : a[1]), r.width); };
  const rpN = (a) => { const px = a[6]; if ((px instanceof Uint8Array || px instanceof Uint8ClampedArray) && (a[4] === 6408)) pn(px, a[0] | 0, a[1] | 0, a[2] | 0); };
  const O2D = self.OffscreenCanvasRenderingContext2D && OffscreenCanvasRenderingContext2D.prototype;
  const GID = O2D && O2D.getImageData;
  if (O2D) wrap(O2D, 'getImageData', orig => function () { const r = orig.apply(this, arguments); gidN(r, arguments); return r; });
  const OC = self.OffscreenCanvas && OffscreenCanvas.prototype;
  if (OC && GID) {
    const GCX = OC.getContext;
    // Si la copia con ruido falla, falla la exportación (nunca sale la imagen limpia).
    wrap(OC, 'convertToBlob', orig => function () {
      if (!(this.width && this.height)) return orig.apply(this, arguments);
      try { const c = new OffscreenCanvas(this.width, this.height), x = GCX.call(c, '2d');
        x.drawImage(this, 0, 0);
        for (let y = 0; y < c.height; y += 256) { const h = Math.min(256, c.height - y); const d = GID.call(x, 0, y, c.width, h); pn(d.data, 0, y, c.width); x.putImageData(d, 0, y); }
        return orig.apply(c, arguments); } catch (e) { return Promise.reject(e); }
    });
  }
  for (const G of [self.WebGLRenderingContext, self.WebGL2RenderingContext]) {
    if (!G) continue;
    wrap(G.prototype, 'getParameter', orig => function (p) {
      if (p === 37445) return 'Google Inc.';
      if (p === 37446) return 'ANGLE (Generic GPU)';
      return orig.apply(this, arguments);
    });
    wrap(G.prototype, 'readPixels', orig => function () { const r = orig.apply(this, arguments);
      try { rpN(arguments); } catch (e) {} return r; });
  }
} catch (e) {} })()"#;

fn privacy_script(seed: u32, strict: bool, yt: bool, private: bool) -> String {
    // Linux con huella reforzada: las webs ven Safari en Mac (ver SAFARI_UA).
    let platform = if cfg!(target_os = "linux") && strict { "MacIntel" } else { "" };
    r#"(() => {
  try {
    const hide = (o, k) => { try { delete o[k]; } catch (e) {} try { Object.defineProperty(o, k, { value: undefined, configurable: true }); } catch (e) {} };
    // Las pestañas no tienen ninguna conexión con Sombra (Tauri parcheado, ver
    // vendor/PARCHE.md). En Windows, WebView2 añade window.chrome.webview: se quita.
    try { if (window.chrome && window.chrome.webview) delete window.chrome.webview; } catch (e) {}
    const J = JSON.stringify;
    // Lo que Sombra cambia debe parecer igual que el original: mismo nombre, mismo número
    // de argumentos, sin "prototype" y con toString() = "[native code]".
    const NAT = new WeakMap();
    const FTS = Function.prototype.toString;
    const mask = (fn, orig) => { try { NAT.set(fn, orig); } catch (e) {} return fn; };
    try {
      const ts = { toString() { return FTS.call(NAT.get(this) || this); } }.toString;
      mask(ts, FTS);
      Object.defineProperty(Function.prototype, 'toString', { value: ts, writable: true, configurable: true });
    } catch (e) {}
    const wrap = (o, k, impl) => {
      try {
        const orig = o[k];
        if (typeof orig !== 'function') return;
        const f = impl(orig);
        const fn = { m(...a) { return f.apply(this, a); } }.m;
        Object.defineProperty(fn, 'name', { value: orig.name });
        Object.defineProperty(fn, 'length', { value: orig.length });
        const d = Object.getOwnPropertyDescriptor(o, k) || { writable: true, enumerable: false, configurable: true };
        Object.defineProperty(o, k, { value: mask(fn, orig), writable: d.writable !== false, enumerable: !!d.enumerable, configurable: true });
      } catch (e) {}
    };
    const getter = (o, k, get) => {
      try {
        const d = Object.getOwnPropertyDescriptor(o, k);
        if (!d || !d.get) return;
        const g = Object.getOwnPropertyDescriptor({ get [k]() { return get.call(this); } }, k).get;
        Object.defineProperty(o, k, { get: mask(g, d.get), set: d.set, enumerable: d.enumerable, configurable: true });
      } catch (e) {}
    };
    // Contador de intentos de huella digital (lo lee Sombra con page_privacy).
    const st = { fp: 0, kinds: {} };
    // Contraseñas enviadas, esperando a que Sombra las recoja.
    const pend = [];
    const api = Object.freeze({
      read: () => J(st),
      take: () => { const out = []; for (const it of pend) { out.push({ user: it.user, pass: it.pass }); it.done(); } pend.length = 0; return J({ host: location.hostname, items: out }); },
    });
    // Solo en la página principal (Sombra no lee los iframes) y con un nombre al azar en cada
    // carga de página: no lleva ningún secreto ni se repite, así que no sirve para reconocer a
    // nadie (antes era el mismo en todas las webs y en los dos modos). Sombra lo encuentra por
    // su forma (ver FP_FIND).
    if (window.top === window) {
      try {
        const r = new Uint8Array(12);
        crypto.getRandomValues(r);
        Object.defineProperty(window, Array.from(r, b => String.fromCharCode(97 + b % 26)).join(''), { value: api });
      } catch (e) {}
    }
    // Contraseñas: al enviar un formulario con contraseña, Sombra pregunta si se guarda.
    // La página no avisa a nadie: Sombra pasa a recoger el aviso cada poco (take). La web
    // se identifica en Sombra por la dirección real de la pestaña, no por lo que diga la página.
    // En el modo Sombra no se instala: ahí la bóveda no guarda nada.
    if (!__PRIVATE__ && window.top === window) {
      const fsubmit = HTMLFormElement.prototype.submit;
      const sent = new Map();
      const vis = e => !!(e.offsetWidth || e.offsetHeight || e.getClientRects().length);
      const attrs = e => (e.name || '') + ' ' + (e.id || '') + ' ' + (e.autocomplete || '');
      // Datos de la tarjeta y códigos de un solo uso (CVV, SMS): no son contraseñas. Un campo de
      // 1 a 4 cifras tampoco (CVV o PIN de la tarjeta). Ojo: "código" o "clave" solos sí pueden
      // ser la contraseña de un banco.
      const notPass = e => /cc-|one-time-code/i.test(e.autocomplete || '') || /cvv|cvc|csc|cv2|otp|one.?time|sms|security.?code/i.test(attrs(e)) || /^\d{1,4}$/.test(e.value);
      const IDENT = /user|mail|login|name|usuario|correo|ident/i;
      const userOf = (root, pw) => {
        const ins = [...root.querySelectorAll('input')].filter(e => vis(e) && /^(text|email|tel)$/.test(e.type) && e.value && !/cc-/i.test(e.autocomplete || '') && (!pw || e.compareDocumentPosition(pw) & 4)).reverse();
        const u = ins.find(e => IDENT.test(attrs(e))) || (pw ? ins[0] : null);
        return u ? u.value.slice(0, 200) : '';
      };
      // Inicio de sesión en dos pasos (primero el correo, luego la contraseña en otra página):
      // mientras se escribe el usuario del primer paso se avisa a Sombra (sin contraseña), para
      // que en el segundo la contraseña se guarde con su usuario y no pise la de otra cuenta de
      // la misma web. Solo un primer paso de verdad: un único campo escrito, de usuario o correo.
      // No retrasa ni toca el envío del formulario.
      const identPush = f => {
        try {
          if (!f || f.tagName !== 'INPUT' || !/^(text|email|tel)$/.test(f.type)) return;
          const root = f.closest('form') || document;
          if (root.querySelector('input[type=password]')) return;
          const ins = [...root.querySelectorAll('input')].filter(e => vis(e) && /^(text|email|tel)$/.test(e.type) && e.value);
          if (ins.length !== 1 || ins[0] !== f) return;
          if (!(f.type === 'email' || /username|email/i.test(f.autocomplete || '') || /user|mail|login|usuario|correo|ident/i.test(attrs(f)))) return;
          const user = f.value.slice(0, 200);
          if (user.length < 3) return;
          // Solo el último usuario escrito (sin acumular avisos si la pestaña no es la activa).
          for (let i = pend.length - 1; i >= 0; i--) if (!pend[i].pass) pend.splice(i, 1);
          pend.push({ user, pass: '', done: () => {} });
        } catch (err) {}
      };
      let identTimer = 0;
      addEventListener('input', e => { clearTimeout(identTimer); identTimer = setTimeout(() => identPush(e.target), 600); }, true);
      // Al salir del campo (o pulsar Intro) se avisa ya, con el usuario completo.
      addEventListener('change', e => { clearTimeout(identTimer); identPush(e.target); }, true);
      // Devuelve una promesa que se cumple cuando Sombra ha recogido el aviso (o null).
      const grab = (t) => {
        try {
          const root = (t && t.closest && t.closest('form')) || document;
          const pws = [...root.querySelectorAll('input[type=password]')].filter(e => e.value && vis(e) && !notPass(e));
          if (!pws.length) return null;
          const pass = pws[pws.length - 1].value;
          if (pass.length > 512) return null;
          const user = userOf(root, pws[0]);
          const k = user + '\n' + pass;
          if (!sent.has(k)) sent.set(k, new Promise(done => pend.push({ user, pass, done })));
          return sent.get(k);
        } catch (e) { return null; }
      };
      // Si el formulario va a cambiar de página, se espera un momento (máx. 1,5 s) a que el
      // aviso llegue a Sombra y luego se envía igual que lo habría enviado la web.
      addEventListener('submit', e => {
        const form = e.target;
        const p = grab(form);
        if (!p || e.defaultPrevented || !(form instanceof HTMLFormElement)) return;
        e.preventDefault();
        const sub = e.submitter;
        Promise.race([p, new Promise(r => setTimeout(r, 1500))]).then(() => {
          if (sub && sub.name) { const h = document.createElement('input'); h.type = 'hidden'; h.name = sub.name; h.value = sub.value; form.appendChild(h); }
          fsubmit.call(form);
        });
      });
      const LOGIN = /log|sign|entr|acced|inici|regist|contin|next|siguiente|submit|enviar|crear|create|join/i;
      addEventListener('click', e => {
        const b = e.target && e.target.closest && e.target.closest('button,input[type=submit],[role=button]');
        if (b && (b.type === 'submit' || LOGIN.test((b.textContent || '') + (b.value || '') + (b.getAttribute('aria-label') || '')))) grab(b);
      }, true);
      addEventListener('keydown', e => { if (e.key === 'Enter' && e.target && e.target.type === 'password') grab(e.target); }, true);
    }
    // WebRTC fuera en modo Sombra: es la fuga de IP más típica. En modo normal se deja
    // (videollamadas); el motor no revela las direcciones de la red local.
    if (__PRIVATE__) ['RTCPeerConnection','webkitRTCPeerConnection','RTCDataChannel','RTCSessionDescription','RTCIceCandidate','RTCRtpReceiver','RTCRtpSender'].forEach(k => hide(window, k));
    // Huella de canvas, WebGL y audio: ruido mínimo que cambia en cada web y en cada sesión
    // (como Brave). Dentro de una misma web y sesión el resultado es siempre el mismo, pero dos
    // webs, o la misma web otro día, ven huellas distintas: no se te puede seguir con ellas.
    const note = (k) => { st.fp++; st.kinds[k] = (st.kinds[k] || 0) + 1; };
    const site = (() => { try { return window.top.location.hostname; } catch (e) { return location.hostname; } })();
    const SEED = (() => { let h = 2166136261 ^ __SEED__; for (const ch of site) { h ^= ch.charCodeAt(0); h = Math.imul(h, 16777619); } return h >>> 0; })();
    const rng = (s) => () => { s = (s + 0x6D2B79F5) | 0; let t = Math.imul(s ^ (s >>> 15), 1 | s); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
    // Ruido según la posición de cada píxel: leer a trozos, de uno en uno o a otro tamaño da
    // siempre el mismo resultado (no se puede quitar comparando lecturas), y aplicarlo dos veces
  // (exportar, volver a cargar y exportar) no lo deshace: se fija el bit, no se invierte.
    const pn = (data, x0, y0, w) => { if (!(w > 0)) return; for (let i = 0, n = data.length >> 2; i < n; i++) { const x = x0 + i % w, y = y0 + ((i / w) | 0); let h = Math.imul(SEED ^ Math.imul(x, 0x27d4eb2d) ^ Math.imul(y, 0x165667b1), 0x9e3779b1); h ^= h >>> 15; h = Math.imul(h, 0x85ebca6b); h ^= h >>> 13; if ((h & 7) === 0) { const j = i * 4 + ((h >>> 4) % 3); data[j] = (data[j] & 254) | ((h >>> 8) & 1); } } };
    const gidN = (r, a) => { const sw = +a[2], sh = +a[3]; pn(r.data, Math.floor(sw < 0 ? a[0] + sw : a[0]), Math.floor(sh < 0 ? a[1] + sh : a[1]), r.width); };
    const rpN = (a) => { const px = a[6]; if ((px instanceof Uint8Array || px instanceof Uint8ClampedArray) && (a[4] === 6408)) pn(px, a[0] | 0, a[1] | 0, a[2] | 0); };
    const C2D = window.CanvasRenderingContext2D && CanvasRenderingContext2D.prototype;
    const GID = C2D && C2D.getImageData, GCX = window.HTMLCanvasElement && HTMLCanvasElement.prototype.getContext;
    if (C2D) wrap(C2D, 'getImageData', orig => function () { note('canvas'); const r = orig.apply(this, arguments); gidN(r, arguments); return r; });
    const O2D = window.OffscreenCanvasRenderingContext2D && OffscreenCanvasRenderingContext2D.prototype;
    const OGID = O2D && O2D.getImageData, OGCX = window.OffscreenCanvas && OffscreenCanvas.prototype.getContext;
    if (window.OffscreenCanvasRenderingContext2D) wrap(OffscreenCanvasRenderingContext2D.prototype, 'getImageData', orig => function () { note('canvas'); const r = orig.apply(this, arguments); gidN(r, arguments); return r; });
    // Exportar un canvas (imagen o archivo): se exporta una copia con ruido, el de la web no se
    // toca. El ruido va por bandas de 256 filas (toda la imagen, sin pedir toda la memoria de
    // golpe). Si la copia falla, falla la exportación: nunca sale la imagen limpia.
    const noisyCopy = (src, c, x, gid) => {
      x.drawImage(src, 0, 0);
      for (let y = 0; y < c.height; y += 256) { const h = Math.min(256, c.height - y); const d = gid.call(x, 0, y, c.width, h); pn(d.data, 0, y, c.width); x.putImageData(d, 0, y); }
      return c;
    };
    const HC = window.HTMLCanvasElement && HTMLCanvasElement.prototype;
    if (HC && C2D) {
      for (const m of ['toDataURL', 'toBlob']) {
        wrap(HC, m, orig => function () {
          note('canvas');
          if (!(this.width && this.height)) return orig.apply(this, arguments);
          const c = document.createElement('canvas');
          c.width = this.width; c.height = this.height;
          return orig.apply(noisyCopy(this, c, GCX.call(c, '2d'), GID), arguments);
        });
      }
    }
    // Lo mismo con los canvas fuera de pantalla (OffscreenCanvas), que antes salían limpios.
    if (window.OffscreenCanvas && OGID) {
      wrap(OffscreenCanvas.prototype, 'convertToBlob', orig => function () {
        note('canvas');
        if (!(this.width && this.height)) return orig.apply(this, arguments);
        try { const c = new OffscreenCanvas(this.width, this.height);
          return orig.apply(noisyCopy(this, c, OGCX.call(c, '2d'), OGID), arguments); } catch (e) { return Promise.reject(e); }
      });
    }
    for (const G of [window.WebGLRenderingContext, window.WebGL2RenderingContext]) {
      if (!G) continue;
      wrap(G.prototype, 'getParameter', orig => function (p) {
        if (p === 37445) { note('webgl'); return 'Google Inc.'; }
        if (p === 37446) { note('webgl'); return 'ANGLE (Generic GPU)'; }
        return orig.apply(this, arguments);
      });
      wrap(G.prototype, 'readPixels', orig => function () {
        const r = orig.apply(this, arguments);
        try { note('webgl'); rpN(arguments); } catch (e) {}
        return r;
      });
    }
    const AC = window.OfflineAudioContext || window.webkitOfflineAudioContext;
    if (AC) wrap(AC.prototype, 'startRendering', orig => function () { note('audio'); return orig.apply(this, arguments); });
    // Audio: variación inaudible (una millonésima) en algunas muestras, igual en cada lectura.
    const anoise = (a) => { const r = rng(SEED ^ a.length ^ 0x5bd1e995); for (let i = Math.floor(r() * 100); i < a.length; i += 50 + Math.floor(r() * 150)) a[i] += (r() - 0.5) * 2e-7; };
    if (window.AudioBuffer) {
      const seen = new WeakSet();
      wrap(AudioBuffer.prototype, 'getChannelData', orig => function () {
        const a = orig.apply(this, arguments);
        try { if (!seen.has(a)) { seen.add(a); anoise(a); } } catch (e) {}
        return a;
      });
      wrap(AudioBuffer.prototype, 'copyFromChannel', orig => function (dest) { const r = orig.apply(this, arguments); try { anoise(dest); } catch (e) {} return r; });
    }
    if (window.AnalyserNode) {
      wrap(AnalyserNode.prototype, 'getFloatFrequencyData', orig => function (a) { const r = orig.apply(this, arguments); try { note('audio'); anoise(a); } catch (e) {} return r; });
    }
    if (window.FontFaceSet) {
      let n = 0;
      wrap(FontFaceSet.prototype, 'check', orig => function () { if (++n === 20) note('fuentes'); return orig.apply(this, arguments); });
    }
    // Ventanas emergentes solo tras un clic o una tecla (como Chrome): una web o un anuncio no
    // puede abrir pestañas en bucle por su cuenta.
    // El motor da por «activa» una página recién abierta desde la barra, así que además hace falta
    // un clic o una tecla de verdad (isTrusted) en esta página en los últimos 5 s.
    // Reloj guardado antes que la web: si cambia performance.now no engaña a esta cuenta.
    const now = performance.now.bind(performance);
    let lastGesture = -1e9;
    const gesture = e => { if (e.isTrusted) lastGesture = now(); };
    for (const k of ['pointerdown', 'keydown', 'click', 'touchend']) addEventListener(k, gesture, true);
    // Ventanas a OTRA web: las webs de publicidad las abren aprovechando tu clic (al pulsar
    // «ver», un episodio...), así que el clic no basta. Si una ventana nueva va a una web
    // distinta de la que tienes abierta, no se abre: Sombra te avisa con «Abrir» por si la
    // querías. Se exceptúan los enlaces normales que pulsas tú (visibles y con contenido).
    // Se compara con la web de la pestaña (también desde un anuncio dentro de un recuadro).
    const realOpen = window.open;
    const base = h => { const p = String(h || '').toLowerCase().replace(/\.$/, '').split('.'); return p.length > 2 && p[p.length - 1].length === 2 && p[p.length - 2].length <= 3 ? p.slice(-3).join('.') : p.slice(-2).join('.'); };
    const topHost = (() => { try { const a = location.ancestorOrigins; return a && a.length ? new URL(a[a.length - 1]).hostname : location.hostname; } catch (e) { return location.hostname; } })();
    const otherSite = u => { try { const d = new URL(u, location.href); return /^https?:$/.test(d.protocol) && base(d.hostname) !== base(topHost) ? d.href : ''; } catch (e) { return ''; } };
    const blockPopup = href => { try { realOpen.call(window, 'about:blank#sombra-popup:' + encodeURIComponent(href)); } catch (e) {} };
    wrap(window, 'open', orig => function (u) {
      if (navigator.userActivation && !navigator.userActivation.isActive) return null;
      if (now() - lastGesture > 5000) return null;
      const other = otherSite(u === undefined ? '' : String(u));
      if (other) { blockPopup(other); return null; }
      return orig.apply(this, arguments);
    });
    // Enlaces que abren ventana nueva hacia otra web: bloqueados si el clic lo hace un script
    // o si el enlace es una trampa (invisible, vacío o tapando media pantalla).
    addEventListener('click', e => {
      try {
        const a = e.target && e.target.closest && e.target.closest('a[href]');
        if (!a) return;
        const tg = (a.getAttribute('target') || (document.querySelector('base[target]') || {}).target || '').toLowerCase();
        if (!tg || ['_self', '_top', '_parent'].includes(tg)) return;
        const other = otherSite(a.href);
        if (!other) return;
        let trap = !e.isTrusted;
        if (!trap) {
          const r = a.getBoundingClientRect(); const s = getComputedStyle(a);
          trap = r.width * r.height > 0.5 * innerWidth * innerHeight || +s.opacity < 0.1 || s.visibility === 'hidden'
            || (!a.textContent.trim() && !a.querySelector('img,svg,picture,video,canvas') && s.backgroundImage === 'none');
        }
        if (trap) { e.preventDefault(); e.stopImmediatePropagation(); blockPopup(other); }
      } catch (err) {}
    }, true);
    // Un recuadro vacío (about:blank) trae su propio window.open sin vigilar: se le pone este.
    try {
      const mine = window.open;
      const guard = w => { try { if (w && w.open !== mine && w.location.href === 'about:blank') Object.defineProperty(w, 'open', { value: function () { return mine.apply(window, arguments); }, writable: true, configurable: true }); } catch (e) {} };
      const dw = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, 'contentWindow');
      getter(HTMLIFrameElement.prototype, 'contentWindow', function () { const w = dw.get.call(this); guard(w); return w; });
      const dd = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, 'contentDocument');
      getter(HTMLIFrameElement.prototype, 'contentDocument', function () { const doc = dd.get.call(this); try { guard(doc && doc.defaultView); } catch (e) {} return doc; });
    } catch (e) {}
    // Plan B de las redes de anuncios (con el bloqueo de anuncios encendido, que es __YT__):
    // cuando Sombra bloquea un script de la página, la red mete enseguida otro desde una web
    // desconocida, cada vez con otro nombre. Durante 10 s después de un script que no carga, no
    // se deja meter un script de otra web que no sea la del recuadro, una conocida o una que la
    // página ya traía al cargar. Cada intento parado vuelve a contar 10 s. No depende del nombre.
    // Solo en recuadros (reproductores incrustados, donde salen estas tarjetas): en la página
    // principal, los comentarios, pagos o mapas que se cargan después no se tocan.
    if (__YT__ && window.top !== window) {
      const PB_OK = /(^|\.)(jwplayer\.com|jwpcdn\.com|jwpsrv\.com|videojs\.com|vimeo\.com|vimeocdn\.com|youtube\.com|ytimg\.com|googleapis\.com|gstatic\.com|google\.com|recaptcha\.net|hcaptcha\.com|cloudflare\.com|jsdelivr\.net|unpkg\.com|bootstrapcdn\.com|jquery\.com)$/;
      const PB_ME = base(location.hostname);
      const pbDyn = new WeakSet();
      let pbArmed = 0;
      addEventListener('error', e => { const s = e.target; if (s instanceof HTMLScriptElement && s.src) pbArmed = performance.now() + 10000; }, true);
      const pbKnown = () => { const k = new Set(); for (const s of document.querySelectorAll('script[src]')) { if (pbDyn.has(s)) continue; try { k.add(base(new URL(s.src, location.href).hostname)); } catch (e) {} } return k; };
      const pbStop = s => {
        pbDyn.add(s);
        if (!s.src || performance.now() > pbArmed) return;
        let h = ''; try { h = new URL(s.src, location.href).hostname; } catch (e) { return; }
        if (base(h) === PB_ME || PB_OK.test(h) || pbKnown().has(base(h))) return;
        pbArmed = performance.now() + 10000;
        s.type = 'sombra/bloqueado';
        setTimeout(() => { try { s.dispatchEvent(new Event('error')); } catch (e) {} }, 0);
      };
      const pbCheck = n => { try { if (n instanceof HTMLScriptElement) pbStop(n); else if (n && n.querySelectorAll) for (const s of n.querySelectorAll('script')) pbStop(s); } catch (e) {} };
      const pbWrap = (proto, k) => wrap(proto, k, orig => function () { for (const n of arguments) pbCheck(n); return orig.apply(this, arguments); });
      for (const k of ['appendChild', 'insertBefore', 'replaceChild']) pbWrap(Node.prototype, k);
      for (const k of ['append', 'prepend', 'before', 'after', 'replaceWith', 'replaceChildren']) { pbWrap(Element.prototype, k); pbWrap(DocumentFragment.prototype, k); }
      wrap(Element.prototype, 'insertAdjacentElement', orig => function (w, n) { pbCheck(n); return orig.apply(this, arguments); });
    }
    if (navigator.getBattery) hide(Navigator.prototype, 'getBattery');
    getter(Navigator.prototype, 'hardwareConcurrency', () => 4);
    getter(Navigator.prototype, 'deviceMemory', () => 8);

    // Protección reforzada (ajuste "fp_strict", activado por defecto), como Tor Browser:
    // idioma inglés, hora UTC, pantalla = tamaño de la página (que Sombra redondea), sin
    // lista de voces ni de dispositivos. Así muchos usuarios de Sombra parecen el mismo.
    if (__STRICT__) {
      const LOC = 'en-US', TZ = 'UTC';
      const LANGS = Object.freeze([LOC, 'en']);
      getter(Navigator.prototype, 'language', () => LOC);
      getter(Navigator.prototype, 'languages', () => LANGS);
      // Linux: Sombra se presenta como Safari en Mac (mismo motor, muchísimos más usuarios).
      if ('__PLATFORM__') getter(Navigator.prototype, 'platform', () => '__PLATFORM__');
      // Windows: WebView2 se delata en la lista de marcas ("Microsoft Edge WebView2"); se quita.
      if (window.NavigatorUAData) {
        const P = NavigatorUAData.prototype, d = Object.getOwnPropertyDescriptor(P, 'brands');
        const clean = (l) => Array.isArray(l) ? l.filter(b => !/webview/i.test(b && b.brand)) : l;
        if (d && d.get) { const og = d.get; getter(P, 'brands', function () { return clean(og.call(this)); }); }
        wrap(P, 'getHighEntropyValues', orig => function () {
          return orig.apply(this, arguments).then(v => { if (v) { if (v.brands) v.brands = clean(v.brands); if (v.fullVersionList) v.fullVersionList = clean(v.fullVersionList); } return v; });
        });
      }
      // Intl: idioma y zona horaria por defecto.
      const opts = (o, tz) => {
        if (!tz) return o;
        if (o === undefined) return { timeZone: TZ };
        if (o && typeof o === 'object' && o.timeZone === undefined) return Object.assign({}, o, { timeZone: TZ });
        return o;
      };
      for (const name of ['DateTimeFormat', 'NumberFormat', 'Collator', 'PluralRules', 'RelativeTimeFormat', 'ListFormat', 'DisplayNames', 'Segmenter', 'DurationFormat']) {
        const C = Intl[name];
        if (typeof C !== 'function') continue;
        const tz = name === 'DateTimeFormat';
        const args = a => [a[0] === undefined ? LOC : a[0], opts(a[1], tz)].concat([].slice.call(a, 2));
        const P = new Proxy(C, {
          construct: (t, a, nt) => Reflect.construct(t, args(a), nt),
          apply: (t, self, a) => Reflect.apply(t, self, args(a)),
        });
        mask(P, C);
        try { Object.defineProperty(C.prototype, 'constructor', { value: P, writable: true, configurable: true }); } catch (e) {}
        try { Object.defineProperty(Intl, name, { value: P, writable: true, configurable: true }); } catch (e) {}
      }
      // Fechas: todo en UTC, como si el equipo estuviera en Greenwich.
      const OD = Date, DP = OD.prototype, gt = DP.getTime, realTZO = DP.getTimezoneOffset;
      const U = { FullYear: 1, Month: 1, Date: 1, Day: 1, Hours: 1, Minutes: 1, Seconds: 1, Milliseconds: 1 };
      for (const k in U) {
        const g = DP['getUTC' + k];
        wrap(DP, 'get' + k, () => function () { return g.call(this); });
        const s = DP['setUTC' + k];
        if (s) wrap(DP, 'set' + k, () => function () { return s.apply(this, arguments); });
      }
      wrap(DP, 'getTimezoneOffset', () => function () { return isNaN(gt.call(this)) ? NaN : 0; });
      wrap(DP, 'getYear', () => function () { const y = DP.getUTCFullYear.call(this); return isNaN(y) ? NaN : y - 1900; });
      const DN = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
      const MN = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
      const p2 = n => String(n).padStart(2, '0');
      const yr = y => (y < 0 ? '-' + String(-y).padStart(6, '0') : String(y).padStart(4, '0'));
      const dStr = d => DN[d.getUTCDay()] + ' ' + MN[d.getUTCMonth()] + ' ' + p2(d.getUTCDate()) + ' ' + yr(d.getUTCFullYear());
      const tStr = d => p2(d.getUTCHours()) + ':' + p2(d.getUTCMinutes()) + ':' + p2(d.getUTCSeconds()) + ' GMT+0000 (Coordinated Universal Time)';
      const bad = d => isNaN(gt.call(d));
      wrap(DP, 'toString', () => function () { return bad(this) ? 'Invalid Date' : dStr(this) + ' ' + tStr(this); });
      wrap(DP, 'toDateString', () => function () { return bad(this) ? 'Invalid Date' : dStr(this); });
      wrap(DP, 'toTimeString', () => function () { return bad(this) ? 'Invalid Date' : tStr(this); });
      for (const k of ['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']) {
        wrap(DP, k, orig => function (l, o) { return orig.call(this, l === undefined ? LOC : l, opts(o, true)); });
      }
      wrap(Number.prototype, 'toLocaleString', orig => function (l, o) { return orig.call(this, l === undefined ? LOC : l, o); });
      wrap(String.prototype, 'localeCompare', orig => function (s, l, o) { return orig.call(this, s, l === undefined ? LOC : l, o); });
      // Textos de fecha sin zona: el motor los toma como hora local; se pasan a UTC.
      const realOff = t => { try { return realTZO.call(new OD(t)); } catch (e) { return 0; } };
      const ZONED = /(?:Z|[+-]\d\d:?\d\d|GMT|UTC|\b[ECMP][SD]T)\s*(?:\([^)]*\))?\s*$/i;
      const DATE_ONLY = /^\s*[+-]?\d{4,6}(?:-\d\d(?:-\d\d)?)?\s*$/;
      wrap(OD, 'parse', orig => function (s) {
        const str = String(s);
        const t = orig.call(this, str);
        if (isNaN(t) || ZONED.test(str) || DATE_ONLY.test(str)) return t;
        return t - realOff(t) * 60000;
      });
      const PD = new Proxy(OD, {
        construct: (t, a, nt) => {
          if (a.length >= 2) return Reflect.construct(t, [OD.UTC.apply(null, a)], nt);
          if (a.length === 1 && typeof a[0] === 'string') return Reflect.construct(t, [OD.parse(a[0])], nt);
          return Reflect.construct(t, a, nt);
        },
        apply: () => DP.toString.call(new OD()),
      });
      mask(PD, OD);
      try { Object.defineProperty(DP, 'constructor', { value: PD, writable: true, configurable: true }); } catch (e) {}
      try { Object.defineProperty(window, 'Date', { value: PD, writable: true, configurable: true }); } catch (e) {}
      // Temporal (API nueva de fechas): zona UTC por defecto.
      const TN = window.Temporal && Temporal.Now;
      if (TN) {
        wrap(TN, 'timeZoneId', () => function () { return TZ; });
        for (const k of ['zonedDateTimeISO', 'plainDateTimeISO', 'plainDateISO', 'plainTimeISO']) {
          wrap(TN, k, orig => function (tz) { return orig.call(this, tz === undefined ? TZ : tz); });
        }
      }
      // Pantalla y ventana: lo mismo que mide la página (Sombra redondea ese tamaño).
      const top = (() => { try { return window.top.innerWidth >= 0 ? window.top : window; } catch (e) { return window; } })();
      const W = () => top.innerWidth, H = () => top.innerHeight, Z = () => 0;
      for (const [k, f] of [['width', W], ['height', H], ['availWidth', W], ['availHeight', H], ['availLeft', Z], ['availTop', Z], ['colorDepth', () => 24], ['pixelDepth', () => 24]]) getter(Screen.prototype, k, f);
      for (const [k, f] of [['outerWidth', W], ['outerHeight', H], ['screenX', Z], ['screenY', Z], ['screenLeft', Z], ['screenTop', Z]]) getter(window, k, f);      // Voces de lectura en voz alta y dispositivos (cámaras, micros): listas vacías.
      if (window.speechSynthesis && window.SpeechSynthesis) wrap(SpeechSynthesis.prototype, 'getVoices', () => function () { return []; });
      if (window.MediaDevices) wrap(MediaDevices.prototype, 'enumerateDevices', () => function () { return Promise.resolve([]); });
    }

    // Anuncios de YouTube (con el bloqueador activado). YouTube manda la lista de anuncios
    // dentro de los datos del vídeo: se quita antes de que el reproductor la lea. Si aun así
    // sale alguno, se salta al final y se pulsa "Saltar".
    if (__YT__ && /(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname)) {
      const ADK = ['adPlacements', 'adSlots', 'playerAds', 'adBreakHeartbeatParams'];
      const strip = (o, d) => {
        if (!o || typeof o !== 'object' || d > 4) return o;
        for (const k of ADK) if (k in o) { try { delete o[k]; } catch (e) {} }
        for (const k of ['playerResponse', 'response']) if (o[k] && typeof o[k] === 'object') strip(o[k], d + 1);
        if (Array.isArray(o)) for (const x of o) strip(x, d + 1);
        return o;
      };
      wrap(JSON, 'parse', orig => function () { return strip(orig.apply(this, arguments), 0); });
      if (window.Response) wrap(Response.prototype, 'json', orig => function () { return orig.apply(this, arguments).then(v => strip(v, 0)); });
      for (const g of ['ytInitialPlayerResponse', 'ytInitialData']) {
        let v;
        try {
          Object.defineProperty(window, g, { get() { return v; }, set(x) { v = strip(x, 0); }, configurable: true, enumerable: true });
        } catch (e) {}
      }
      const skip = () => {
        try {
          const p = document.querySelector('.html5-video-player.ad-showing, .html5-video-player.ad-interrupting');
          if (!p) return;
          const vd = p.querySelector('video');
          if (vd && isFinite(vd.duration) && vd.duration > 0) { vd.muted = true; vd.currentTime = vd.duration; }
          const b = p.querySelector('.ytp-ad-skip-button, .ytp-ad-skip-button-modern, .ytp-skip-ad-button');
          if (b) b.click();
        } catch (e) {}
      };
      setInterval(skip, 500);
    }
  } catch (e) {}
})();"#
        .replace("__SEED__", &seed.to_string())
        .replace("__PLATFORM__", platform)
        .replace("__STRICT__", if strict { "true" } else { "false" })
        .replace("__YT__", if yt { "true" } else { "false" })
        .replace("__PRIVATE__", if private { "true" } else { "false" })
}

/// Convierte lo escrito en la barra en una URL (o búsqueda).
pub fn normalize_input(input: &str, search: &str) -> String {
    let t = input.trim();
    if t.is_empty() {
        return String::new();
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower == "about:blank" {
        return t.to_string();
    }
    if !t.contains(' ') && (t.contains('.') || lower.starts_with("localhost")) && !t.starts_with('.') {
        // Un .onion va por http: ya viaja cifrado dentro de Tor y casi ninguno tiene https.
        let host = lower.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or(host, |(h, _)| h);
        let scheme = if host.trim_end_matches('.').ends_with(".onion") { "http" } else { "https" };
        return format!("{scheme}://{t}");
    }
    let q: String = url::form_urlencoded::byte_serialize(t.as_bytes()).collect();
    if search.contains("%s") {
        search.replace("%s", &q)
    } else {
        format!("{search}{q}")
    }
}

/// Límite de ventanas emergentes por pestaña: 3 cada 10 s.
fn popup_allowed(id: u32) -> bool {
    static SEEN: Mutex<Vec<(u32, std::time::Instant)>> = Mutex::new(Vec::new());
    let mut g = SEEN.lock();
    g.retain(|(_, t)| t.elapsed() < Duration::from_secs(10));
    if g.iter().filter(|(i, _)| *i == id).count() >= 3 {
        return false;
    }
    g.push((id, std::time::Instant::now()));
    true
}

fn is_onion(u: &url::Url) -> bool {
    u.host_str().is_some_and(|h| h.trim_end_matches('.').to_ascii_lowercase().ends_with(".onion"))
}

/// Aviso a la interfaz, como mucho uno cada 5 s (algunas webs lo intentan varias veces).
/// `url`: la web, para ofrecer abrirla en una pestaña normal. Solo su portada (origen): la
/// dirección completa podría llevar un identificador puesto por la web para unir tu sesión
/// de Tor con tu IP real.
fn notice_once(sh: &Shared, code: &str, url: String) {
    let url = url::Url::parse(&url).ok().filter(|u| matches!(u.scheme(), "http" | "https")).map(|u| format!("{}/", u.origin().ascii_serialization())).unwrap_or_default();
    static LAST: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());
    {
        let mut l = LAST.lock();
        l.retain(|(_, t)| t.elapsed() < Duration::from_secs(5));
        if l.iter().any(|(c, _)| c == code) {
            return;
        }
        l.push((code.to_string(), std::time::Instant::now()));
    }
    sh.emit("notice", serde_json::json!({ "code": code, "message": code, "url": url }));
}

/// Solo en pruebas (SOMBRA_SECTEST=anuncios): apagar el bloqueo por dirección completa y medir
/// cuánto tiempo gasta Sombra decidiendo (para comprobar que sigue siendo ligera).
#[cfg(debug_assertions)]
pub static URL_BLOCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
#[cfg(debug_assertions)]
pub static URL_BLOCK_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(debug_assertions)]
pub static URL_BLOCK_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(debug_assertions)]
struct UrlBlockTimer(std::time::Instant);
#[cfg(debug_assertions)]
impl Drop for UrlBlockTimer {
    fn drop(&mut self) {
        URL_BLOCK_NS.fetch_add(self.0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        URL_BLOCK_N.fetch_add(1, Ordering::Relaxed);
    }
}

fn tab_url(sh: &Shared, id: u32) -> String {
    sh.tabs.lock().list.iter().find(|t| t.id == id).map(|t| t.url.clone()).unwrap_or_default()
}

/// AutoFirma (firmar con el certificado digital en webs de la administración). Solo en
/// pestañas normales: en modo Sombra diría quién eres. Nunca se abre sola: Sombra pregunta
/// antes (una web, o un anuncio dentro de ella, no puede abrir puertos de este PC por su
/// cuenta) y la abre ella misma. Si dices que sí, la misma web en la misma pestaña puede volver
/// a abrirla durante 10 minutos sin preguntar (AutoFirma reintenta con puertos nuevos); si
/// dices que no, esa web no vuelve a preguntar en un minuto.
fn open_afirma(sh: &Arc<Shared>, id: u32, private: bool, uri: &str) {
    use std::time::Instant;
    // (pestaña, web, hasta cuándo, si dijiste que sí).
    static ANSWER: Mutex<Vec<(u32, String, Instant, bool)>> = Mutex::new(Vec::new());
    // Preguntas en curso por pestaña, con los enlaces que llegan mientras tanto (reintentos).
    static ASKING: Mutex<Option<std::collections::HashMap<u32, Vec<String>>>> = Mutex::new(None);
    if private {
        notice_once(sh, "afirmaSombra", tab_url(sh, id));
        return;
    }
    if uri.len() > 8000 || uri.chars().any(|c| c.is_control()) {
        return;
    }
    let host = host_of(&tab_url(sh, id));
    let previous = {
        let mut a = ANSWER.lock();
        a.retain(|(_, _, until, _)| Instant::now() < *until);
        a.iter().find(|(t, h, _, _)| *t == id && *h == host).map(|(_, _, _, yes)| *yes)
    };
    match previous {
        Some(true) => {
            sh.start_afirma(uri);
            launch_uri(uri);
            return;
        }
        Some(false) => return,
        None => {}
    }
    {
        let mut g = ASKING.lock();
        let m = g.get_or_insert_with(Default::default);
        if let Some(waiting) = m.get_mut(&id) {
            if waiting.len() < 8 {
                waiting.push(uri.to_string());
            }
            return;
        }
        m.insert(id, vec![uri.to_string()]);
    }
    let sh2 = sh.clone();
    tauri::async_runtime::spawn(async move {
        // En Windows se mira si está instalada (registra el protocolo afirma://). En Linux no:
        // según cómo se instale (snap, flatpak...) la comprobación falla aunque esté.
        let installed = !cfg!(windows) || tauri::async_runtime::spawn_blocking(crate::autofirma_installed).await.unwrap_or(false);
        let ok = if installed {
            sh2.ask_user("afirma", serde_json::json!({ "host": host.clone() }), format!("{host} quiere abrir AutoFirma")).await
        } else {
            notice_once(&sh2, "afirmaMissing", String::new());
            false
        };
        let uris = ASKING.lock().as_mut().and_then(|m| m.remove(&id)).unwrap_or_default();
        let until = Instant::now() + Duration::from_secs(if ok { 600 } else { 60 });
        ANSWER.lock().push((id, host, until, ok));
        if ok {
            for u in &uris {
                sh2.start_afirma(u);
            }
            sh2.sec("afirma", serde_json::json!({}), "AutoFirma: la web puede hablar con ella en este PC durante 10 minutos".into());
            if let Some(last) = uris.last() {
                launch_uri(last);
            }
        }
    });
}

/// Enlaces de correo (mailto:) y de teléfono (tel:): se abren con el programa del sistema,
/// pero antes se pregunta (una web podría abrir apps sin parar). En modo Sombra el aviso
/// recuerda que ese programa no va por Tor.
fn open_contact(sh: &Arc<Shared>, id: u32, private: bool, uri: &str) {
    use std::collections::HashSet;
    // Una sola pregunta a la vez por pestaña.
    static ASKING: Mutex<Option<HashSet<u32>>> = Mutex::new(None);
    if uri.len() > 4000 || uri.chars().any(|c| c.is_control()) {
        return;
    }
    let lower = uri.to_ascii_lowercase();
    let (app, rest) = if let Some(r) = lower.strip_prefix("mailto:").map(|_| &uri[7..]) {
        ("mail", r)
    } else if let Some(r) = lower.strip_prefix("tel:").map(|_| &uri[4..]) {
        ("phone", r)
    } else {
        return;
    };
    if !ASKING.lock().get_or_insert_with(HashSet::new).insert(id) {
        return;
    }
    // A quién (sin el asunto ni el texto), para el aviso.
    let to: String = percent_decode(rest.split('?').next().unwrap_or("")).chars().filter(|c| !c.is_control()).take(80).collect();
    // Correo: solo destinatario, copia visible (cc), asunto y texto. Fuera las copias ocultas
    // (bcc) y los adjuntos (attach), que algunos programas aceptan sin que se vea.
    let uri = if app == "mail" { mail_uri(rest) } else { uri.to_string() };
    let host = host_of(&tab_url(sh, id));
    let kind = if private { format!("{app}Sombra") } else { app.to_string() };
    let sh2 = sh.clone();
    tauri::async_runtime::spawn(async move {
        let msg = format!("{host} quiere abrir otro programa ({app}): {to}");
        let ok = sh2.ask_user(&kind, serde_json::json!({ "host": host, "to": if to.is_empty() { "—".into() } else { to } }), msg).await;
        if let Some(s) = ASKING.lock().as_mut() {
            s.remove(&id);
        }
        if ok {
            launch_uri(&uri);
        }
    });
}

/// Archivos que ejecutan código al abrirlos: Windows pide confirmación antes de guardarlos.
#[cfg_attr(not(windows), allow(dead_code))]
fn runs_code(path: &str) -> bool {
    const EXT: &[&str] = &[
        "exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "bat", "cmd", "com", "scr", "pif",
        "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "jar", "dll", "cpl", "msc", "lnk",
        "reg", "inf", "application", "appref-ms", "gadget", "iso", "img", "vhd", "vhdx", "chm", "sct",
        "msp", "mst", "psc1",
    ];
    std::path::Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| EXT.contains(&e.as_str()))
}

/// mailto: limpio, a partir de lo que va detrás de "mailto:".
fn mail_uri(rest: &str) -> String {
    let (addr, query) = rest.split_once('?').unwrap_or((rest, ""));
    let keep: Vec<&str> = query
        .split('&')
        .filter(|kv| matches!(kv.split('=').next().unwrap_or("").to_ascii_lowercase().as_str(), "subject" | "body" | "cc"))
        .collect();
    if keep.is_empty() {
        format!("mailto:{addr}")
    } else {
        format!("mailto:{addr}?{}", keep.join("&"))
    }
}

/// Quita los %XX de una dirección (el "+" de un teléfono se queda como está).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Abre una dirección (mailto:, tel:) con el programa que tenga el sistema para ella.
fn launch_uri(uri: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", uri]).creation_flags(CREATE_NO_WINDOW).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(uri).spawn();
    }
}

/// Modo pruebas encendido y el certificado de esta web lo ha firmado de verdad Burp
/// (comprobado con el certificado que dio el propio Burp, ver burp.rs).
#[cfg(windows)]
fn burp_cert(sh: &Shared, a: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ServerCertificateErrorDetectedEventArgs, host: &str) -> bool {
    let Some(ca) = sh.burp.lock().as_ref().and_then(|b| b.ca.clone()) else { return false };
    unsafe {
        let Ok(cert) = a.ServerCertificate() else { return false };
        let mut p = windows_core::PWSTR::null();
        if cert.ToPemEncoding(&mut p).is_err() {
            return false;
        }
        let leaf = webview2_com::take_pwstr(p);
        let mut chain = Vec::new();
        if let Ok(c) = cert.PemEncodedIssuerCertificateChain() {
            let mut n = 0u32;
            let _ = c.Count(&mut n);
            for i in 0..n.min(8) {
                let mut p = windows_core::PWSTR::null();
                if c.GetValueAtIndex(i, &mut p).is_ok() {
                    chain.push(webview2_com::take_pwstr(p));
                }
            }
        }
        crate::burp::issued_by(&ca, &leaf, &chain, host, rustls::pki_types::UnixTime::now())
    }
}

/// Orden del protocolo del motor en una sesión hija (un Worker o un iframe de otra web).
/// `then` se llama siempre al acabar, también si falla: un Worker parado no debe quedarse así.
#[cfg(windows)]
unsafe fn cdp_session(
    c: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_11,
    sid: &str,
    method: &str,
    params: &str,
    then: Option<Box<dyn FnOnce()>>,
) {
    let w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let (s, m, p) = (w(sid), w(method), w(params));
    let then = std::rc::Rc::new(std::cell::RefCell::new(then));
    let t2 = then.clone();
    let h = webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, _| {
        if let Some(f) = t2.borrow_mut().take() {
            f();
        }
        Ok(())
    }));
    let r = c.CallDevToolsProtocolMethodForSession(
        windows_core::PCWSTR(s.as_ptr()),
        windows_core::PCWSTR(m.as_ptr()),
        windows_core::PCWSTR(p.as_ptr()),
        &h,
    );
    if r.is_err() {
        if let Some(f) = then.borrow_mut().take() {
            f();
        }
    }
}

/// Web Workers: el script de privacidad no les llega, así que una web podía sacar la huella real
/// de canvas o WebGL desde un Worker. El motor para cada Worker nuevo; Sombra le pone una pausa
/// justo antes de su primera línea, le mete el ruido (WORKER_FP_JS) y lo deja seguir. (Meterlo
/// con el Worker aún parado no vale: todavía no existe donde ejecutarlo y se quedaba colgado.)
/// Lo mismo dentro de los iframes de otras webs (van en otro proceso).
#[cfg(windows)]
unsafe fn worker_hooks(core: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2, private: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2DevToolsProtocolEventReceivedEventArgs2, ICoreWebView2_11};
    use windows_core::{Interface, PCWSTR, PWSTR};
    const AUTO: &str = r#"{"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true}"#;
    let Ok(c11) = core.cast::<ICoreWebView2_11>() else { return };
    let receiver = |name: &str| {
        let ev: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        core.GetDevToolsProtocolEventReceiver(PCWSTR(ev.as_ptr())).ok()
    };
    let (Some(attached), Some(paused)) = (receiver("Target.attachedToTarget"), receiver("Debugger.paused")) else { return };
    // Workers en pausa esperando el ruido (solo esos: cualquier otra pausa no es de Sombra).
    let waiting: std::rc::Rc<std::cell::RefCell<std::collections::HashSet<String>>> = Default::default();
    // Todos los Workers vistos: si alguno se para otra vez (no debería), se le deja seguir.
    let known: std::rc::Rc<std::cell::RefCell<std::collections::HashSet<String>>> = Default::default();
    let mut token = 0i64;
    let expr = serde_json::json!({ "expression": WORKER_FP_JS.replace("__SEED__", &fp_seed(private).to_string()), "silent": true }).to_string();
    let (c, w, k) = (c11.clone(), waiting.clone(), known.clone());
    let ok_paused = paused.add_DevToolsProtocolEventReceived(
        &webview2_com::DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(a) = args else { return Ok(()) };
            let Ok(a2) = a.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>() else { return Ok(()) };
            let mut p = PWSTR::null();
            if a2.SessionId(&mut p).is_err() {
                return Ok(());
            }
            let sid = webview2_com::take_pwstr(p);
            if !w.borrow_mut().remove(&sid) {
                if k.borrow().contains(&sid) {
                    cdp_session(&c, &sid, "Debugger.resume", "{}", None);
                }
                return Ok(());
            }
            // Pase lo que pase con el ruido, el Worker sigue (sin depurador, para que no se pare más).
            let (c2, s2) = (c.clone(), sid.clone());
            let go: Box<dyn FnOnce()> = Box::new(move || {
                cdp_session(&c2, &s2, "Debugger.disable", "{}", None);
                cdp_session(&c2, &s2, "Debugger.resume", "{}", None);
            });
            cdp_session(&c, &sid, "Runtime.evaluate", &expr, Some(go));
            Ok(())
        })),
        &mut token,
    );
    if ok_paused.is_err() {
        return; // sin quien los deje seguir, no se piden Workers parados
    }
    let (c, w, k) = (c11.clone(), waiting.clone(), known.clone());
    let ok_attached = attached.add_DevToolsProtocolEventReceived(
        &webview2_com::DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(a) = args else { return Ok(()) };
            let mut p = PWSTR::null();
            if a.ParameterObjectAsJson(&mut p).is_err() {
                return Ok(());
            }
            let v: serde_json::Value = serde_json::from_str(&webview2_com::take_pwstr(p)).unwrap_or_default();
            let Some(sid) = v["sessionId"].as_str().map(str::to_owned) else { return Ok(()) };
            if matches!(v["targetInfo"]["type"].as_str(), Some("worker" | "shared_worker" | "service_worker")) {
                w.borrow_mut().insert(sid.clone());
                {
                    let mut kn = k.borrow_mut();
                    if kn.len() > 5000 {
                        kn.clear();
                    }
                    kn.insert(sid.clone());
                }
                cdp_session(&c, &sid, "Debugger.enable", "{}", None);
                cdp_session(&c, &sid, "Debugger.setInstrumentationBreakpoint", r#"{"instrumentation":"beforeScriptExecution"}"#, None);
            }
            // Workers creados dentro de este Worker o de este iframe de otra web: también se
            // paran y se tratan (si no, un Worker dentro de otro se saltaba el ruido).
            cdp_session(&c, &sid, "Target.setAutoAttach", AUTO, None);
            cdp_session(&c, &sid, "Runtime.runIfWaitingForDebugger", "{}", None);
            Ok(())
        })),
        &mut token,
    );
    if ok_attached.is_err() {
        return;
    }
    let m: Vec<u16> = "Target.setAutoAttach".encode_utf16().chain(Some(0)).collect();
    let p: Vec<u16> = AUTO.encode_utf16().chain(Some(0)).collect();
    let _ = core.CallDevToolsProtocolMethod(
        PCWSTR(m.as_ptr()),
        PCWSTR(p.as_ptr()),
        &webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|hr, _| {
            if hr.is_err() {
                log::warn!("Target.setAutoAttach: {hr:?}");
            }
            Ok(())
        })),
    );
}

/// Windows (WebView2): certificado digital y apps externas.
/// - Modo Sombra: nunca se envía el certificado ni se abre ninguna app (dirían quién eres).
/// - Modo normal: el motor te deja elegir el certificado (ventana de Windows); de las apps
///   externas solo AutoFirma, también desde los recuadros de la página.
#[cfg(windows)]
fn windows_hooks(pw: tauri::webview::PlatformWebview, sh: Arc<Shared>, id: u32, private: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_18, ICoreWebView2_4, ICoreWebView2_5, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON,
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED, COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
        COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
        COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, COREWEBVIEW2_PHYSICAL_KEY_STATUS,
    };
    use webview2_com::{
        AcceleratorKeyPressedEventHandler, BytesReceivedChangedEventHandler, ClientCertificateRequestedEventHandler,
        ContainsFullScreenElementChangedEventHandler, DownloadStartingEventHandler, LaunchingExternalUriSchemeEventHandler,
        StateChangedEventHandler,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
    use windows_core::{Interface, BOOL, PWSTR};
    unsafe {
        let controller = pw.controller();
        let Ok(core) = controller.CoreWebView2() else { return };
        let mut token = 0i64;
        // Modo Sombra: la hora (UTC), el idioma (inglés) y los núcleos (4) se fijan en el motor,
        // no solo en el script de privacidad: así también los ven igual los Web Workers, a los
        // que el script no llega (antes delataban la zona horaria real).
        if private {
            let strict = sh.settings.lock().fp_strict;
            let mut cmds = vec![("Emulation.setHardwareConcurrencyOverride", r#"{"hardwareConcurrency":4}"#)];
            if strict {
                cmds.push(("Emulation.setTimezoneOverride", r#"{"timezoneId":"UTC"}"#));
                cmds.push(("Emulation.setLocaleOverride", r#"{"locale":"en-US"}"#));
            }
            for (method, params) in cmds {
                let m: Vec<u16> = method.encode_utf16().chain(Some(0)).collect();
                let p: Vec<u16> = params.encode_utf16().chain(Some(0)).collect();
                let r = core.CallDevToolsProtocolMethod(
                    windows_core::PCWSTR(m.as_ptr()),
                    windows_core::PCWSTR(p.as_ptr()),
                    &webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, _| {
                        if hr.is_err() {
                            log::warn!("{method}: {hr:?}");
                        }
                        Ok(())
                    })),
                );
                if let Err(e) = r {
                    log::warn!("{method}: {e}");
                }
            }
        }
        worker_hooks(&core, private);
        // Cookies de terceros: WebView2 no tiene un ajuste para bloquearlas todas; se usa su
        // prevención de seguimiento estricta (cookies y almacenamiento de los rastreadores
        // conocidos bloqueados en todas las webs). Vale para todo el perfil del modo.
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2Profile3, ICoreWebView2_13, COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
                COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
            };
            let level = if sh.settings.lock().block_3p_cookies {
                COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT
            } else {
                COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED
            };
            if let Ok(p) = core.cast::<ICoreWebView2_13>().and_then(|c| c.Profile()).and_then(|p| p.cast::<ICoreWebView2Profile3>()) {
                let _ = p.SetPreferredTrackingPreventionLevel(level);
            }
        }
        // Icono de la web (solo pestañas normales): el que ya ha descargado el motor, sin
        // ninguna petición más.
        if !private {
            use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2_15, COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG};
            use webview2_com::{FaviconChangedEventHandler, GetFaviconCompletedHandler};
            if let Ok(c15) = core.cast::<ICoreWebView2_15>() {
                let (sh2, c15b) = (sh.clone(), c15.clone());
                let _ = c15.add_FaviconChanged(
                    &FaviconChangedEventHandler::create(Box::new(move |_, _| {
                        let sh3 = sh2.clone();
                        let _ = c15b.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |hr, stream| {
                                let mut png = Vec::new();
                                if let (Ok(()), Some(st)) = (hr, stream) {
                                    let mut chunk = [0u8; 8192];
                                    loop {
                                        let mut n = 0u32;
                                        let r = st.Read(chunk.as_mut_ptr() as _, chunk.len() as u32, Some(&mut n));
                                        if r.is_err() || n == 0 || png.len() > MAX_FAVICON {
                                            break;
                                        }
                                        png.extend_from_slice(&chunk[..n as usize]);
                                    }
                                }
                                set_favicon(&sh3, id, Some(&png));
                                Ok(())
                            })),
                        );
                        Ok(())
                    })),
                    &mut token,
                );
            }
        }
        // Atajos de Sombra con el foco dentro de la página.
        {
            let sh2 = sh.clone();
            let _ = controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    a.KeyEventKind(&mut kind)?;
                    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                        return Ok(());
                    }
                    let mut st = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    a.PhysicalKeyStatus(&mut st)?;
                    // Mantener la tecla pulsada no repite el atajo (no abre veinte pestañas).
                    if st.WasKeyDown.as_bool() {
                        return Ok(());
                    }
                    let mut vk = 0u32;
                    a.VirtualKey(&mut vk)?;
                    let key = match vk {
                        0x41..=0x5A => Key::Ch((vk as u8 + 32) as char),
                        0x70..=0x7B => Key::F((vk - 0x6F) as u8),
                        0x09 => Key::Tab,
                        0x24 => Key::Home,
                        0x2E => Key::Delete,
                        _ => Key::Other,
                    };
                    let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                    let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    if let Some(name) = shortcut(key, ctrl, shift, st.IsMenuKeyDown.as_bool()) {
                        a.SetHandled(true)?;
                        run_shortcut(&sh2, name);
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
        // Pantalla completa de verdad (vídeos).
        if let Some(app) = sh.app.get().cloned() {
            let sh2 = sh.clone();
            let _ = core.add_ContainsFullScreenElementChanged(
                &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(s) = sender {
                        let mut on = BOOL::default();
                        s.ContainsFullScreenElement(&mut on)?;
                        set_fullscreen(&app, &sh2, id, on.as_bool());
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
        // Certificado no válido: el motor enseña su aviso («Su conexión no es privada») y deja
        // seguir. Sombra lo apunta para que el candado no salga verde en esa web.
        if let Ok(w14) = core.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_14>() {
            let sh2 = sh.clone();
            let _ = w14.add_ServerCertificateErrorDetected(
                &webview2_com::ServerCertificateErrorDetectedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut p = PWSTR::null();
                        if a.RequestUri(&mut p).is_ok() {
                            let uri = webview2_com::take_pwstr(p);
                            if let Some(h) = url::Url::parse(&uri).ok().and_then(|u| u.host_str().map(str::to_owned)) {
                                // Modo pruebas (solo pestañas normales): el certificado que pone Burp
                                // para poder leer la web se acepta, pero solo si lo firmó de verdad Burp.
                                if !private && burp_cert(&sh2, &a, &h) {
                                    let _ = a.SetAction(webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW);
                                    return Ok(());
                                }
                                // Se apunta para toda la sesión (no se pisa con la de otra web de la página).
                                {
                                    let mut bad = sh2.cert_bad_hosts.lock();
                                    if bad.len() < CERT_BAD_MAX {
                                        bad.insert(h.trim_end_matches('.').to_ascii_lowercase());
                                    }
                                }
                                update_tab(&sh2, id, |t| t.cert_bad = h);
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
        if private {
            if let Ok(w5) = core.cast::<ICoreWebView2_5>() {
                let sh2 = sh.clone();
                let _ = w5.add_ClientCertificateRequested(
                    &ClientCertificateRequestedEventHandler::create(Box::new(move |_, args| {
                        if let Some(a) = args {
                            a.SetCancel(true)?;
                            notice_once(&sh2, "certSombra", tab_url(&sh2, id));
                        }
                        Ok(())
                    })),
                    &mut token,
                );
            }
        }
        // Descargas: progreso, tiempo que queda y carpeta, en la barra de descargas de Sombra
        // (en lugar del aviso propio de WebView2, que se dibujaría dentro de la página).
        // Cuándo empezó la última descarga de esta pestaña: un enlace que acaba en descarga
        // termina como navegación "fallida", y no debe salir la página de error.
        // (Reloj monótono: no le afectan los cambios de hora. u64::MAX = ninguna todavía.)
        let last_download = Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
        let base = std::time::Instant::now();
        let now_ms = move || base.elapsed().as_millis() as u64;
        if let Ok(w4) = core.cast::<ICoreWebView2_4>() {
            let sh2 = sh.clone();
            let last_dl = last_download.clone();
            let _ = w4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    last_dl.store(now_ms(), Ordering::Relaxed);
                    let op = a.DownloadOperation()?;
                    let mut p = PWSTR::null();
                    a.ResultFilePath(&mut p)?;
                    let path = webview2_com::take_pwstr(p);
                    // Programas (.exe, .msi...): Windows los retiene al 100 % hasta que alguien
                    // dice "Conservar" en el aviso del motor. Ese aviso se deja ver (si se
                    // ocultara, la descarga se quedaría parada para siempre).
                    a.SetHandled(!runs_code(&path))?;
                    let mut total = 0i64;
                    op.TotalBytesToReceive(&mut total)?;
                    let did = crate::downloads::start(&sh2, private, &path, total.max(0) as u64);
                    let mut tok = 0i64;
                    let sh3 = sh2.clone();
                    op.add_BytesReceivedChanged(
                        &BytesReceivedChangedEventHandler::create(Box::new(move |s, _| {
                            if let Some(o) = s {
                                let (mut r, mut t) = (0i64, 0i64);
                                o.BytesReceived(&mut r)?;
                                o.TotalBytesToReceive(&mut t)?;
                                crate::downloads::progress(&sh3, did, r.max(0) as u64, t.max(0) as u64);
                            }
                            Ok(())
                        })),
                        &mut tok,
                    )?;
                    let sh3 = sh2.clone();
                    op.add_StateChanged(
                        &StateChangedEventHandler::create(Box::new(move |s, _| {
                            let Some(o) = s else { return Ok(()) };
                            let mut st = COREWEBVIEW2_DOWNLOAD_STATE::default();
                            o.State(&mut st)?;
                            let mut p = PWSTR::null();
                            if o.ResultFilePath(&mut p).is_ok() {
                                crate::downloads::set_path(&sh3, did, &webview2_com::take_pwstr(p));
                            }
                            if st == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                                let mut r = 0i64;
                                o.BytesReceived(&mut r)?;
                                crate::downloads::progress(&sh3, did, r.max(0) as u64, 0);
                                crate::downloads::finish(&sh3, did, "done");
                                crate::downloads::drop_native(did);
                            } else if st == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                                let mut why = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                                o.InterruptReason(&mut why)?;
                                let cancelled = why == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED;
                                crate::downloads::finish(&sh3, did, if cancelled { "cancelled" } else { "failed" });
                                crate::downloads::drop_native(did);
                            }
                            Ok(())
                        })),
                        &mut tok,
                    )?;
                    crate::downloads::keep_native(did, op);
                    Ok(())
                })),
                &mut token,
            );
        }
        // Web que no se puede abrir: página de error de Sombra. Los errores de certificado
        // siguen con la página del motor (deja ver los detalles y decidir).
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::*;
            use webview2_com::NavigationCompletedEventHandler;
            let sh2 = sh.clone();
            let last_dl = last_download.clone();
            let _ = core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |webview, args| {
                    let Some(a) = args else { return Ok(()) };
                    let mut ok = BOOL::default();
                    a.IsSuccess(&mut ok)?;
                    if ok.as_bool() {
                        return Ok(());
                    }
                    // El enlace era una descarga (empezada hace un momento): la web sigue ahí.
                    let t = last_dl.load(Ordering::Relaxed);
                    if t != u64::MAX && now_ms().saturating_sub(t) < 5000 {
                        return Ok(());
                    }
                    // Si el servidor ha contestado (un 404, una descarga...), no es esto.
                    if let Ok(a2) = a.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                        let mut code = 0i32;
                        if a2.HttpStatusCode(&mut code).is_ok() && code != 0 {
                            return Ok(());
                        }
                    }
                    let mut st = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    a.WebErrorStatus(&mut st)?;
                    let code = match st {
                        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => "dns",
                        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => "timeout",
                        COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => "offline",
                        COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
                        | COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED
                        | COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED
                        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT
                        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED
                        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID
                        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED
                        | COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS => return Ok(()),
                        _ => "connect",
                    };
                    let failed = webview.as_ref().and_then(|w| {
                        let mut p = PWSTR::null();
                        unsafe { w.Source(&mut p) }.ok().map(|_| webview2_com::take_pwstr(p))
                    });
                    set_load_error(&sh2, id, code, failed);
                    Ok(())
                })),
                &mut token,
            );
        }
        // Permisos (cámara, micrófono, ubicación, notificaciones). Modo Sombra: todo denegado.
        // Modo normal: lo contestado antes para esa web, o se pregunta (y se recuerda). Lo
        // demás (portapapeles, sensores...) se deniega, como hasta ahora.
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2PermissionRequestedEventArgs3, COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
                COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
                COREWEBVIEW2_PERMISSION_STATE_ALLOW, COREWEBVIEW2_PERMISSION_STATE_DENY,
            };
            use webview2_com::PermissionRequestedEventHandler;
            let sh2 = sh.clone();
            let _ = core.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    // Sombra decide y WebView2 no guarda nada por su cuenta (así, quitar un
                    // permiso en Ajustes vale de verdad).
                    if let Ok(a3) = a.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                        let _ = a3.SetSavesInProfile(false);
                    }
                    let mut k = COREWEBVIEW2_PERMISSION_KIND::default();
                    a.PermissionKind(&mut k)?;
                    let perm = match k {
                        COREWEBVIEW2_PERMISSION_KIND_CAMERA => Some("camera"),
                        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Some("microphone"),
                        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => Some("geolocation"),
                        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => Some("notifications"),
                        _ => None,
                    };
                    let mut p = PWSTR::null();
                    a.Uri(&mut p)?;
                    let origin = crate::state::origin_of(&webview2_com::take_pwstr(p));
                    let (Some(perm), Some(origin), false) = (perm, origin, private) else {
                        a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        return Ok(());
                    };
                    if let Some(allow) = sh2.site_perm(&origin, perm) {
                        a.SetState(if allow { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY })?;
                        return Ok(());
                    }
                    // Hay que preguntar: la petición espera (aplazada) a la respuesta.
                    let deferral = a.GetDeferral()?;
                    let rid = crate::downloads::keep_perm_request(a.clone(), deferral);
                    let sh3 = sh2.clone();
                    tauri::async_runtime::spawn(async move {
                        let allow = sh3.decide_permission(origin, perm).await;
                        if let Some(app) = sh3.app.get() {
                            let _ = app.run_on_main_thread(move || crate::downloads::finish_perm_request(rid, allow));
                        }
                    });
                    Ok(())
                })),
                &mut token,
            );
        }
        // Clic derecho en un enlace (pestañas normales): "Abrir enlace en modo Sombra", justo
        // debajo de "Abrir vínculo en una ventana nueva".
        if !private {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2Environment9, ICoreWebView2_11, ICoreWebView2_2, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
            };
            use webview2_com::{ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler};
            let env = core.cast::<ICoreWebView2_2>().and_then(|c| c.Environment()).and_then(|e| e.cast::<ICoreWebView2Environment9>());
            if let (Ok(c11), Ok(env)) = (core.cast::<ICoreWebView2_11>(), env) {
                let sh2 = sh.clone();
                let _ = c11.add_ContextMenuRequested(
                    &ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
                        let Some(a) = args else { return Ok(()) };
                        let target = a.ContextMenuTarget()?;
                        let mut has = BOOL::default();
                        target.HasLinkUri(&mut has)?;
                        if !has.as_bool() {
                            return Ok(());
                        }
                        let mut p = PWSTR::null();
                        target.LinkUri(&mut p)?;
                        let link = webview2_com::take_pwstr(p);
                        if !(link.starts_with("https://") || link.starts_with("http://")) {
                            return Ok(());
                        }
                        let label: Vec<u16> = open_in_sombra_label(&sh2).encode_utf16().chain(Some(0)).collect();
                        let item = env.CreateContextMenuItem(
                            windows_core::PCWSTR(label.as_ptr()),
                            None::<&windows::Win32::System::Com::IStream>,
                            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
                        )?;
                        let sh3 = sh2.clone();
                        let mut tk = 0i64;
                        item.add_CustomItemSelected(
                            &CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                                open_link_in_sombra(&sh3, link.clone());
                                Ok(())
                            })),
                            &mut tk,
                        )?;
                        let items = a.MenuItems()?;
                        let mut n = 0u32;
                        items.Count(&mut n)?;
                        let mut pos = 0u32;
                        for i in 0..n {
                            let mut name = PWSTR::null();
                            if items.GetValueAtIndex(i).and_then(|it| it.Name(&mut name)).is_ok() && webview2_com::take_pwstr(name) == "openLinkInNewWindow" {
                                pos = i + 1;
                                break;
                            }
                        }
                        items.InsertValueAtIndex(pos, &item)?;
                        Ok(())
                    })),
                    &mut token,
                );
            }
        }
        // Publicidad y rastreadores con la dirección completa de cada petición (el proxy solo ve
        // el nombre del servidor, así que las reglas por ruta de las listas no actuaban y se
        // colaban los anuncios de redes que cambian de servidor). La página principal (DOCUMENT)
        // no se toca: nunca se bloquea la web que abres tú.
        {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2_2, ICoreWebView2_22, COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            };
            let env = core.cast::<ICoreWebView2_2>().and_then(|c| c.Environment());
            let filter = windows_core::w!("*");
            let added = match core.cast::<ICoreWebView2_22>() {
                Ok(c22) => c22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    filter,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                ),
                Err(_) => core.AddWebResourceRequestedFilter(filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL),
            };
            match (added, env) {
                (Ok(()), Ok(env)) => {
                    let sh2 = sh.clone();
                    let _ = core.add_WebResourceRequested(
                        &webview2_com::WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                            let Some(a) = args else { return Ok(()) };
                            // Solo HTTPS, en cualquier puerto: el proxy solo puede frenar el 80 (no
                            // sabe si lo demás va cifrado), y una web podía pedir http://…:8080 sin
                            // cifrar. Aquí se ve la dirección completa. Mismas excepciones que el proxy.
                            if sh2.settings.lock().https_only {
                                let mut p = PWSTR::null();
                                a.Request()?.Uri(&mut p)?;
                                if let Ok(u) = url::Url::parse(&webview2_com::take_pwstr(p)) {
                                    let h = u.host_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
                                    if matches!(u.scheme(), "http" | "ws")
                                        && !h.is_empty()
                                        && !h.ends_with(".onion")
                                        && !crate::proxy::is_local(&h)
                                        && !crate::proxy::cert_download(&h)
                                        && !sh2.http_allowed(&h, private)
                                    {
                                        sh2.stats.page_blocked.fetch_add(1, Ordering::Relaxed);
                                        let resp = env.CreateWebResourceResponse(None, 403, windows_core::w!("Blocked"), windows_core::w!(""))?;
                                        a.SetResponse(&resp)?;
                                        return Ok(());
                                    }
                                }
                            }
                            if !sh2.blocking_enabled.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            #[cfg(debug_assertions)]
                            if !URL_BLOCK.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            #[cfg(debug_assertions)]
                            let _t = UrlBlockTimer(std::time::Instant::now());
                            let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                            a.ResourceContext(&mut ctx)?;
                            let kind = match ctx {
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => return Ok(()),
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
                                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
                                _ => "other",
                            };
                            let mut p = PWSTR::null();
                            a.Request()?.Uri(&mut p)?;
                            let uri = webview2_com::take_pwstr(p);
                            if !(uri.starts_with("https://") || uri.starts_with("http://") || uri.starts_with("wss://") || uri.starts_with("ws://")) {
                                return Ok(());
                            }
                            let Some(b) = sh2.blocker() else { return Ok(()) };
                            let page = tab_url(&sh2, id);
                            let page = if page.starts_with("http") { page } else { uri.clone() };
                            let host = url::Url::parse(&uri).ok().and_then(|u| u.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase())).unwrap_or_default();
                            let apartada = !host.is_empty() && sh2.ad_hosts.lock().contains(&host);
                            let k = if apartada { Some(crate::blocker::BlockKind::Ad) } else { b.check_url(&uri, &page, kind) };
                            // Red de anuncios pillada por una regla propia: se aparta entera (sus
                            // imágenes, datos y siguientes scripts, se llamen como se llamen).
                            if !apartada && k.is_some() && kind == "script" && !host.is_empty() && b.own_hit(&uri, &page, kind) {
                                let mut ah = sh2.ad_hosts.lock();
                                if ah.len() < 500 {
                                    ah.insert(host.clone());
                                }
                            }
                            if let Some(k) = k {
                                match k {
                                    crate::blocker::BlockKind::Ad => sh2.stats.ads.fetch_add(1, Ordering::Relaxed),
                                    crate::blocker::BlockKind::Tracker => sh2.stats.trackers.fetch_add(1, Ordering::Relaxed),
                                };
                                sh2.stats.page_blocked.fetch_add(1, Ordering::Relaxed);
                                let resp = env.CreateWebResourceResponse(None, 403, windows_core::w!("Blocked"), windows_core::w!(""))?;
                                a.SetResponse(&resp)?;
                            }
                            Ok(())
                        })),
                        &mut token,
                    );
                }
                (Err(e), _) | (_, Err(e)) => log::warn!("bloqueo por dirección completa no disponible: {e}"),
            }
        }
        if let Ok(w18) = core.cast::<ICoreWebView2_18>() {
            let _ = w18.add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    let mut p = PWSTR::null();
                    a.Uri(&mut p)?;
                    let uri = webview2_com::take_pwstr(p);
                    // Nunca lo abre el motor: Sombra pregunta y abre ella misma AutoFirma, el
                    // correo y el teléfono (los demás programas, no).
                    a.SetCancel(true)?;
                    if uri.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("afirma:")) {
                        open_afirma(&sh, id, private, &uri);
                    } else {
                        open_contact(&sh, id, private, &uri);
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
    }
}

/// Icono de WebKit (imagen cairo) en PNG de 32 px como mucho.
#[cfg(target_os = "linux")]
fn surface_png(s: &gtk::cairo::Surface) -> Option<Vec<u8>> {
    let img = gtk::cairo::ImageSurface::try_from(s.clone()).ok()?;
    let (w, h) = (img.width(), img.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let pb = gtk::gdk::pixbuf_get_from_surface(&img, 0, 0, w, h)?;
    // 32 px bastan (se ve a 16 px; 32 para pantallas de alta densidad).
    let pb = if w > 32 || h > 32 { pb.scale_simple(32, 32, gtk::gdk_pixbuf::InterpType::Bilinear)? } else { pb };
    pb.save_to_bufferv("png", &[]).ok()
}

/// Descargas en Linux: el contexto web (uno por modo) avisa de cada una. Se engancha una sola
/// vez por contexto (se marca con un dato propio).
#[cfg(target_os = "linux")]
fn linux_downloads(wv: &webkit2gtk::WebView, sh: &Arc<Shared>, private: bool) {
    use crate::downloads as dl;
    use gtk::glib::prelude::*;
    use webkit2gtk::{DownloadExt, URIRequestExt, URIResponseExt, WebContextExt, WebViewExt};
    let Some(ctx) = wv.context() else { return };
    // SAFETY: el dato solo lo pone y lo lee este código, siempre como bool.
    unsafe {
        if ctx.data::<bool>("sombra-downloads").is_some() {
            return;
        }
        ctx.set_data("sombra-downloads", true);
    }
    let sh = sh.clone();
    ctx.connect_download_started(move |_, d| {
        let total = d.response().map_or(0, |r| r.content_length());
        // Nombre: el que da la web (Content-Disposition) o el final de la dirección.
        let from_url = d.request().and_then(|r| r.uri()).map(|u| u.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string()).unwrap_or_default();
        let name = d.response().and_then(|r| r.suggested_filename()).map(|n| n.to_string()).filter(|n| !n.is_empty()).unwrap_or(from_url);
        // A la carpeta de descargas del sistema y sin pisar archivos que ya existan. (Si el
        // sistema no tiene carpeta de descargas configurada, WebKit decide; la barra de
        // descargas muestra siempre la carpeta real, que llega en "created-destination".)
        let dest = dl::free_path(&dl::folder(), &name);
        if let Ok(uri) = gtk::glib::filename_to_uri(&dest, None) {
            d.set_destination(&uri);
        }
        let did = dl::start(&sh, private, &dest.to_string_lossy(), total);
        dl::keep_native(did, d.clone());
        let s = sh.clone();
        d.connect_created_destination(move |_, dest| {
            if let Ok((p, _)) = gtk::glib::filename_from_uri(dest) {
                dl::set_path(&s, did, &p.to_string_lossy());
            }
        });
        let s = sh.clone();
        d.connect_received_data(move |d, _| {
            dl::progress(&s, did, d.received_data_length(), d.response().map_or(0, |r| r.content_length()));
        });
        let s = sh.clone();
        d.connect_failed(move |_, e| {
            let cancelled = e.matches(webkit2gtk::DownloadError::CancelledByUser);
            dl::finish(&s, did, if cancelled { "cancelled" } else { "failed" });
            dl::drop_native(did);
        });
        let s = sh.clone();
        d.connect_finished(move |d| {
            dl::progress(&s, did, d.received_data_length(), 0);
            dl::finish(&s, did, "done");
            dl::drop_native(did);
        });
    });
}

/// Tecla pulsada dentro de una página (Windows y Linux la traducen a esto).
#[derive(Clone, Copy, PartialEq)]
pub enum Key {
    Ch(char),
    F(u8),
    Tab,
    Home,
    Delete,
    Other,
}

/// Atajos de Sombra que funcionan también con el foco dentro de la página (como en Chrome).
/// La página no los recibe. Los nombres son los que entiende la interfaz (runShortcut).
pub fn shortcut(k: Key, ctrl: bool, shift: bool, alt: bool) -> Option<&'static str> {
    use Key::*;
    Some(match (k, ctrl, shift, alt) {
        (Ch('t'), true, false, false) => "newtab",
        (Ch('t'), true, true, false) => "reopen",
        (Ch('n'), true, true, false) => "newtab-private",
        (Ch('w'), true, false, false) | (F(4), true, false, false) => "close",
        (Ch('l'), true, false, false) | (Ch('d'), false, false, true) | (F(6), false, false, false) => "addr",
        (F(5), false, false, false) | (Ch('r'), true, false, false) => "reload",
        (Ch('h'), true, false, false) => "history",
        (Home, false, false, true) => "home",
        (Tab, true, false, false) => "next-tab",
        (Tab, true, true, false) => "prev-tab",
        (Delete, true, true, false) => "clean",
        (F(1), false, false, false) => "help",
        _ => return None,
    })
}

/// Lleva el atajo a la interfaz. Para escribir una dirección (también en una pestaña nueva),
/// el foco pasa a la barra de Sombra.
pub fn run_shortcut(sh: &Shared, name: &str) {
    if matches!(name, "addr" | "newtab" | "newtab-private") {
        if let Some(ui) = sh.app.get().and_then(|a| a.get_webview("ui")) {
            let _ = ui.set_focus();
        }
    }
    sh.emit("shortcut", name);
}

/// Pantalla completa de una página (un vídeo): la ventana pasa a pantalla completa y la
/// pestaña la ocupa entera. Al salir, todo vuelve a su sitio.
pub fn set_fullscreen(app: &AppHandle, sh: &Arc<Shared>, id: u32, on: bool) {
    {
        let mut t = sh.tabs.lock();
        if on {
            t.fullscreen = Some(id);
        } else if t.fullscreen == Some(id) {
            t.fullscreen = None;
        } else {
            return;
        }
    }
    if let Some(w) = app.get_window("main") {
        let _ = w.set_fullscreen(on);
    }
    // La interfaz se vuelve negra detrás de la página (sin barra ni bordes a la vista).
    // Los primeros segundos la página deja arriba una franja de Sombra con la web y «Esc para
    // salir»: así una web no puede ponerse a pantalla completa y pintar una Sombra falsa sin
    // que se note.
    *FS_SINCE.lock() = on.then(std::time::Instant::now);
    sh.emit("fullscreen", on);
    if on {
        let host = sh.tabs.lock().list.iter().find(|t| t.id == id).and_then(|t| url::Url::parse(&t.url).ok()).and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
        sh.emit("fs-note", host);
    }
    layout(app, sh);
    // La ventana tarda un momento en cambiar de tamaño; y al acabar la franja, la página
    // ocupa toda la pantalla.
    let (app2, sh2) = (app.clone(), sh.clone());
    tauri::async_runtime::spawn(async move {
        for ms in [150, 450, FS_NOTE_MS - 600 + 50] {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            layout(&app2, &sh2);
        }
    });
}

/// Cuándo entró la pestaña en pantalla completa (para la franja de aviso).
static FS_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// Tiempo que se ve la franja de aviso de pantalla completa.
const FS_NOTE_MS: u64 = 4000;
const FS_NOTE_H: f64 = 44.0;

/// Sale de la pantalla completa si la tenía otra pestaña (al cambiar o cerrar pestañas).
fn leave_fullscreen_unless(app: &AppHandle, sh: &Arc<Shared>, keep: Option<u32>) {
    let fs = sh.tabs.lock().fullscreen;
    if let Some(f) = fs.filter(|f| Some(*f) != keep) {
        set_fullscreen(app, sh, f, false);
    }
}

fn allowed_scheme(u: &url::Url) -> bool {
    matches!(u.scheme(), "http" | "https" | "about" | "blob" | "data")
}

pub fn emit_tabs(sh: &Shared) {
    sh.session_dirty.store(true, Ordering::Relaxed);
    let t = sh.tabs.lock();
    sh.emit("tabs", serde_json::json!({ "list": t.list, "active": t.active }));
}

/// Cambia una pestaña y avisa a la interfaz solo si algo ha cambiado de verdad
/// (algunas webs cambian el título o recargan sin parar: así no parpadea).
fn update_tab(sh: &Shared, id: u32, f: impl FnOnce(&mut TabInfo)) {
    let changed = {
        let mut t = sh.tabs.lock();
        match t.list.iter_mut().find(|x| x.id == id) {
            Some(tab) => {
                let before = tab.clone();
                f(tab);
                *tab != before
            }
            None => false,
        }
    };
    if changed {
        sh.refresh_top_hosts();
        emit_tabs(sh);
    }
}

/// Crea una pestaña (vacía o con una URL) en el modo por defecto y la activa.
pub async fn new_tab(app: &AppHandle, sh: &Arc<Shared>, url: Option<String>) -> anyhow::Result<u32> {
    let private = sh.settings.lock().default_private;
    new_tab_mode(app, sh, url, private).await
}

/// Crea una pestaña en modo Sombra (`private`) o normal, y la activa.
pub async fn new_tab_mode(app: &AppHandle, sh: &Arc<Shared>, url: Option<String>, private: bool) -> anyhow::Result<u32> {
    // Primera pestaña Sombra: Tor empieza a conectar ya, mientras escribes la dirección.
    if private {
        sh.tor.ensure_started();
    }
    let id = {
        let mut t = sh.tabs.lock();
        let id = t.next;
        t.next += 1;
        t.list.push(TabInfo { id, url: String::new(), title: "Nueva pestaña".into(), loading: false, has_view: false, https_warn: false, private, favicon: String::new(), error: String::new(), cert_bad: String::new() });
        t.active = Some(id);
        id
    };
    if let Some(u) = url.filter(|u| !u.is_empty()) {
        navigate(app, sh, id, &u).await?;
    }
    layout(app, sh);
    emit_tabs(sh);
    Ok(id)
}

/// La web de una pestaña no se pudo abrir: Sombra enseña su propia página de error (con el
/// motivo real si lo sabe el proxy: el motor solo ve "no se pudo conectar").
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn set_load_error(sh: &Arc<Shared>, id: u32, engine_code: &'static str, failed_url: Option<String>) {
    // La dirección que ha fallado (para el texto y para "Reintentar"), no la de antes.
    let url = failed_url.filter(|u| u.starts_with("http://") || u.starts_with("https://")).unwrap_or_else(|| tab_url(sh, id));
    let code = sh.net_fail_reason(&host_of(&url)).unwrap_or(engine_code);
    update_tab(sh, id, |t| {
        t.error = code.into();
        t.loading = false;
        t.url = url;
    });
    if let Some(app) = sh.app.get() {
        layout(app, sh);
    }
}

fn host_of(u: &str) -> String {
    url::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// Icono más grande que esto (en PNG) no se guarda: los de verdad ocupan 1-5 KB.
const MAX_FAVICON: usize = 24 * 1024;

/// PNG -> "data:image/png;base64,...", que la interfaz pinta tal cual.
fn png_data_url(png: &[u8]) -> String {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if png.is_empty() || png.len() > MAX_FAVICON || !png.starts_with(b"\x89PNG") {
        return String::new();
    }
    let mut out = String::with_capacity(22 + png.len().div_ceil(3) * 4);
    out.push_str("data:image/png;base64,");
    for c in png.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// El icono de una pestaña normal ha cambiado.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn set_favicon(sh: &Shared, id: u32, png: Option<&[u8]>) {
    let url = png.map(png_data_url).unwrap_or_default();
    update_tab(sh, id, |t| {
        if !t.private {
            t.favicon = url;
        }
    });
}

/// Texto de "Abrir enlace en modo Sombra" en el idioma de la interfaz (el menú lo pinta el
/// motor, no la interfaz de Sombra).
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn open_in_sombra_label(sh: &Shared) -> &'static str {
    let pref = sh.settings.lock().language.clone();
    let lang = if pref == "auto" { sys_locale::get_locale().unwrap_or_default() } else { pref };
    match lang.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase().as_str() {
        "es" => "Abrir enlace en modo Sombra",
        "ca" => "Obre l'enllaç en mode Sombra",
        "fr" => "Ouvrir le lien en mode Sombra",
        "de" => "Link im Sombra-Modus öffnen",
        "it" => "Apri link in modalità Sombra",
        "pt" => "Abrir ligação no modo Sombra",
        "nl" => "Link openen in Sombra-modus",
        "pl" => "Otwórz link w trybie Sombra",
        "ru" => "Открыть ссылку в режиме Sombra",
        "ar" => "فتح الرابط في وضع Sombra",
        "ja" => "Sombra モードでリンクを開く",
        "zh" => "在 Sombra 模式下打开链接",
        _ => "Open link in Sombra mode",
    }
}

/// Abre un enlace en una pestaña nueva del modo Sombra (menú del clic derecho).
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn open_link_in_sombra(sh: &Arc<Shared>, link: String) {
    if !(link.starts_with("https://") || link.starts_with("http://")) {
        return;
    }
    let Some(app) = sh.app.get().cloned() else { return };
    let sh = sh.clone();
    tauri::async_runtime::spawn(async move {
        let _ = new_tab_mode(&app, &sh, Some(link), true).await;
    });
}

/// Mueve una pestaña a la posición `to` (arrastrándola en la barra).
pub fn move_tab(sh: &Shared, id: u32, to: usize) {
    {
        let mut t = sh.tabs.lock();
        let Some(from) = t.list.iter().position(|x| x.id == id) else { return };
        let tab = t.list.remove(from);
        let to = to.min(t.list.len());
        t.list.insert(to, tab);
    }
    emit_tabs(sh);
}

/// Pone las pestañas de la sesión anterior (dormidas: sin cargar hasta que se abren).
/// Devuelve la que estaba activa.
pub fn restore(sh: &Shared, s: crate::state::Session) -> Option<u32> {
    if s.tabs.is_empty() {
        return None;
    }
    let active = {
        let mut t = sh.tabs.lock();
        let mut ids = Vec::new();
        for st in s.tabs {
            let id = t.next;
            t.next += 1;
            let title = if st.title.trim().is_empty() { st.url.clone() } else { st.title };
            t.list.push(TabInfo { id, url: st.url, title, loading: false, has_view: false, https_warn: false, private: false, favicon: String::new(), error: String::new(), cert_bad: String::new() });
            ids.push(id);
        }
        t.active = s.active.and_then(|i| ids.get(i).copied()).or(ids.last().copied());
        t.active
    };
    emit_tabs(sh);
    active
}

/// Carga una pestaña dormida (de la sesión anterior) al abrirla.
pub async fn wake(app: &AppHandle, sh: &Arc<Shared>, id: u32) {
    let url = {
        let t = sh.tabs.lock();
        match t.list.iter().find(|x| x.id == id) {
            Some(x) if !x.has_view && !x.loading && !x.https_warn && !x.url.is_empty() => x.url.clone(),
            _ => return,
        }
    };
    if let Err(e) = navigate(app, sh, id, &url).await {
        log::warn!("no se pudo abrir la pestaña recuperada: {e}");
    }
}

/// Navega una pestaña a una URL. Crea la vista web si todavía no existe.
pub async fn navigate(app: &AppHandle, sh: &Arc<Shared>, id: u32, raw: &str) -> anyhow::Result<()> {
    // Un aviso tardío de una vista ya cerrada (pestaña cerrada o reabierta con otro número)
    // no debe crear una vista nueva para una pestaña que ya no existe.
    if !sh.tabs.lock().list.iter().any(|t| t.id == id) {
        return Ok(());
    }
    let private = tab_private(sh, id);
    let search = sh.settings.lock().search_for(private);
    let target = normalize_input(raw, &search);
    let mut parsed = url::Url::parse(&target).map_err(|e| anyhow::anyhow!("Dirección no válida: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        anyhow::bail!("Solo se permiten direcciones http y https");
    }
    // Los .onion solo existen dentro de Tor: desde una pestaña normal se abren en una pestaña
    // Sombra (nueva, para no mezclar nada de los dos modos).
    if !private && parsed.host_str().is_some_and(|h| h.trim_end_matches('.').ends_with(".onion")) {
        let s = parsed.to_string();
        Box::pin(new_tab_mode(app, sh, Some(s), true)).await?;
        return Ok(());
    }
    // Modo solo HTTPS: se abre la versión cifrada; si no existe, se avisa en lugar de abrirla.
    // Una web escrita sin "https://" (ejemplo.com) pasa por la misma comprobación, para poder
    // ofrecer el aviso si su https no funciona (en vez de quedarse en un error de certificado).
    let typed_bare = target.strip_prefix("https://") == Some(raw.trim());
    if typed_bare && parsed.port().is_none() && !sh.https_known.lock().contains(&parsed.host_str().unwrap_or("").to_ascii_lowercase()) {
        let mut h = parsed.clone();
        if h.set_scheme("http").is_ok() && needs_upgrade(sh, &h, private) {
            parsed = h;
        }
    }
    if needs_upgrade(sh, &parsed, private) {
        update_tab(sh, id, |t| {
            t.loading = true;
            t.https_warn = false;
        });
        match https_version(sh, &parsed, private).await {
            Some(u) => parsed = u,
            None => {
                show_https_warn(app, sh, id, &parsed);
                return Ok(());
            }
        }
    }
    // Cada búsqueda sale por un circuito de Tor nuevo: el buscador no puede
    // relacionar una búsqueda con la anterior.
    let prefix = search.split("%s").next().unwrap_or(&search);
    if private && prefix.len() > 8 && target.starts_with(prefix) {
        if let Some(h) = parsed.host_str() {
            sh.tor.rotate_host(h);
        }
    }
    // Si la vista abierta tiene JavaScript al revés de lo que toca a la nueva web (nivel de
    // seguridad), se cierra y la pestaña se abre con una vista nueva (con otro número).
    // La comprobación de https tarda: la pestaña pudo cerrarse mientras tanto.
    if !sh.tabs.lock().list.iter().any(|t| t.id == id) {
        return Ok(());
    }
    let mut id = id;
    let js = js_allowed(sh, &parsed, private);
    let existing = app.get_webview(&label(id));
    if existing.is_some() && tab_js(id) != Some(js) {
        match go_home(app, sh, id) {
            Some(n) => id = n,
            None => return Ok(()),
        }
    }
    // Se marca la web como "abierta por ti" ANTES de pedirla, para que el bloqueador no la corte.
    update_tab(sh, id, |t| {
        t.url = parsed.to_string();
        t.loading = true;
        t.https_warn = false;
    });
    if let Some(wv) = existing.filter(|_| tab_js(id) == Some(js)) {
        wv.navigate(parsed)?;
        return Ok(());
    }
    create_view(app, sh, id, parsed)?;
    update_tab(sh, id, |t| t.has_view = true);
    layout(app, sh);
    Ok(())
}

fn create_view(app: &AppHandle, sh: &Arc<Shared>, id: u32, url: url::Url) -> anyhow::Result<()> {
    ENGINE.get().ok_or_else(|| anyhow::anyhow!("motor no iniciado"))?;
    let window = app.get_window("main").ok_or_else(|| anyhow::anyhow!("sin ventana"))?;

    let sh_nav = sh.clone();
    #[cfg(windows)]
    let sh_win = sh.clone();
    let sh_load = sh.clone();
    let sh_title = sh.clone();
    let sh_new = sh.clone();
    let app_new = app.clone();
    let app_load = app.clone();

    let private = tab_private(sh, id);
    let js = js_allowed(sh, &url, private);
    // Huella reforzada y niveles de seguridad: solo en modo Sombra.
    let (strict, level, yt) = {
        let s = sh.settings.lock();
        (s.fp_strict && private, if private { s.security_level } else { 0 }, s.blocking_enabled)
    };
    // Sin el manejador de arrastre de Tauri: con él, arrastrar un archivo a la web (un adjunto,
    // una entrega) no llega a la página.
    let mut builder = engine_setup(WebviewBuilder::new(label(id), WebviewUrl::External(url)), private).disable_drag_drop_handler();
    if !js {
        builder = builder.disable_javascript();
    }
    if cfg!(target_os = "linux") && strict {
        builder = builder.user_agent(SAFARI_UA);
    }
    let builder = builder
        .initialization_script_for_all_frames(privacy_script(fp_seed(private), strict, yt, private))
        .on_navigation(move |u| {
            if u.scheme() == "afirma" {
                open_afirma(&sh_nav, id, private, u.as_str());
                return false;
            }
            if matches!(u.scheme(), "mailto" | "tel") {
                open_contact(&sh_nav, id, private, u.as_str());
                return false;
            }
            // Una web normal no puede llevarte a un .onion: pasarías a Tor por su enlace y
            // podría unir tu IP real con tu visita por Tor. Se avisa y lo abres tú si quieres.
            if !private && is_onion(u) {
                notice_once(&sh_nav, "onionFromWeb", u.to_string());
                return false;
            }
            // La dirección de la pestaña NO se cambia aquí: este aviso llega también de los
            // recuadros de dentro de la página (anuncios, CAPTCHAs...), y la barra mostraba
            // su dirección. La dirección real llega en on_page_load, que es solo de la página.
            allowed_scheme(u)
        })
        .on_page_load(move |wv, payload| {
            let url = payload.url().to_string();
            // Modo solo HTTPS: un enlace o una redirección a http (el proxy ya ha cortado la
            // conexión sin cifrar) se abre por https, o se muestra el aviso.
            if needs_upgrade(&sh_load, payload.url(), private) {
                if first_upgrade(id, &url) {
                    let (app2, sh2) = (app_load.clone(), sh_load.clone());
                    tauri::async_runtime::spawn(async move {
                        let _ = navigate(&app2, &sh2, id, &url).await;
                        layout(&app2, &sh2);
                    });
                }
                return;
            }
            // Nivel de seguridad: si la página (un enlace, una redirección) necesita JavaScript
            // al revés que esta vista, la pestaña se vuelve a abrir con una vista adecuada.
            if matches!(payload.url().scheme(), "http" | "https") && tab_js(id).is_some_and(|j| j != js_allowed(&sh_load, payload.url(), private)) {
                let _ = wv.hide();
                let (app2, sh2) = (app_load.clone(), sh_load.clone());
                tauri::async_runtime::spawn(async move {
                    let _ = navigate(&app2, &sh2, id, &url).await;
                    layout(&app2, &sh2);
                });
                return;
            }
            match payload.event() {
                PageLoadEvent::Started => {
                    if sh_load.tabs.lock().active == Some(id) {
                        sh_load.stats.page_blocked.store(0, Ordering::Relaxed);
                    }
                    let had_error = sh_load.tabs.lock().list.iter().any(|t| t.id == id && !t.error.is_empty());
                    update_tab(&sh_load, id, |t| {
                        t.loading = true;
                        t.error.clear();
                        // Otra web: su icono llegará después (el de la anterior ya no vale).
                        if host_of(&t.url) != host_of(url.as_str()) {
                            t.favicon.clear();
                        }
                        t.url = url;
                    });
                    // Reintento tras un error: vuelve a verse la web.
                    if had_error {
                        layout(&app_load, &sh_load);
                    }
                }
                PageLoadEvent::Finished => {
                    let mut title = String::new();
                    update_tab(&sh_load, id, |t| {
                        t.loading = false;
                        // Tras un error, la pestaña conserva la dirección que falló.
                        if t.error.is_empty() {
                            t.url = url.clone();
                        }
                        title = t.title.clone();
                    });
                    // Modo Sombra: nada se guarda, tampoco en el historial. Ni las webs que no
                    // se han podido abrir.
                    // En Windows el motor avisa de "terminado" un momento ANTES que del error: se
                    // espera un poco para saber si la web ha cargado de verdad.
                    if !private {
                        let (sh_h, url_h) = (sh_load.clone(), url.clone());
                        tauri::async_runtime::spawn(async move {
                            if cfg!(windows) {
                                tokio::time::sleep(Duration::from_millis(600)).await;
                            }
                            // Sigue en esa misma web y sin error (si ya se ha ido a otra, al empezar
                            // esa se borra el error de la anterior: no sirve como prueba).
                            let ok = sh_h.tabs.lock().list.iter().any(|t| t.id == id && t.error.is_empty() && t.url == url_h);
                            if ok {
                                sh_h.add_history(&url_h, &title);
                            }
                        });
                    }
                    let sh2 = sh_load.clone();
                    let app2 = app_load.clone();
                    let label = wv.label().to_string();
                    tauri::async_runtime::spawn(async move {
                        apply_cosmetics(&app2, &sh2, &label, &url).await;
                        tokio::time::sleep(Duration::from_millis(2500)).await;
                        apply_cosmetics(&app2, &sh2, &label, &url).await;
                    });
                }
            }
        })
        .on_document_title_changed(move |_, title| {
            let mut url = String::new();
            update_tab(&sh_title, id, |t| {
                url = t.url.clone();
                t.title = if title.trim().is_empty() { t.url.clone() } else { title.clone() };
            });
            if !private {
                sh_title.set_history_title(&url, &title);
            }
        })
        .on_new_window(move |u, _| {
            // Las ventanas emergentes se abren como pestañas (del mismo modo) o se descartan.
            // Un .onion desde una pestaña normal: solo un aviso (ver on_navigation).
            // Como mucho 3 cada 10 s por pestaña (además del clic que pide el script).
            if !popup_allowed(id) {
                log::warn!("ventana emergente descartada (demasiadas) en la pestaña {id}");
            } else if let Some(f) = (u.scheme() == "about").then(|| u.fragment()).flatten().and_then(|f| f.strip_prefix("sombra-popup:")) {
                // La página no abrió una ventana a otra web (ver el script de privacidad): aviso
                // con «Abrir». La dirección llega codificada; se descodifica con el propio url.
                let dest = url::Url::parse(&format!("http://x/?u={f}"))
                    .ok()
                    .and_then(|q| q.query_pairs().find(|(k, _)| k == "u").map(|(_, v)| v.into_owned()))
                    .and_then(|s| url::Url::parse(&s).ok())
                    .filter(|d| matches!(d.scheme(), "http" | "https"));
                if let Some(d) = dest {
                    sh_new.stats.ads.fetch_add(1, Ordering::Relaxed);
                    sh_new.stats.page_blocked.fetch_add(1, Ordering::Relaxed);
                    log::warn!("ventana a otra web bloqueada en la pestaña {id}: {}", d.host_str().unwrap_or(""));
                    let host = d.host_str().unwrap_or("").to_owned();
                    if !private && is_onion(&d) {
                        notice_once(&sh_new, "onionFromWeb", d.to_string());
                    } else if !crate::proxy::is_local(&host) {
                        sh_new.emit("notice", serde_json::json!({ "code": "popupBlocked", "message": "popupBlocked", "url": d.to_string(), "private": private }));
                    }
                }
            } else if sh_new.blocking_enabled.load(Ordering::Relaxed)
                && sh_new.blocker().is_some_and(|b| b.check_popup(u.as_str(), &tab_url(&sh_new, id)))
            {
                // Publicidad que se aprovecha de tu clic (al pulsar «ver», «descargar»...).
                sh_new.stats.ads.fetch_add(1, Ordering::Relaxed);
                sh_new.stats.page_blocked.fetch_add(1, Ordering::Relaxed);
                log::warn!("ventana de publicidad bloqueada en la pestaña {id}: {}", u.host_str().unwrap_or(""));
            } else if !private && is_onion(&u) {
                notice_once(&sh_new, "onionFromWeb", u.to_string());
            } else if matches!(u.scheme(), "http" | "https") {
                let app = app_new.clone();
                let sh = sh_new.clone();
                let s = u.to_string();
                tauri::async_runtime::spawn(async move {
                    let _ = new_tab_mode(&app, &sh, Some(s), private).await;
                });
            }
            tauri::webview::NewWindowResponse::Deny
        });

    // Zoom con Ctrl +/- y Ctrl + rueda. Windows: lo hace el motor. Linux: Sombra (más abajo),
    // porque Tauri lo haría metiendo un script en la página.
    #[cfg(windows)]
    let builder = builder.zoom_hotkeys_enabled(true);
    let (x, y, w, h) = sh.tabs.lock().rect;
    let view = window.add_child(builder, LogicalPosition::new(x, y), LogicalSize::new(w.max(1.0), h.max(1.0)))?;
    view_js().lock().insert(id, js);
    #[cfg(windows)]
    let _ = view.with_webview(move |pw| windows_hooks(pw, sh_win, id, private));
    // Linux (WebKit): sin WebGL ni reproducción automática en los niveles altos. En Windows
    // lo hacen los argumentos del motor (browser_args).
    #[cfg(target_os = "linux")]
    if level >= 1 {
        let _ = view.with_webview(|pw| {
            use webkit2gtk::{SettingsExt, WebViewExt};
            if let Some(s) = pw.inner().settings() {
                s.set_enable_webgl(false);
                s.set_media_playback_requires_user_gesture(true);
            }
        });
    }
    // Linux (WebKit): WebRTC viene apagado; en modo normal se enciende (videollamadas).
    #[cfg(target_os = "linux")]
    if !private {
        let _ = view.with_webview(|pw| {
            use webkit2gtk::{SettingsExt, WebViewExt};
            if let Some(s) = pw.inner().settings() {
                s.set_enable_webrtc(true);
            }
        });
    }
    // Linux (WebKit): atajos con el foco en la página, zoom y pantalla completa.
    #[cfg(target_os = "linux")]
    {
        let (sh_k, app_f) = (sh.clone(), app.clone());
        let _ = view.with_webview(move |pw| linux_hooks(pw.inner(), sh_k, app_f, id));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (&view, level);
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_hooks(wv: webkit2gtk::WebView, sh: Arc<Shared>, app: AppHandle, id: u32) {
    use gtk::gdk::keys::constants as K;
    use gtk::gdk::{ModifierType, ScrollDirection};
    use gtk::glib::Propagation;
    use gtk::prelude::*;
    use webkit2gtk::WebViewExt;
    // Cookies de terceros: ninguna web incrustada en otra (rastreadores, botones de redes
    // sociales...) puede guardar ni leer las suyas. Vale para todo el perfil del modo.
    {
        use webkit2gtk::{CookieAcceptPolicy, CookieManagerExt, WebContextExt, WebsiteDataManagerExt};
        let policy = if sh.settings.lock().block_3p_cookies { CookieAcceptPolicy::NoThirdParty } else { CookieAcceptPolicy::Always };
        if let Some(cm) = wv.context().and_then(|c| c.website_data_manager()).and_then(|m| m.cookie_manager()) {
            cm.set_accept_policy(policy);
        }
    }
    linux_downloads(&wv, &sh, tab_private(&sh, id));
    // Web que no se puede abrir: página de error de Sombra (en lugar de la del motor).
    {
        let sh2 = sh.clone();
        wv.connect_load_failed(move |_, _, failing_uri, err| {
            use webkit2gtk::{NetworkError, PolicyError};
            // Cancelada (otra navegación, el usuario) o convertida en descarga: no es un error.
            if err.matches(NetworkError::Cancelled) || err.kind::<PolicyError>().is_some() {
                return false;
            }
            let msg = err.message().to_ascii_lowercase();
            let code = if err.kind::<gtk::gio::TlsError>().is_some() || msg.contains("certificate") || msg.contains("tls") {
                "cert"
            } else if err.matches(gtk::gio::IOErrorEnum::TimedOut) || msg.contains("timed out") {
                "timeout"
            } else if msg.contains("resolve") {
                "dns"
            } else if err.matches(gtk::gio::IOErrorEnum::NetworkUnreachable) {
                "offline"
            } else {
                "connect"
            };
            set_load_error(&sh2, id, code, Some(failing_uri.to_string()));
            true
        });
    }
    // Permisos (cámara, micrófono, ubicación, notificaciones). Modo Sombra: todo denegado.
    // Modo normal: lo contestado antes para esa web, o se pregunta (y se recuerda). Lo demás
    // se deniega, como hasta ahora.
    {
        use gtk::glib::prelude::*;
        use webkit2gtk::{
            GeolocationPermissionRequest, NotificationPermissionRequest, PermissionRequestExt, UserMediaPermissionRequest, UserMediaPermissionRequestExt,
        };
        let sh2 = sh.clone();
        wv.connect_permission_request(move |w, req| {
            let origin = w.uri().and_then(|u| crate::state::origin_of(&u));
            let perms: Vec<&'static str> = if let Some(m) = req.downcast_ref::<UserMediaPermissionRequest>() {
                let mut v = Vec::new();
                if m.is_for_video_device() {
                    v.push("camera");
                }
                if m.is_for_audio_device() {
                    v.push("microphone");
                }
                v
            } else if req.is::<GeolocationPermissionRequest>() {
                vec!["geolocation"]
            } else if req.is::<NotificationPermissionRequest>() {
                vec!["notifications"]
            } else {
                Vec::new()
            };
            let (Some(origin), false, false) = (origin, perms.is_empty(), tab_private(&sh2, id)) else {
                req.deny();
                return true;
            };
            // La respuesta llega en el hilo de la interfaz (los objetos de WebKit no se
            // pueden pasar entre hilos): se pregunta aparte y se contesta aquí.
            let (tx, rx) = futures::channel::oneshot::channel::<bool>();
            let sh3 = sh2.clone();
            tauri::async_runtime::spawn(async move {
                let mut allow = true;
                for p in perms {
                    allow = allow && sh3.decide_permission(origin.clone(), p).await;
                }
                let _ = tx.send(allow);
            });
            let req = req.clone();
            gtk::glib::MainContext::default().spawn_local(async move {
                if rx.await.unwrap_or(false) {
                    req.allow();
                } else {
                    req.deny();
                }
            });
            true
        });
    }
    // Clic derecho en un enlace (pestañas normales): "Abrir enlace en modo Sombra", justo
    // debajo de "Abrir enlace en una ventana nueva".
    if !tab_private(&sh, id) {
        use webkit2gtk::{ContextMenuAction, ContextMenuExt, ContextMenuItemExt, HitTestResultExt};
        let sh2 = sh.clone();
        wv.connect_context_menu(move |_, menu, _, hit| {
            if !hit.context_is_link() {
                return false;
            }
            let Some(link) = hit.link_uri().map(|u| u.to_string()) else { return false };
            if !(link.starts_with("https://") || link.starts_with("http://")) {
                return false;
            }
            let action = gtk::gio::SimpleAction::new("sombra-abrir-en-sombra", None);
            let sh3 = sh2.clone();
            action.connect_activate(move |_, _| open_link_in_sombra(&sh3, link.clone()));
            let item = webkit2gtk::ContextMenuItem::from_gaction(&action, open_in_sombra_label(&sh2), None);
            let pos = (0..menu.n_items())
                .find(|&i| menu.item_at_position(i).is_some_and(|it| it.stock_action() == ContextMenuAction::OpenLinkInNewWindow))
                .map_or(0, |i| i as i32 + 1);
            menu.insert(&item, pos);
            false
        });
    }
    // Icono de la web (solo pestañas normales). WebKit los guarda en una carpeta que se borra
    // al cerrar Sombra (la del perfil temporal): no queda en el disco qué webs has visitado.
    if !tab_private(&sh, id) {
        use webkit2gtk::WebContextExt;
        if let (Some(ctx), Some(eng)) = (wv.context(), ENGINE.get()) {
            if ctx.favicon_database_directory().is_none() {
                let d = eng.data_dir.join("iconos-normal");
                let _ = std::fs::create_dir_all(&d);
                ctx.set_favicon_database_directory(Some(d.to_string_lossy().as_ref()));
            }
        }
        let sh2 = sh.clone();
        wv.connect_favicon_notify(move |w| {
            let png = w.favicon().and_then(|s| surface_png(&s));
            set_favicon(&sh2, id, png.as_deref());
        });
    }
    // Lo que el motor no sabe mostrar, o lo que la web manda como archivo (con nombre propio,
    // "Content-Disposition"), se descarga. Sin esto WebKit lo ignora y no pasa nada.
    {
        use webkit2gtk::{PolicyDecisionExt, PolicyDecisionType, ResponsePolicyDecision, ResponsePolicyDecisionExt, URIResponseExt};
        wv.connect_decide_policy(|_, d, t| {
            if t != PolicyDecisionType::Response {
                return false;
            }
            let Some(r) = d.dynamic_cast_ref::<ResponsePolicyDecision>() else { return false };
            let resp = r.response();
            // Una página web nunca se descarga, aunque traiga nombre de archivo.
            let html = resp.as_ref().and_then(|x| x.mime_type()).is_some_and(|m| m.starts_with("text/html") || m.starts_with("application/xhtml"));
            let named = !html && resp.and_then(|x| x.suggested_filename()).is_some_and(|n| !n.is_empty());
            if named || !r.is_mime_type_supported() {
                d.download();
                return true;
            }
            false
        });
    }
    fn zoom(w: &webkit2gtk::WebView, z: Option<f64>) {
        let n = z.map_or(1.0, |d| (w.zoom_level() + d).clamp(0.3, 3.0));
        w.set_zoom_level((n * 10.0).round() / 10.0);
    }
    let sh_k = sh.clone();
    wv.connect_key_press_event(move |w, ev| {
        let st = ev.state();
        let (ctrl, shift, alt) = (st.contains(ModifierType::CONTROL_MASK), st.contains(ModifierType::SHIFT_MASK), st.contains(ModifierType::MOD1_MASK));
        let kv = ev.keyval();
        if ctrl && !alt {
            if kv == K::plus || kv == K::equal || kv == K::KP_Add {
                zoom(w, Some(0.1));
                return Propagation::Stop;
            }
            if kv == K::minus || kv == K::KP_Subtract {
                zoom(w, Some(-0.1));
                return Propagation::Stop;
            }
            if kv == K::_0 || kv == K::KP_0 {
                zoom(w, None);
                return Propagation::Stop;
            }
        }
        let key = if kv == K::Tab || kv == K::ISO_Left_Tab {
            Key::Tab
        } else if kv == K::Home {
            Key::Home
        } else if kv == K::Delete {
            Key::Delete
        } else if kv == K::F1 {
            Key::F(1)
        } else if kv == K::F4 {
            Key::F(4)
        } else if kv == K::F5 {
            Key::F(5)
        } else if kv == K::F6 {
            Key::F(6)
        } else {
            kv.to_lower().to_unicode().map_or(Key::Other, Key::Ch)
        };
        match shortcut(key, ctrl, shift, alt) {
            Some(n) => {
                run_shortcut(&sh_k, n);
                Propagation::Stop
            }
            None => Propagation::Proceed,
        }
    });
    wv.connect_scroll_event(|w, ev| {
        if !ev.state().contains(ModifierType::CONTROL_MASK) {
            return Propagation::Proceed;
        }
        let d = match ev.direction() {
            ScrollDirection::Up => 0.1,
            ScrollDirection::Down => -0.1,
            ScrollDirection::Smooth => ev.delta().1.signum() * -0.1,
            _ => 0.0,
        };
        if d != 0.0 {
            zoom(w, Some(d));
        }
        Propagation::Stop
    });
    let (app2, sh2) = (app.clone(), sh.clone());
    wv.connect_enter_fullscreen(move |_| {
        set_fullscreen(&app2, &sh2, id, true);
        false
    });
    wv.connect_leave_fullscreen(move |_| {
        set_fullscreen(&app, &sh, id, false);
        false
    });
}

/// Oculta anuncios incrustados que no se pueden bloquear por red.
async fn apply_cosmetics(app: &AppHandle, sh: &Arc<Shared>, label: &str, url: &str) {
    if !sh.blocking_enabled.load(Ordering::Relaxed) {
        return;
    }
    let Some(b) = sh.blocker() else { return };
    let (mut css, generichide, exceptions) = b.cosmetic_css(url);
    if !generichide {
        let js = r#"(() => { const c = new Set(), i = new Set();
          for (const e of document.querySelectorAll('[class],[id]')) { if (e.id) i.add(e.id); for (const k of e.classList) c.add(k); if (c.size > 6000) break; }
          return JSON.stringify({ c: [...c], i: [...i] }); })()"#;
        if let Ok(v) = eval_label(app, label, js.to_string()).await {
            let classes: Vec<String> = serde_json::from_value(v["c"].clone()).unwrap_or_default();
            let ids: Vec<String> = serde_json::from_value(v["i"].clone()).unwrap_or_default();
            let g = b.generic_css(&classes, &ids, &exceptions);
            if !g.is_empty() {
                css.push('\n');
                css.push_str(&g);
            }
        }
    }
    if css.is_empty() {
        return;
    }
    let js = format!(
        r#"(() => {{ const css = {}; let s = document.getElementById('sombra-cosmetic');
          if (!s) {{ s = document.createElement('style'); s.id = 'sombra-cosmetic'; (document.head || document.documentElement).appendChild(s); }}
          s.textContent = css; return 'ok'; }})()"#,
        serde_json::to_string(&css).unwrap_or_else(|_| "''".into())
    );
    let _ = eval_label(app, label, js).await;
}

/// Ejecuta JavaScript en una pestaña y devuelve el resultado como JSON.
pub async fn eval_label(app: &AppHandle, label: &str, js: String) -> anyhow::Result<serde_json::Value> {
    let wv = app.get_webview(label).ok_or_else(|| anyhow::anyhow!("La pestaña no tiene ninguna web abierta"))?;
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let tx = Mutex::new(Some(tx));
    wv.eval_with_callback(js, move |res| {
        if let Some(t) = tx.lock().take() {
            let _ = t.send(res);
        }
    })?;
    let raw = tokio::time::timeout(Duration::from_secs(15), rx).await??;
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap_or(serde_json::Value::String(raw));
    if let serde_json::Value::String(inner) = &v {
        if let Ok(x) = serde_json::from_str::<serde_json::Value>(inner) {
            return Ok(x);
        }
    }
    Ok(v)
}

/// Borra todos los datos del perfil de esta pestaña (cookies, almacenamiento, caché) y espera a
/// que el motor termine (Tauri lo lanza pero no espera). true si ha terminado bien.
pub async fn clear_profile_and_wait(app: &AppHandle, id: u32) -> bool {
    let Some(wv) = app.get_webview(&label(id)) else { return false };
    #[cfg(windows)]
    {
        let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
        let sent = wv.with_webview(move |pw| unsafe {
            use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Profile2, ICoreWebView2_13};
            use windows_core::Interface;
            let tx = Mutex::new(Some(tx));
            let r = pw
                .controller()
                .CoreWebView2()
                .and_then(|c| c.cast::<ICoreWebView2_13>())
                .and_then(|c| c.Profile())
                .and_then(|p| p.cast::<ICoreWebView2Profile2>())
                .and_then(|p| {
                    p.ClearBrowsingDataAll(&webview2_com::ClearBrowsingDataCompletedHandler::create(Box::new(move |hr| {
                        if let Some(t) = tx.lock().take() {
                            let _ = t.send(hr.is_ok());
                        }
                        Ok(())
                    })))
                });
            if let Err(e) = r {
                log::warn!("borrar datos del perfil: {e}");
            }
        });
        if sent.is_err() {
            return false;
        }
        matches!(tokio::time::timeout(Duration::from_secs(15), rx).await, Ok(Ok(true)))
    }
    #[cfg(not(windows))]
    {
        wv.clear_all_browsing_data().is_ok()
    }
}

pub async fn eval_tab(app: &AppHandle, id: u32, js: String) -> anyhow::Result<serde_json::Value> {
    eval_label(app, &label(id), js).await
}

/// Dominios con cookies guardadas en el perfil de una pestaña (solo para las pruebas, Linux).
#[cfg(all(debug_assertions, target_os = "linux"))]
pub async fn cookie_domains(app: &AppHandle, id: u32) -> Vec<String> {
    let Some(wv) = app.get_webview(&label(id)) else { return vec![] };
    let (tx, rx) = tokio::sync::oneshot::channel::<Vec<String>>();
    let tx = std::sync::Mutex::new(Some(tx));
    let _ = wv.with_webview(move |pw| {
        use webkit2gtk::{WebContextExt, WebViewExt, WebsiteDataManagerExt, WebsiteDataTypes};
        let Some(m) = pw.inner().context().and_then(|c| c.website_data_manager()) else { return };
        let tx = tx.lock().unwrap().take();
        m.fetch(WebsiteDataTypes::COOKIES, None::<&gtk::gio::Cancellable>, move |r| {
            let l = r.map(|v| v.iter().filter_map(|d| d.name().map(|n| n.to_string())).collect()).unwrap_or_default();
            if let Some(tx) = tx {
                let _ = tx.send(l);
            }
        });
    });
    tokio::time::timeout(Duration::from_secs(10), rx).await.ok().and_then(|r| r.ok()).unwrap_or_default()
}

/// Coloca la pestaña activa en la zona de contenido y oculta las demás (pestañas dormidas).
pub fn layout(app: &AppHandle, sh: &Shared) {
    let (rect, active, ids, fs, private, failed) = {
        let t = sh.tabs.lock();
        let cur = t.active.and_then(|a| t.list.iter().find(|x| x.id == a));
        let private = cur.is_some_and(|x| x.private);
        // Web que no se pudo abrir: se ve la página de error de Sombra (en la interfaz).
        let failed = cur.is_some_and(|x| !x.error.is_empty());
        (t.rect, t.active, t.list.iter().map(|x| x.id).collect::<Vec<_>>(), t.fullscreen, private, failed)
    };
    let (mut x, mut y, mut w, mut h) = rect;
    // Pantalla completa: la pestaña ocupa toda la ventana (que ya está a pantalla completa).
    if fs.is_some() && fs == active {
        if let Some(win) = app.get_window("main") {
            if let (Ok(sz), Ok(sf)) = (win.inner_size(), win.scale_factor()) {
                (x, y, w, h) = (0.0, 0.0, sz.width as f64 / sf, sz.height as f64 / sf);
            }
        }
        if FS_SINCE.lock().is_some_and(|t| t.elapsed() < Duration::from_millis(FS_NOTE_MS)) && h > FS_NOTE_H * 4.0 {
            y += FS_NOTE_H;
            h -= FS_NOTE_H;
        }
    }
    // Huella reforzada (solo modo Sombra, como el resto de esa protección): la página mide un
    // múltiplo de 100 px (centrada), como el "letterboxing" de Tor Browser. Así el tamaño de la
    // ventana no identifica a nadie. En pantalla completa los bordes se ven negros (interfaz).
    if private && sh.settings.lock().fp_strict && w >= 200.0 && h >= 200.0 {
        let (w2, h2) = ((w / 100.0).floor() * 100.0, (h / 100.0).floor() * 100.0);
        x += ((w - w2) / 2.0).floor();
        y += ((h - h2) / 2.0).floor();
        w = w2;
        h = h2;
    }
    for id in ids {
        if let Some(wv) = app.get_webview(&label(id)) {
            if Some(id) == active && w > 1.0 && h > 1.0 && !failed {
                let _ = wv.set_position(LogicalPosition::new(x, y));
                let _ = wv.set_size(LogicalSize::new(w, h));
                let _ = wv.show();
            } else {
                let _ = wv.hide();
            }
        }
    }
}

pub fn activate(app: &AppHandle, sh: &Arc<Shared>, id: u32) {
    leave_fullscreen_unless(app, sh, Some(id));
    {
        let mut t = sh.tabs.lock();
        if t.list.iter().any(|x| x.id == id) {
            t.active = Some(id);
        }
    }
    sh.stats.page_blocked.store(0, Ordering::Relaxed);
    layout(app, sh);
    emit_tabs(sh);
    // Pestaña de la sesión anterior que aún no se había abierto: se carga ahora.
    let (app2, sh2) = (app.clone(), sh.clone());
    tauri::async_runtime::spawn(async move { wake(&app2, &sh2, id).await });
}

pub async fn close(app: &AppHandle, sh: &Arc<Shared>, id: u32) -> anyhow::Result<()> {
    if sh.tabs.lock().fullscreen == Some(id) {
        set_fullscreen(app, sh, id, false);
    }
    if let Some(wv) = app.get_webview(&label(id)) {
        let _ = wv.close();
    }
    view_js().lock().remove(&id);
    let empty = {
        let mut t = sh.tabs.lock();
        let pos = t.list.iter().position(|x| x.id == id);
        if let Some(p) = pos {
            let old = t.list.remove(p);
            // Solo las que tenían una web (no las de inicio ni los avisos), abierta o aún dormida
            // (recuperada de la sesión anterior). Las del modo Sombra no: no dejan rastro, ni
            // siquiera en la lista de cerradas.
            if !old.private && (old.has_view || !old.https_warn) && (old.url.starts_with("https://") || old.url.starts_with("http://")) {
                t.closed.push(crate::state::ClosedTab { url: old.url, title: old.title, private: old.private, pos: p });
                let n = t.closed.len();
                if n > crate::state::MAX_CLOSED {
                    t.closed.drain(0..n - crate::state::MAX_CLOSED);
                }
            }
            if t.active == Some(id) {
                let n = t.list.len();
                t.active = if n == 0 { None } else { Some(t.list[p.min(n - 1)].id) };
            }
        }
        t.list.is_empty()
    };
    sh.refresh_top_hosts();
    if empty {
        new_tab(app, sh, None).await?;
    } else {
        layout(app, sh);
        emit_tabs(sh);
    }
    Ok(())
}

/// Reabre una pestaña cerrada (`index` en la lista de cerradas; sin él, la última), en su modo
/// (normal o Sombra) y en su sitio. Si la pestaña activa está vacía y es del mismo modo (la que
/// se abre sola al cerrar la última), se usa esa en lugar de abrir otra.
pub async fn reopen(app: &AppHandle, sh: &Arc<Shared>, index: Option<usize>) -> anyhow::Result<Option<u32>> {
    let (c, reuse) = {
        let mut t = sh.tabs.lock();
        let i = match index {
            Some(i) if i < t.closed.len() => i,
            Some(_) => return Ok(None),
            None if t.closed.is_empty() => return Ok(None),
            None => t.closed.len() - 1,
        };
        let c = t.closed.remove(i);
        let reuse = t
            .active
            .and_then(|a| t.list.iter().find(|x| x.id == a))
            .filter(|x| !x.has_view && !x.https_warn && x.url.is_empty() && x.private == c.private)
            .map(|x| x.id);
        (c, reuse)
    };
    let id = match reuse {
        Some(id) => id,
        None => {
            let id = new_tab_mode(app, sh, None, c.private).await?;
            let mut t = sh.tabs.lock();
            if let Some(p) = t.list.iter().position(|x| x.id == id) {
                let tab = t.list.remove(p);
                let at = c.pos.min(t.list.len());
                t.list.insert(at, tab);
            }
            id
        }
    };
    navigate(app, sh, id, &c.url).await?;
    layout(app, sh);
    emit_tabs(sh);
    Ok(Some(id))
}

/// Inicio: la pestaña vuelve a la pantalla de inicio. Se cierra su vista web,
/// así la web deja de ejecutarse y no queda nada suyo en memoria.
/// La pestaña recibe un número nuevo (en el mismo sitio de la barra): así la vista
/// vieja, que se cierra en segundo plano, no choca con la nueva ni puede cambiar
/// la pestaña con eventos que lleguen tarde.
pub fn go_home(app: &AppHandle, sh: &Shared, id: u32) -> Option<u32> {
    // Si estaba a pantalla completa (Alt+Inicio desde un vídeo), primero se sale.
    let was_fullscreen = sh.tabs.lock().fullscreen == Some(id);
    if was_fullscreen {
        let sh_arc = app.state::<Arc<Shared>>().inner().clone();
        set_fullscreen(app, &sh_arc, id, false);
    }
    if let Some(wv) = app.get_webview(&label(id)) {
        let _ = wv.close();
    }
    view_js().lock().remove(&id);
    let new_id;
    {
        let mut t = sh.tabs.lock();
        new_id = t.next;
        let tab = t.list.iter_mut().find(|x| x.id == id)?;
        *tab = TabInfo { id: new_id, url: String::new(), title: "Nueva pestaña".into(), loading: false, has_view: false, https_warn: false, private: tab.private, favicon: String::new(), error: String::new(), cert_bad: String::new() };
        t.next += 1;
        if t.active == Some(id) {
            t.active = Some(new_id);
        }
    }
    sh.refresh_top_hosts();
    sh.stats.page_blocked.store(0, Ordering::Relaxed);
    emit_tabs(sh);
    Some(new_id)
}

pub fn active_id(sh: &Shared) -> Option<u32> {
    sh.tabs.lock().active
}

/// Espera a que la pestaña termine de cargar (máximo `secs` segundos).
pub async fn wait_loaded(sh: &Shared, id: u32, secs: u64) {
    tokio::time::sleep(Duration::from_millis(400)).await;
    for _ in 0..(secs * 4) {
        let loading = sh.tabs.lock().list.iter().find(|t| t.id == id).map(|t| t.loading).unwrap_or(false);
        if !loading {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lo_escrito_en_la_barra() {
        use super::normalize_input as n;
        let s = "https://buscador.example/?q=%s";
        assert_eq!(n("ejemplo.es", s), "https://ejemplo.es");
        assert_eq!(n("abcdefghijklmnop.onion", s), "http://abcdefghijklmnop.onion");
        assert_eq!(n("abc.ONION/ruta?x=1", s), "http://abc.ONION/ruta?x=1");
        assert_eq!(n("abc.onion:8080/a", s), "http://abc.onion:8080/a");
        assert_eq!(n("onion.ejemplo.es/x.onion", s), "https://onion.ejemplo.es/x.onion");
        assert_eq!(n("https://abc.onion", s), "https://abc.onion");
        assert_eq!(n("hola mundo", s), "https://buscador.example/?q=hola+mundo");
    }

    #[test]
    fn programas_que_windows_retiene() {
        assert!(super::runs_code(r"D:\Descargas\7z2606-x64.exe"));
        assert!(super::runs_code("C:/x/Setup.MSI"));
        assert!(!super::runs_code(r"D:\Descargas\dummy.pdf"));
        assert!(!super::runs_code("sin-extension"));
    }

    #[test]
    fn direcciones_de_contacto() {
        use super::percent_decode;
        assert_eq!(percent_decode("+34%20600%2011"), "+34 600 11");
        assert_eq!(percent_decode("ana%40ejemplo.com"), "ana@ejemplo.com");
        assert_eq!(percent_decode("roto%4"), "roto%4");
        assert_eq!(percent_decode("%e2%82%ac"), "€");
        assert_eq!(super::mail_uri("ana@x.com?subject=Hola&BCC=espia@y.com&attach=C:%5Cclave.txt&body=t&cc=b@x.com"), "mailto:ana@x.com?subject=Hola&body=t&cc=b@x.com");
        assert_eq!(super::mail_uri("ana@x.com?bcc=z@y.com"), "mailto:ana@x.com");
    }

    #[test]
    fn icono_en_base64() {
        assert_eq!(super::png_data_url(b"\x89PNG"), "data:image/png;base64,iVBORw==");
        assert_eq!(super::png_data_url(b"\x89PNGab"), "data:image/png;base64,iVBOR2Fi");
        assert_eq!(super::png_data_url(b"GIF89a"), "");
        assert_eq!(super::png_data_url(&vec![0x89; 30_000]), "");
    }
}
