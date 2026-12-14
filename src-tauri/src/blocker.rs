// Sombra - bloqueador de publicidad y rastreadores (adblock-rust, motor de Brave).
// Copyright (C) 2026 Sombra contributors. Licencia GPL-3.0-or-later.

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockKind {
    Ad,
    Tracker,
}

pub struct Blocker {
    ads: Engine,
    privacy: Engine,
    /// Reglas de ventanas emergentes de las listas (`$popup`).
    popups: Engine,
    /// Solo las reglas propias de Sombra (sombra.txt), para saber si un bloqueo es suyo.
    own: Engine,
}

/// adblock-rust no aplica la opción `$popup` (la ignora), así que esas reglas nunca actuaban y
/// las webs abrían pestañas de publicidad aprovechando tu clic. Se sacan de las listas y se
/// cargan como reglas de documento (`$document`), que es lo que es la ventana nueva.
fn popup_rules(list: &str) -> String {
    let mut out = String::new();
    for line in list.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('!') || line.contains("##") || line.contains("#@#") || line.contains("#?#") || line.contains("#$#") {
            continue;
        }
        let Some((pat, opts)) = line.rsplit_once('$') else { continue };
        let opts: Vec<&str> = opts.split(',').collect();
        if !opts.contains(&"popup") {
            continue;
        }
        let opts: Vec<&str> = opts.into_iter().map(|o| if o == "popup" { "document" } else { o }).collect();
        out.push_str(pat);
        out.push('$');
        out.push_str(&opts.join(","));
        out.push('\n');
    }
    out
}

fn engine_from(lists: &[&str]) -> Engine {
    let mut set = FilterSet::new(false);
    for l in lists {
        set.add_filter_list(l.to_string(), ParseOptions::default());
    }
    Engine::new_with_filter_set(set)
}

/// Listas que van dentro de Sombra (las que se pueden actualizar, ver lists.rs).
pub const BUNDLED: &[(&str, &str)] = &[
    ("easylist.txt", include_str!("../filters/easylist.txt")),
    ("easylistspanish.txt", include_str!("../filters/easylistspanish.txt")),
    ("cookies.txt", include_str!("../filters/cookies.txt")),
    ("easyprivacy.txt", include_str!("../filters/easyprivacy.txt")),
];

impl Blocker {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_lists(None)
    }

    /// Con las listas actualizadas de `dir` si las hay (y valen); si no, las de dentro.
    /// Las reglas propias de Sombra (sombra.txt) van siempre con el programa.
    pub fn with_lists(dir: Option<&std::path::Path>) -> Self {
        let l = |name: &str| {
            let b = BUNDLED.iter().find(|(n, _)| *n == name).map(|(_, b)| *b).unwrap_or("");
            crate::lists::load(dir, name, b)
        };
        let (easy, spanish) = (l("easylist.txt"), l("easylistspanish.txt"));
        let ads = engine_from(&[easy.as_ref(), spanish.as_ref(), l("cookies.txt").as_ref(), include_str!("../filters/sombra.txt")]);
        let privacy = engine_from(&[l("easyprivacy.txt").as_ref()]);
        let popups = engine_from(&[popup_rules(&easy).as_str(), popup_rules(&spanish).as_str()]);
        let own = engine_from(&[include_str!("../filters/sombra.txt")]);
        Self { ads, privacy, popups, own }
    }

    /// ¿Es de publicidad esta ventana nueva? `url` es adónde va y `page` la web que la abre.
    /// Mira las reglas de ventanas emergentes y, además, si va a un servidor de anuncios o
    /// rastreadores conocido (muchas pasan primero por uno que luego redirige).
    pub fn check_popup(&self, url: &str, page: &str) -> bool {
        if let Ok(req) = Request::new(url, page, "document", "GET") {
            if self.popups.check_network_request(&req).should_block() {
                return true;
            }
        }
        url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).is_some_and(|h| self.check_host(&h).is_some())
    }

    /// Decide si una conexión a `host` debe bloquearse.
    /// El proxy solo ve el nombre del servidor (no la URL completa), así que
    /// se evalúa como petición de terceros a la raíz del dominio.
    pub fn check_host(&self, host: &str) -> Option<BlockKind> {
        let url = format!("https://{host}/");
        let req = Request::new(&url, "https://sombra.invalid/", "other", "GET").ok()?;
        if self.privacy.check_network_request(&req).should_block() {
            return Some(BlockKind::Tracker);
        }
        if self.ads.check_network_request(&req).should_block() {
            return Some(BlockKind::Ad);
        }
        None
    }

    /// Decide si una petición concreta de una página debe bloquearse, con su dirección completa.
    /// Así funcionan también las reglas por ruta (`/ads/...`, `/banner.js`), que con solo el
    /// nombre del servidor no se pueden aplicar: las redes de anuncios cambian de servidor a
    /// menudo, pero no de ruta. `kind` es el tipo de recurso de adblock ("script", "image"...).
    /// ¿Lo bloquea una regla propia de Sombra (las de las redes de anuncios que cambian de
    /// nombre)? Si es así, esa web se aparta entera el resto de la sesión (ver tabs.rs).
    pub fn own_hit(&self, url: &str, page: &str, kind: &str) -> bool {
        Request::new(url, page, kind, "GET").is_ok_and(|r| self.own.check_network_request(&r).should_block())
    }

    pub fn check_url(&self, url: &str, page: &str, kind: &str) -> Option<BlockKind> {
        let req = Request::new(url, page, kind, "GET").ok()?;
        if self.privacy.check_network_request(&req).should_block() {
            return Some(BlockKind::Tracker);
        }
        if self.ads.check_network_request(&req).should_block() {
            return Some(BlockKind::Ad);
        }
        None
    }

    /// Selectores CSS a ocultar en una URL concreta (anuncios incrustados, avisos de cookies...).
    pub fn cosmetic_css(&self, url: &str) -> (String, bool, HashSet<String>) {
        let r = self.ads.url_cosmetic_resources(url);
        let mut sel: Vec<String> = r.hide_selectors.into_iter().collect();
        sel.sort();
        (join_css(&sel), r.generichide, r.exceptions)
    }

    /// Reglas genéricas que dependen de las clases e ids presentes en la página.
    pub fn generic_css(&self, classes: &[String], ids: &[String], exceptions: &HashSet<String>) -> String {
        let sel = self.ads.hidden_class_id_selectors(classes, ids, exceptions);
        join_css(&sel)
    }
}

fn join_css(sel: &[String]) -> String {
    if sel.is_empty() {
        return String::new();
    }
    // Se agrupan en bloques para que un selector inválido no anule todos los demás.
    sel.chunks(200)
        .map(|c| format!("{}{{display:none!important}}", c.join(",")))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reglas_de_ventanas_emergentes() {
        let b = Blocker::new();
        // EasyList: ||closercopy.cfd^$popup (antes se ignoraba).
        assert!(b.check_popup("https://closercopy.cfd/abc", "https://web.example/"));
        assert!(!b.check_popup("https://www.wikipedia.org/", "https://web.example/"));
        assert_eq!(popup_rules("||a.example^$popup\n||b.example^$script\n/x/$popup,third-party\n"), "||a.example^$document\n/x/$document,third-party\n");
    }

    #[test]
    fn reglas_por_ruta_con_la_direccion_completa() {
        let b = Blocker::new();
        // Un servidor cualquiera: por el nombre no se puede saber, por la ruta sí.
        assert_eq!(b.check_host("cdn-cualquiera.example"), None);
        assert_eq!(b.check_url("https://cdn-cualquiera.example/js/prebid-library.js", "https://web.example/", "script"), Some(BlockKind::Ad));
        // Lo normal de la web no se toca.
        assert_eq!(b.check_url("https://web.example/js/app.js", "https://web.example/", "script"), None);
        assert_eq!(b.check_url("https://web.example/img/portada.jpg", "https://web.example/", "image"), None);
    }

    #[test]
    fn reglas_propias_cargadores_de_dominio_cambiante() {
        let b = Blocker::new();
        let web = "https://www.webdevideo.example/ver/1/";
        // Los tres cargadores vistos (y uno inventado con otro nombre: el dominio cambia).
        for u in [
            "https://pm.motaflavine.com/rDvWK2dPfRluF/78454",
            "https://qv.ithielalture.com/tsLRLlEr4Gml92/19633",
            "https://ug.moulagebaconer.com/s51zCZwAu2A/116828",
            "https://zx.otronombreraro.cfd/Ab12Cd34Ef5/123456",
        ] {
            assert_eq!(b.check_url(u, web, "script"), Some(BlockKind::Ad), "{u}");
        }
        // Lo normal no se toca: misma forma pero de la propia web, o rutas corrientes de otros sitios.
        assert_eq!(b.check_url("https://pm.webdevideo.example/rDvWK2dPfRluF/78454", web, "script"), None);
        assert_eq!(b.check_url("https://cdn.jsdelivr.net/npm/vue@3/dist/vue.global.js", web, "script"), None);
        assert_eq!(b.check_url("https://www.youtube.com/watch/dQw4w9WgXcQ/12345", web, "script"), None);
        assert_eq!(b.check_url("https://zx.otronombreraro.cfd/Ab12Cd34Ef5/123456", web, "image"), None);
        // Subdominio de país y ruta con huella en minúsculas: es lo normal de un CDN, no se toca.
        assert_eq!(b.check_url("https://eu.cdnejemplo.com/a1b2c3d4e5f6/12345", web, "script"), None);
    }

    #[test]
    fn reglas_propias_plan_b_de_anuncios() {
        let b = Blocker::new();
        let web = "https://reproductor.example/e/abc123";
        // El visto en el reproductor, todo lo que cuelga de su dominio, y otro inventado con la misma forma.
        assert_eq!(b.check_url("https://adpfubcpihij.in/mcawi", web, "script"), Some(BlockKind::Ad));
        assert_eq!(b.check_url("https://adpfubcpihij.in/vt/lcev/tzuhhao?zi=531", web, "script"), Some(BlockKind::Ad));
        assert_eq!(b.check_url("https://www.adpfubcpihij.in/static/image/pn/5bd/da8/e0a/5bdda8e0a72aceef38f465e987a0c099bf0ee6dd.jpg", web, "image"), Some(BlockKind::Ad));
        assert_eq!(b.check_url("https://qwertzuiopas.online/kfjeu", web, "script"), Some(BlockKind::Ad));
        // Los de 2026-12-13: ruta de 7 letras y un segundo dominio más corto.
        assert_eq!(b.check_url("https://miqompwhaaxl.in/ttorwyk", web, "script"), Some(BlockKind::Ad));
        assert_eq!(b.check_url("https://apxcacok.in/ttorwyk", web, "script"), Some(BlockKind::Ad));
        // Son reglas propias (la web se aparta toda la sesión); lo de EasyList no.
        assert!(b.own_hit("https://apxcacok.in/ttorwyk", web, "script"));
        assert!(!b.own_hit("https://cdn-cualquiera.example/js/prebid-library.js", web, "script"));
        // Lo normal no se toca: con subdominio, nombre corto, ruta con carpetas, extensión o consulta,
        // de la propia web, o que no es un script.
        assert_eq!(b.check_url("https://unpkg.com/react", web, "script"), None);
        assert_eq!(b.check_url("https://cdn.cloudflare.com/jquery", web, "script"), None);
        assert_eq!(b.check_url("https://jquery.com/jquery", web, "script"), None);
        assert_eq!(b.check_url("https://qwertzuiopas.online/kfjeuabcd", web, "script"), None);
        assert_eq!(b.check_url("https://qwertzuiopas.online/kfjeu/app", web, "script"), None);
        assert_eq!(b.check_url("https://qwertzuiopas.online/kfjeu.js", web, "script"), None);
        assert_eq!(b.check_url("https://qwertzuiopas.online/kfjeu?v=1", web, "script"), None);
        assert_eq!(b.check_url("https://qwertzuiopas.online/kfjeu", "https://qwertzuiopas.online/", "script"), None);
        assert_eq!(b.check_url("https://qwertzuiopas.online/kfjeu", web, "image"), None);
    }

    #[test]
    fn reglas_propias_tarjetas_en_el_reproductor() {
        let b = Blocker::new();
        let web = "https://reproductor.example/e/abc123";
        // El cargador visto, todo lo que cuelga de su dominio, y otro inventado con la misma forma.
        assert_eq!(b.check_url("https://feafree.org/14/0ed591400877d316744c6353cd338f08", web, "script"), Some(BlockKind::Ad));
        assert_eq!(b.check_url("https://feafree.org/20", web, "script"), Some(BlockKind::Ad));
        assert_eq!(b.check_url("https://feafree.org/25", web, "fetch"), Some(BlockKind::Ad));
        assert_eq!(b.check_url("https://otra-red.xyz/7/aaaaaaaaaabbbbbbbbbbccccccccccdd", web, "script"), Some(BlockKind::Ad));
        // Lo normal no se toca: con extensión, ruta más larga, mayúsculas, de la propia web o una imagen.
        assert_eq!(b.check_url("https://cdn.example.com/14/0ed591400877d316744c6353cd338f08.js", web, "script"), None);
        assert_eq!(b.check_url("https://cdn.example.com/v/14/0ed591400877d316744c6353cd338f08", web, "script"), None);
        assert_eq!(b.check_url("https://cdn.example.com/14/0ED591400877D316744C6353CD338F08", web, "script"), None);
        assert_eq!(b.check_url("https://reproductor.example/14/0ed591400877d316744c6353cd338f08", web, "script"), None);
        assert_eq!(b.check_url("https://cdn.example.com/14/0ed591400877d316744c6353cd338f08", web, "image"), None);
    }
}
