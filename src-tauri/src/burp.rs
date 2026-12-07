// Sombra - modo pruebas con Burp Suite (o cualquier proxy de pruebas como él).
// Está escondido: se enciende en Ajustes pulsando 5 veces en la versión (lo explica la Ayuda).
// Mientras está encendido, las pestañas NORMALES salen por Burp en vez de directas; las del
// modo Sombra siguen saliendo solo por Tor, siempre. Nunca se guarda: al cerrar Sombra se apaga.
// Copyright (C) 2026 Sombra contributors. Licencia GPL-3.0-or-later.

use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Modo pruebas encendido: adónde está Burp y su certificado (DER), si ya se ha podido pedir.
#[derive(Clone)]
pub struct Burp {
    pub addr: SocketAddr,
    pub ca: Option<Vec<u8>>,
}

const WAIT: Duration = Duration::from_secs(5);

/// Dirección de Burp: solo de este mismo equipo (127.0.0.1 o ::1), para que nadie pueda usar
/// el modo pruebas para desviar tu tráfico a otro ordenador.
pub fn parse_addr(s: &str) -> Result<SocketAddr, String> {
    let a: SocketAddr = s.trim().parse().map_err(|_| "Escribe la dirección así: 127.0.0.1:8080".to_string())?;
    if !a.ip().is_loopback() {
        return Err("Solo se admite una dirección de este equipo (127.0.0.1)".into());
    }
    if a.port() == 0 {
        return Err("Falta el puerto (por ejemplo, 8080)".into());
    }
    Ok(a)
}

/// Lee la cabecera de una respuesta HTTP (hasta la línea en blanco), sin pasarse: lo que venga
/// después es ya la conexión con la web.
async fn read_head(s: &mut TcpStream) -> std::io::Result<String> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8192 || s.read(&mut b).await? == 0 {
            return Err(std::io::Error::other("respuesta de Burp no válida"));
        }
        head.push(b[0]);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

fn status_ok(head: &str) -> bool {
    head.lines().next().and_then(|l| l.split_whitespace().nth(1)) == Some("200")
}

/// Abre una conexión con `host:port` a través de Burp (petición CONNECT de HTTP).
pub async fn connect(addr: SocketAddr, host: &str, port: u16) -> std::io::Result<TcpStream> {
    let target = if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let go = async {
        let mut s = TcpStream::connect(addr).await?;
        s.set_nodelay(true).ok();
        s.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).await?;
        let head = read_head(&mut s).await?;
        if !status_ok(&head) {
            return Err(std::io::Error::other("Burp no abrió la conexión"));
        }
        Ok(s)
    };
    tokio::time::timeout(WAIT, go).await.map_err(|_| std::io::Error::other("Burp no responde"))?
}

/// Pide a Burp su certificado (lo da en http://burp/cert, en DER). Así no hay que instalarlo
/// en Windows: Sombra lo acepta solo en sus pestañas normales y solo con el modo encendido.
pub async fn fetch_ca(addr: SocketAddr) -> anyhow::Result<Vec<u8>> {
    let go = async {
        let mut s = TcpStream::connect(addr).await?;
        s.write_all(b"GET http://burp/cert HTTP/1.1\r\nHost: burp\r\nConnection: close\r\n\r\n").await?;
        let mut all = Vec::new();
        (&mut s).take(64 * 1024).read_to_end(&mut all).await?;
        anyhow::Ok(all)
    };
    let all = tokio::time::timeout(WAIT, go).await.map_err(|_| anyhow::anyhow!("Burp no responde"))??;
    let cut = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| anyhow::anyhow!("respuesta sin cabecera"))?;
    if !status_ok(&String::from_utf8_lossy(&all[..cut])) {
        anyhow::bail!("Burp no dio su certificado");
    }
    let body = &all[cut + 4..];
    let der = if body.starts_with(b"-----BEGIN") { CertificateDer::from_pem_slice(body)?.to_vec() } else { body.to_vec() };
    // Un certificado en DER siempre empieza por una secuencia (0x30).
    if der.first() != Some(&0x30) {
        anyhow::bail!("lo recibido no es un certificado");
    }
    Ok(der)
}

/// Si aún no se tiene el certificado de Burp (por ejemplo, Burp se abrió después de encender el
/// modo), se le pide en segundo plano. Una sola petición a la vez.
pub fn ensure_ca(sh: &Arc<crate::state::Shared>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    let Some(b) = sh.burp.lock().clone() else { return };
    if b.ca.is_some() || BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let sh = sh.clone();
    tokio::spawn(async move {
        match fetch_ca(b.addr).await {
            Ok(ca) => {
                if let Some(cur) = sh.burp.lock().as_mut().filter(|c| c.addr == b.addr) {
                    cur.ca = Some(ca);
                }
            }
            Err(e) => log::warn!("modo pruebas: no se pudo pedir el certificado a Burp: {e}"),
        }
        BUSY.store(false, Ordering::Release);
    });
}

/// ¿Lo ha emitido de verdad Burp para esta web? Se comprueba la firma con el certificado de
/// Burp, las fechas y que sea para `host`. Que se llame «PortSwigger» no basta: eso lo puede
/// poner cualquiera.
pub fn issued_by(ca_der: &[u8], leaf_pem: &str, chain_pem: &[String], host: &str, now: UnixTime) -> bool {
    let mut roots = rustls::RootCertStore::empty();
    if roots.add(CertificateDer::from(ca_der.to_vec())).is_err() {
        return false;
    }
    let Ok(leaf) = CertificateDer::from_pem_slice(leaf_pem.as_bytes()) else { return false };
    let mids: Vec<CertificateDer> = chain_pem.iter().filter_map(|p| CertificateDer::from_pem_slice(p.as_bytes()).ok()).collect();
    let Ok(name) = ServerName::try_from(host.trim_start_matches('[').trim_end_matches(']').to_string()) else { return false };
    let Ok(v) = rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::new(rustls::crypto::ring::default_provider())).build() else {
        return false;
    };
    v.verify_server_cert(&leaf, &mids, &name, &[], now).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Certificados de prueba (tests/burp/, hechos con openssl, válidos hasta 2126): un «Burp»
    // con uno suyo para example.com, y otro emisor cualquiera que se hace llamar igual.
    const CA: &[u8] = include_bytes!("../tests/burp/ca.der");
    const LEAF: &str = include_str!("../tests/burp/leaf.pem");
    const FAKE_LEAF: &str = include_str!("../tests/burp/fake-leaf.pem");

    fn now() -> UnixTime {
        UnixTime::since_unix_epoch(Duration::from_secs(1_800_000_000)) // año 2027
    }

    #[test]
    fn direccion_solo_de_este_equipo() {
        assert_eq!(parse_addr("127.0.0.1:8080").unwrap().port(), 8080);
        assert!(parse_addr("[::1]:8080").is_ok());
        assert!(parse_addr("192.168.1.5:8080").is_err());
        assert!(parse_addr("8.8.8.8:8080").is_err());
        assert!(parse_addr("127.0.0.1:0").is_err());
        assert!(parse_addr("burp:8080").is_err());
        assert!(parse_addr("").is_err());
    }

    #[test]
    fn solo_lo_que_firma_burp() {
        assert!(issued_by(CA, LEAF, &[], "example.com", now()));
        assert!(issued_by(CA, LEAF, &[], "www.example.com", now()));
        // Otra web, otro emisor (aunque se llame igual), o certificados que no lo son.
        assert!(!issued_by(CA, LEAF, &[], "otra.com", now()));
        assert!(!issued_by(CA, FAKE_LEAF, &[], "example.com", now()));
        assert!(!issued_by(b"no es un certificado", LEAF, &[], "example.com", now()));
        assert!(!issued_by(CA, "basura", &[], "example.com", now()));
    }

    #[tokio::test]
    async fn conecta_y_pide_el_certificado_a_un_burp_falso() {
        use tokio::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                tokio::spawn(async move {
                    let head = read_head(&mut s).await.unwrap();
                    if head.starts_with("CONNECT example.com:443 ") {
                        s.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.unwrap();
                        s.write_all(b"hola").await.unwrap();
                    } else if head.starts_with("GET http://burp/cert ") {
                        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-x509-ca-cert\r\n\r\n").await.unwrap();
                        s.write_all(CA).await.unwrap();
                    } else {
                        s.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await.unwrap();
                    }
                });
            }
        });
        let mut s = connect(addr, "example.com", 443).await.unwrap();
        let mut b = [0u8; 4];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"hola");
        assert!(connect(addr, "otra.com", 443).await.is_err());
        assert_eq!(fetch_ca(addr).await.unwrap(), CA);
        // Burp cerrado: no hay conexión (no se sale directo a escondidas).
        let cerrado: SocketAddr = "127.0.0.1:1".parse().unwrap();
        assert!(connect(cerrado, "example.com", 443).await.is_err());
    }
}
