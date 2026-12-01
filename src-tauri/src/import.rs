//! Importar de otros navegadores.
//! - Favoritos de Chrome, Edge, Brave, Vivaldi y Chromium: se leen de su archivo "Bookmarks"
//!   (JSON), perfil por perfil. Solo lectura: el otro navegador no se toca.
//! - Contraseñas: desde el archivo CSV que exportan esos navegadores (y Firefox o Bitwarden).
//!   Chrome y Edge cifran las suyas para que ningún otro programa pueda leerlas, así que hay
//!   que exportarlas a mano. El CSV no se guarda: solo se pasan a la bóveda cifrada.

use crate::state::Bookmark;
use serde_json::{json, Value};
use std::path::PathBuf;
use zeroize::{Zeroize, Zeroizing};

/// Límites contra archivos enormes o rotos.
const MAX_BOOKMARKS: usize = 5000;
const MAX_FILE: u64 = 20 * 1024 * 1024;
pub const MAX_CSV: usize = 5 * 1024 * 1024;

/// Navegadores conocidos y su carpeta de datos.
fn browsers() -> Vec<(&'static str, PathBuf)> {
    let mut v = Vec::new();
    #[cfg(windows)]
    if let Some(l) = dirs::data_local_dir() {
        for (n, p) in [
            ("Chrome", "Google/Chrome/User Data"),
            ("Edge", "Microsoft/Edge/User Data"),
            ("Brave", "BraveSoftware/Brave-Browser/User Data"),
            ("Vivaldi", "Vivaldi/User Data"),
            ("Chromium", "Chromium/User Data"),
        ] {
            v.push((n, l.join(p)));
        }
    }
    #[cfg(not(windows))]
    if let Some(c) = dirs::config_dir() {
        for (n, p) in [
            ("Chrome", "google-chrome"),
            ("Edge", "microsoft-edge"),
            ("Brave", "BraveSoftware/Brave-Browser"),
            ("Vivaldi", "vivaldi"),
            ("Chromium", "chromium"),
        ] {
            v.push((n, c.join(p)));
        }
    }
    v
}

struct Source {
    id: String,
    browser: &'static str,
    profile: String,
    file: PathBuf,
}

fn read_json(p: &std::path::Path) -> Option<Value> {
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Perfiles con favoritos ("Default", "Profile 1"...), con el nombre que les puso el usuario.
fn sources() -> Vec<Source> {
    let mut out = Vec::new();
    for (browser, dir) in browsers() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let state = read_json(&dir.join("Local State"));
        let mut dirs: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n == "Default" || n.starts_with("Profile "))
            .collect();
        dirs.sort();
        for d in dirs {
            let file = dir.join(&d).join("Bookmarks");
            if !file.is_file() {
                continue;
            }
            let profile = state
                .as_ref()
                .and_then(|s| s.pointer(&format!("/profile/info_cache/{}/name", d.replace('~', "~0").replace('/', "~1"))))
                .and_then(|n| n.as_str())
                .filter(|n| !n.trim().is_empty())
                .map(|n| n.trim().chars().take(60).collect())
                .unwrap_or_else(|| d.clone());
            out.push(Source { id: format!("{browser}:{d}"), browser, profile, file });
        }
    }
    out
}

fn web_url(u: &str) -> bool {
    url::Url::parse(u).is_ok_and(|x| matches!(x.scheme(), "http" | "https") && x.host_str().is_some())
}

/// Recorre una carpeta de favoritos. `folder` vacío = barra de favoritos de Sombra.
fn walk(node: &Value, folder: &str, out: &mut Vec<Bookmark>, depth: usize) {
    if depth > 30 || out.len() >= MAX_BOOKMARKS {
        return;
    }
    for c in node.get("children").and_then(|c| c.as_array()).into_iter().flatten() {
        if out.len() >= MAX_BOOKMARKS {
            break;
        }
        let name = c.get("name").and_then(|n| n.as_str()).unwrap_or("").trim();
        match c.get("type").and_then(|t| t.as_str()) {
            Some("url") => {
                let u = c.get("url").and_then(|u| u.as_str()).unwrap_or("");
                if web_url(u) && out.len() < MAX_BOOKMARKS {
                    out.push(Bookmark { url: u.into(), title: name.chars().take(200).collect(), folder: folder.into() });
                }
            }
            Some("folder") => {
                let sub = if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
                walk(c, &sub, out, depth + 1);
            }
            _ => {}
        }
    }
}

/// Favoritos de un perfil. Los que están sueltos en su barra van a la barra de Sombra; los
/// demás quedan guardados en carpetas ("Chrome/Otros favoritos/...") y salen al buscar en
/// la barra de direcciones.
fn read_bookmarks(s: &Source) -> Vec<Bookmark> {
    let mut out = Vec::new();
    let Some(roots) = read_json(&s.file).and_then(|j| j.get("roots").cloned()) else { return out };
    if let Some(bar) = roots.get("bookmark_bar") {
        // Lo suelto en su barra, a la barra de Sombra; sus carpetas, con el nombre del navegador.
        let kids = bar.get("children").and_then(|c| c.as_array()).cloned().unwrap_or_default();
        let (urls, folders): (Vec<Value>, Vec<Value>) =
            kids.into_iter().partition(|x| x.get("type").and_then(|t| t.as_str()) == Some("url"));
        walk(&json!({ "children": urls }), "", &mut out, 0);
        walk(&json!({ "children": folders }), s.browser, &mut out, 0);
    }
    for key in ["other", "synced"] {
        if let Some(r) = roots.get(key) {
            let name = r.get("name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).unwrap_or(key);
            walk(r, &format!("{}/{}", s.browser, name), &mut out, 0);
        }
    }
    out
}

/// Navegadores encontrados en este equipo, con cuántos favoritos tiene cada perfil.
pub fn list() -> Value {
    Value::Array(
        sources()
            .iter()
            .map(|s| json!({ "id": s.id, "browser": s.browser, "profile": s.profile, "count": read_bookmarks(s).len() }))
            .collect(),
    )
}

/// Favoritos del perfil `id` (uno de los que da `list`; nunca una ruta cualquiera).
pub fn bookmarks(id: &str) -> Result<Vec<Bookmark>, String> {
    let s = sources().into_iter().find(|s| s.id == id).ok_or("importNotFound")?;
    Ok(read_bookmarks(&s))
}

/// Lee un CSV (comillas, comas y saltos de línea dentro de comillas).
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// Contraseñas de un CSV exportado: (web, usuario, contraseña). Entiende las columnas de
/// Chrome/Edge/Brave (url, username, password), Firefox y Bitwarden (login_uri...).
/// Devuelve también cuántas filas se han saltado (sin web, sin contraseña, apps de Android...).
pub fn passwords(csv: Zeroizing<String>) -> Result<(Vec<(String, String, Zeroizing<String>)>, usize), String> {
    let mut rows = parse_csv(&csv);
    let result = (|| {
        let header: Vec<String> = rows.first().ok_or("importBadCsv")?.iter().map(|h| h.trim().to_ascii_lowercase()).collect();
        let col = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
        let (Some(cu), Some(cn), Some(cp)) = (
            col(&["url", "login_uri", "website", "origin"]),
            col(&["username", "login_username", "user", "login"]),
            col(&["password", "login_password"]),
        ) else {
            return Err("importBadCsv".to_string());
        };
        let mut out = Vec::new();
        let mut skipped = 0;
        for r in rows.iter().skip(1) {
            if r.iter().all(|f| f.trim().is_empty()) {
                continue;
            }
            let host = r.get(cu).and_then(|u| url::Url::parse(u.trim()).ok()).filter(|u| matches!(u.scheme(), "http" | "https")).and_then(|u| u.host_str().map(String::from));
            let pass = r.get(cp).map(|p| p.as_str()).unwrap_or("");
            match host {
                Some(h) if !pass.is_empty() => out.push((h, r.get(cn).cloned().unwrap_or_default(), Zeroizing::new(pass.to_string()))),
                _ => skipped += 1,
            }
        }
        Ok((out, skipped))
    })();
    // Las contraseñas del CSV no se quedan en memoria.
    for r in rows.iter_mut() {
        for f in r.iter_mut() {
            f.zeroize();
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_de_chrome_y_firefox() {
        let chrome = "name,url,username,password,note\r\nejemplo.com,https://www.ejemplo.com/login,ana,\"pa,ss\"\"1\",\"nota\nlarga\"\r\napp,android://abc@com.app,,x,\r\nsin,https://b.org/,luis,,\r\n";
        let (v, skipped) = passwords(Zeroizing::new(chrome.into())).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].0.as_str(), v[0].1.as_str(), v[0].2.as_str()), ("www.ejemplo.com", "ana", "pa,ss\"1"));
        assert_eq!(skipped, 2);
        let firefox = "\"url\",\"username\",\"password\",\"httpRealm\"\n\"https://c.net\",\"eva\",\"secreto\",\"\"\n";
        let (v, _) = passwords(Zeroizing::new(firefox.into())).unwrap();
        assert_eq!((v[0].0.as_str(), v[0].1.as_str()), ("c.net", "eva"));
        assert!(passwords(Zeroizing::new("a,b\n1,2\n".into())).is_err());
    }

    #[test]
    fn favoritos_de_chrome() {
        let j = json!({ "roots": {
            "bookmark_bar": { "children": [
                { "type": "url", "name": "Wiki", "url": "https://es.wikipedia.org/" },
                { "type": "folder", "name": "Trabajo", "children": [
                    { "type": "url", "name": "Correo", "url": "https://mail.ejemplo.com/" },
                    { "type": "url", "name": "Mala", "url": "javascript:alert(1)" } ] } ] },
            "other": { "name": "Otros favoritos", "children": [ { "type": "url", "name": "X", "url": "http://x.org/" } ] }
        }});
        let dir = std::env::temp_dir().join(format!("sombra-imp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Bookmarks");
        std::fs::write(&file, j.to_string()).unwrap();
        let b = read_bookmarks(&Source { id: "Chrome:Default".into(), browser: "Chrome", profile: "Ana".into(), file });
        let _ = std::fs::remove_dir_all(&dir);
        let got: Vec<(&str, &str)> = b.iter().map(|x| (x.url.as_str(), x.folder.as_str())).collect();
        assert_eq!(got, vec![("https://es.wikipedia.org/", ""), ("https://mail.ejemplo.com/", "Chrome/Trabajo"), ("http://x.org/", "Chrome/Otros favoritos")]);
    }
}
