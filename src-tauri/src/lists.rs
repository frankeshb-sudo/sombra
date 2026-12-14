// Sombra - actualización de las listas de publicidad y rastreadores.
// Copyright (C) 2026 Sombra contributors. Licencia GPL-3.0-or-later.
//
// Las listas van dentro de Sombra, pero caducan en pocos días y las redes de anuncios cambian
// de servidor a menudo: sin actualizarlas, se cuelan anuncios nuevos hasta la siguiente versión.
// Cada pocas horas se mira si tienen más de 4 días y, si es así, se descargan de sus webs
// oficiales (solo https, con certificado válido; por Tor si ya está conectado) y se recarga el
// bloqueador. Con el bloqueo apagado no se descarga nada. Solo se aceptan si son la lista que
// toca (título), tan nuevas o más que la que había y con un número de reglas parecido. Si algo
// falla, se siguen usando las que había. Las propias de Sombra (sombra.txt) van siempre con el
// programa.

use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// (archivo, servidor, ruta, título que debe tener).
pub const LISTS: &[(&str, &str, &str, &str)] = &[
    ("easylist.txt", "easylist.to", "/easylist/easylist.txt", "EasyList"),
    ("easyprivacy.txt", "easylist.to", "/easylist/easyprivacy.txt", "EasyPrivacy"),
    ("easylistspanish.txt", "easylist-downloads.adblockplus.org", "/easylistspanish.txt", "EasyList Spanish"),
    ("cookies.txt", "secure.fanboy.co.nz", "/fanboy-cookiemonster.txt", "Easylist Cookie List"),
];

const MAX_AGE: Duration = Duration::from_secs(4 * 24 * 3600);
const MAX_SIZE: usize = 16 * 1024 * 1024;
/// Las descargadas son de esta versión de Sombra: con una versión nueva (que trae listas más
/// recientes) se vuelven a usar las de dentro hasta la siguiente descarga.
const STAMP: &str = "version.txt";

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("listas")
}

fn stamp_ok(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(STAMP)).is_ok_and(|v| v.trim() == env!("CARGO_PKG_VERSION"))
}

/// Fecha de la lista (AAAAMMDDhhmm), de «! Version:» o de «! Last modified:» (dos formatos:
/// «25 Nov 2026 11:13 UTC» y «2026-11-25 09:35 UTC»).
pub fn stamp(s: &str) -> Option<u64> {
    for line in s.lines().take(30) {
        if let Some(v) = line.strip_prefix("! Version:") {
            let v = v.trim();
            if v.len() == 12 && v.bytes().all(|b| b.is_ascii_digit()) {
                return v.parse().ok();
            }
        }
    }
    let lm = s.lines().take(30).find_map(|l| l.strip_prefix("! Last modified:"))?.trim().to_string();
    let w: Vec<&str> = lm.split(|c: char| c == ' ' || c == '-' || c == ':').filter(|x| !x.is_empty()).collect();
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, mo, d, h, mi): (u64, u64, u64, u64, u64) = if w.first()?.len() == 4 {
        (w[0].parse().ok()?, w.get(1)?.parse().ok()?, w.get(2)?.parse().ok()?, w.get(3)?.parse().ok()?, w.get(4)?.parse().ok()?)
    } else {
        let name = *w.get(1)?;
        let mo = M.iter().position(|m| *m == name)? as u64 + 1;
        (w.get(2)?.parse().ok()?, mo, w[0].parse().ok()?, w.get(3)?.parse().ok()?, w.get(4)?.parse().ok()?)
    };
    Some(((((y * 100 + mo) * 100 + d) * 100 + h) * 100) + mi)
}

fn title(s: &str) -> Option<&str> {
    s.lines().take(30).find_map(|l| l.strip_prefix("! Title:")).map(str::trim)
}

fn rules(s: &str) -> usize {
    s.lines().filter(|l| !l.is_empty() && !l.starts_with('!') && !l.starts_with('[')).count()
}

/// ¿Es la lista que toca y está bien? Formato de Adblock, el título esperado, no más vieja que
/// `older` (la que va dentro o la descargada antes) y con un número de reglas parecido (entre el
/// 70 % y el 150 %): una descarga cortada, una página de error, otra lista o una copia vieja de
/// un servidor no se usan nunca.
pub fn valid(s: &str, bundled: &str, want_title: &str, older: &[&str]) -> bool {
    if !s.starts_with("[Adblock") || s.len() > MAX_SIZE || title(s) != Some(want_title) {
        return false;
    }
    let n = rules(s);
    let b = rules(bundled);
    if n * 10 < b * 7 || n * 2 > b * 3 {
        return false;
    }
    let Some(new) = stamp(s) else { return false };
    older.iter().filter_map(|o| stamp(o)).all(|o| new >= o)
}

fn want_title(name: &str) -> &'static str {
    LISTS.iter().find(|(n, ..)| *n == name).map(|(.., t)| *t).unwrap_or("")
}

/// La lista descargada si es válida y de esta versión; si no, la que va dentro de Sombra.
pub fn load(dir: Option<&Path>, name: &str, bundled: &'static str) -> std::borrow::Cow<'static, str> {
    if let Some(d) = dir.filter(|d| stamp_ok(d)) {
        let small = std::fs::metadata(d.join(name)).is_ok_and(|m| m.len() <= MAX_SIZE as u64);
        if let Some(s) = small.then(|| std::fs::read_to_string(d.join(name)).ok()).flatten() {
            if valid(&s, bundled, want_title(name), &[bundled]) {
                return std::borrow::Cow::Owned(s);
            }
        }
    }
    std::borrow::Cow::Borrowed(bundled)
}

/// ¿Toca descargar? Si falta alguna, es de otra versión o tiene más de 4 días.
pub fn needs_update(dir: &Path) -> bool {
    if !stamp_ok(dir) {
        return true;
    }
    LISTS.iter().any(|(name, ..)| {
        std::fs::metadata(dir.join(name)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|age| age > MAX_AGE)
    })
}

/// Descarga todas las listas. Solo se guardan si llegan todas bien (si no, nada cambia).
pub async fn update(dir: &Path, bundled: &[(&str, &'static str)], tor: Option<std::sync::Arc<crate::tor::Tor>>) -> anyhow::Result<()> {
    let mut got = Vec::new();
    for (name, host, path, want) in LISTS {
        let body = tokio::time::timeout(Duration::from_secs(120), https_get(host, path, tor.clone())).await??;
        let text = String::from_utf8(body)?;
        let b = bundled.iter().find(|(n, _)| n == name).map(|(_, b)| *b).unwrap_or("");
        let prev = if stamp_ok(dir) { std::fs::read_to_string(dir.join(name)).unwrap_or_default() } else { String::new() };
        anyhow::ensure!(valid(&text, b, want, &[b, &prev]), "{name}: no es la lista esperada o es más vieja");
        got.push((name, text));
    }
    std::fs::create_dir_all(dir)?;
    // Se escribe cada una aparte y se cambia de nombre: nunca queda una lista a medias.
    for (name, text) in got {
        let tmp = dir.join(format!("{name}.part"));
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, dir.join(name))?;
    }
    std::fs::write(dir.join(STAMP), env!("CARGO_PKG_VERSION"))?;
    Ok(())
}

/// GET por https (certificado comprobado con las autoridades de webpki-roots): por Tor si se da,
/// si no directa sin pasar nunca por la red local. Sin redirecciones: solo vale la respuesta 200.
async fn https_get(host: &str, path: &str, tor: Option<std::sync::Arc<crate::tor::Tor>>) -> anyhow::Result<Vec<u8>> {
    match tor {
        Some(t) => {
            let (s, _) = t.connect(host, 443).await?;
            https_get_on(host, path, s).await
        }
        None => {
            let s = crate::proxy::connect_direct(host, 443, false).await.ok_or_else(|| anyhow::anyhow!("sin conexión con {host}"))?;
            https_get_on(host, path, s).await
        }
    }
}

async fn https_get_on<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(host: &str, path: &str, tcp: S) -> anyhow::Result<Vec<u8>> {
    use std::sync::Arc;
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string())?;
    let mut tls = tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(name, tcp).await?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Sombra\r\nAccept: text/plain\r\nConnection: close\r\n\r\n");
    tls.write_all(req.as_bytes()).await?;
    let mut raw = Vec::new();
    (&mut tls).take(MAX_SIZE as u64 + 64 * 1024).read_to_end(&mut raw).await?;
    parse_response(&raw)
}

/// Respuesta HTTP/1.1: solo 200, con el cuerpo entero (por longitud, troceado o hasta el final).
pub fn parse_response(raw: &[u8]) -> anyhow::Result<Vec<u8>> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| anyhow::anyhow!("respuesta sin cabeceras"))?;
    let head = std::str::from_utf8(&raw[..end])?.to_ascii_lowercase();
    let body = &raw[end + 4..];
    let status = head.lines().next().unwrap_or("");
    anyhow::ensure!(status.split_whitespace().nth(1) == Some("200"), "respuesta {status}");
    let header = |k: &str| head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(n, _)| n.trim() == k).map(|(_, v)| v.trim().to_string()));
    if header("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        let mut out = Vec::new();
        let mut rest = body;
        loop {
            let nl = rest.windows(2).position(|w| w == b"\r\n").ok_or_else(|| anyhow::anyhow!("trozo cortado"))?;
            let size_s = std::str::from_utf8(&rest[..nl])?;
            let size = usize::from_str_radix(size_s.split(';').next().unwrap_or("").trim(), 16)?;
            rest = &rest[nl + 2..];
            if size == 0 {
                return Ok(out);
            }
            anyhow::ensure!(rest.len() >= size + 2 && out.len() + size <= MAX_SIZE, "trozo cortado");
            out.extend_from_slice(&rest[..size]);
            rest = &rest[size + 2..];
        }
    }
    if let Some(len) = header("content-length") {
        let len: usize = len.parse()?;
        anyhow::ensure!(body.len() == len, "descarga cortada");
    }
    anyhow::ensure!(body.len() <= MAX_SIZE, "demasiado grande");
    Ok(body.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respuestas() {
        let r = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhola!";
        assert_eq!(parse_response(r).unwrap(), b"hola!");
        let r = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nhola\r\n3;x=1\r\n!!!\r\n0\r\n\r\n";
        assert_eq!(parse_response(r).unwrap(), b"hola!!!");
        // Cortadas, otro código o sin final: error (se siguen usando las de antes).
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhola").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nhola\r\n").is_err());
        assert!(parse_response(b"HTTP/1.1 301 Moved\r\nLocation: x\r\n\r\n").is_err());
        assert!(parse_response(b"basura").is_err());
    }

    #[test]
    fn validas_y_version() {
        let rules: String = (0..20).map(|i| format!("||r{i}.com^\n")).collect();
        let bundled = format!("[Adblock Plus 2.0]\n! Version: 202611251113\n! Title: EasyList\n{rules}");
        let newer = format!("[Adblock Plus 2.0]\n! Version: 202612131113\n! Title: EasyList\n{rules}||nueva.com^\n");
        assert!(valid(&newer, &bundled, "EasyList", &[&bundled]));
        assert!(!valid(&newer, &bundled, "EasyPrivacy", &[&bundled])); // otra lista
        assert!(!valid(&bundled.replace("202611251113", "202611011113"), &bundled, "EasyList", &[&bundled])); // más vieja
        assert!(!valid("<html>error</html>", &bundled, "EasyList", &[]));
        let cut: String = bundled.lines().take(10).map(|l| format!("{l}\n")).collect();
        assert!(!valid(&cut, &bundled, "EasyList", &[&bundled])); // cortada
        // Las dos formas de «Last modified».
        assert_eq!(stamp("! Last modified: 25 Nov 2026 11:13 UTC"), Some(202611251113));
        assert_eq!(stamp("! Last modified: 2026-11-25 09:35 UTC"), Some(202611250935));
        let d = std::env::temp_dir().join(format!("sombra-listas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(needs_update(&d));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("easylist.txt"), &newer).unwrap();
        let bundled: &'static str = Box::leak(bundled.into_boxed_str());
        // Sin la marca de esta versión, se usa la de dentro.
        assert_eq!(load(Some(&d), "easylist.txt", bundled), bundled);
        std::fs::write(d.join(STAMP), env!("CARGO_PKG_VERSION")).unwrap();
        assert!(load(Some(&d), "easylist.txt", bundled).contains("nueva.com"));
        assert_eq!(load(Some(&d), "cookies.txt", bundled), bundled); // falta: la de dentro
        assert!(needs_update(&d)); // faltan las demás
        for (n, ..) in LISTS {
            std::fs::write(d.join(n), bundled).unwrap();
        }
        assert!(!needs_update(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
