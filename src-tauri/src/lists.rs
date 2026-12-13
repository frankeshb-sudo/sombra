// Sombra - actualización de las listas de publicidad y rastreadores.
// Copyright (C) 2026 Sombra contributors. Licencia GPL-3.0-or-later.
//
// Las listas van dentro de Sombra, pero caducan en pocos días y las redes de anuncios cambian
// de servidor a menudo: sin actualizarlas, se cuelan anuncios nuevos hasta la siguiente versión.
// Cada pocas horas se mira si tienen más de 4 días y, si es así, se descargan de sus webs
// oficiales (solo https, con certificado válido) y se recarga el bloqueador. Si algo falla, se
// siguen usando las que había. Las propias de Sombra (sombra.txt) van siempre con el programa.

use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// (archivo, servidor, ruta).
pub const LISTS: &[(&str, &str, &str)] = &[
    ("easylist.txt", "easylist.to", "/easylist/easylist.txt"),
    ("easyprivacy.txt", "easylist.to", "/easylist/easyprivacy.txt"),
    ("easylistspanish.txt", "easylist-downloads.adblockplus.org", "/easylistspanish.txt"),
    ("cookies.txt", "secure.fanboy.co.nz", "/fanboy-cookiemonster.txt"),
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

/// ¿Parece una lista de verdad? Empieza como las listas de Adblock y no es mucho más pequeña
/// que la que va dentro (una descarga cortada o una página de error no se usan nunca).
pub fn valid(s: &str, bundled: &str) -> bool {
    s.starts_with("[Adblock") && s.len() >= bundled.len() / 2 && s.len() <= MAX_SIZE
}

/// La lista descargada si es válida y de esta versión; si no, la que va dentro de Sombra.
pub fn load(dir: Option<&Path>, name: &str, bundled: &'static str) -> std::borrow::Cow<'static, str> {
    if let Some(d) = dir.filter(|d| stamp_ok(d)) {
        if let Ok(s) = std::fs::read_to_string(d.join(name)) {
            if valid(&s, bundled) {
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
    LISTS.iter().any(|(name, _, _)| {
        std::fs::metadata(dir.join(name)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|age| age > MAX_AGE)
    })
}

/// Descarga todas las listas. Solo se guardan si llegan todas bien (si no, nada cambia).
pub async fn update(dir: &Path, bundled: &[(&str, &'static str)]) -> anyhow::Result<()> {
    let mut got = Vec::new();
    for (name, host, path) in LISTS {
        let body = tokio::time::timeout(Duration::from_secs(90), https_get(host, path)).await??;
        let text = String::from_utf8(body)?;
        let b = bundled.iter().find(|(n, _)| n == name).map(|(_, b)| *b).unwrap_or("");
        anyhow::ensure!(valid(&text, b), "{name}: no parece una lista válida");
        got.push((name, text));
    }
    std::fs::create_dir_all(dir)?;
    // Se escribe cada una aparte y se cambia de nombre: nunca queda una lista a medias.
    for (name, text) in got {
        let tmp = dir.join(format!("{name}.part"));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, dir.join(name))?;
    }
    std::fs::write(dir.join(STAMP), env!("CARGO_PKG_VERSION"))?;
    Ok(())
}

/// GET por https (certificado comprobado con las autoridades de webpki-roots), conexión directa
/// sin pasar nunca por la red local. Sin redirecciones: solo vale la respuesta 200 del servidor.
async fn https_get(host: &str, path: &str) -> anyhow::Result<Vec<u8>> {
    use std::sync::Arc;
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string())?;
    let tcp = crate::proxy::connect_direct(host, 443, false).await.ok_or_else(|| anyhow::anyhow!("sin conexión con {host}"))?;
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
        let bundled = "[Adblock Plus 2.0]\n! Title: X\n||a.com^\n||b.com^\n";
        assert!(valid(&format!("{bundled}||c.com^\n"), bundled));
        assert!(!valid("<html>error</html>", bundled));
        assert!(!valid("[Adblock]\n", bundled)); // demasiado corta
        let d = std::env::temp_dir().join(format!("sombra-listas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(needs_update(&d));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("easylist.txt"), format!("{bundled}||nueva.com^\n")).unwrap();
        // Sin la marca de esta versión, se usa la de dentro.
        assert_eq!(load(Some(&d), "easylist.txt", bundled), bundled);
        std::fs::write(d.join(STAMP), env!("CARGO_PKG_VERSION")).unwrap();
        assert!(load(Some(&d), "easylist.txt", bundled).contains("nueva.com"));
        assert_eq!(load(Some(&d), "cookies.txt", bundled), bundled); // falta: la de dentro
        assert!(needs_update(&d)); // faltan las demás
        for (n, _, _) in LISTS {
            std::fs::write(d.join(n), bundled).unwrap();
        }
        assert!(!needs_update(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
