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
}

fn engine_from(lists: &[&str]) -> Engine {
    let mut set = FilterSet::new(false);
    for l in lists {
        set.add_filter_list(l.to_string(), ParseOptions::default());
    }
    Engine::new_with_filter_set(set)
}

impl Blocker {
    pub fn new() -> Self {
        let ads = engine_from(&[
            include_str!("../filters/easylist.txt"),
            include_str!("../filters/easylistspanish.txt"),
            include_str!("../filters/cookies.txt"),
        ]);
        let privacy = engine_from(&[include_str!("../filters/easyprivacy.txt")]);
        Self { ads, privacy }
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
    fn reglas_por_ruta_con_la_direccion_completa() {
        let b = Blocker::new();
        // Un servidor cualquiera: por el nombre no se puede saber, por la ruta sí.
        assert_eq!(b.check_host("cdn-cualquiera.example"), None);
        assert_eq!(b.check_url("https://cdn-cualquiera.example/js/prebid-library.js", "https://web.example/", "script"), Some(BlockKind::Ad));
        // Lo normal de la web no se toca.
        assert_eq!(b.check_url("https://web.example/js/app.js", "https://web.example/", "script"), None);
        assert_eq!(b.check_url("https://web.example/img/portada.jpg", "https://web.example/", "image"), None);
    }
}
