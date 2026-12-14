# Política de privacidad de Sombra / Sombra privacy policy

*Última actualización: 1 de diciembre de 2026.*

Sombra es un navegador libre (GPL-3.0-or-later). **No recoge datos personales, no tiene telemetría, no muestra publicidad y no envía nada a su autor ni a terceros** salvo lo que tú le pides al navegar.

## Qué guarda y dónde

Todo se queda **en tu equipo**, en la carpeta de datos de Sombra:

- **Modo normal:** historial, sesión (pestañas abiertas), favoritos, ajustes, permisos que hayas dado a cada web, cookies y caché del motor. Puedes borrarlo todo con el Limpiador (`Ctrl+Mayús+Supr`) o elegir en Ajustes que el historial no se guarde.
- **Modo Sombra:** nada. Historial, cookies y caché viven solo en memoria y se borran al cerrar.
- **Contraseñas:** en una bóveda cifrada (XChaCha20-Poly1305 con clave derivada por Argon2id de tu contraseña maestra). Nunca salen del equipo y nadie más puede leerlas.

## A quién se conecta

Solo a lo necesario para lo que tú haces:

- **Las webs que abres.** Cada web tiene su propia política de privacidad.
- **La red Tor**, en el modo Sombra, para llevar el tráfico de esas webs.
- **El DNS seguro** (Cloudflare `1.1.1.1` o AdGuard), en el modo normal y solo si está activado en Ajustes, para traducir el nombre de cada web en su dirección.
- **El buscador que elijas** cuando buscas desde la barra (por defecto, DuckDuckGo por Tor).
- **Microsoft Edge WebView2**, el motor de las páginas en Windows, que Windows mantiene actualizado. Política de Microsoft: <https://privacy.microsoft.com/privacystatement>.

- **Las webs de las listas de bloqueo** (easylist.to, easylist-downloads.adblockplus.org y secure.fanboy.co.nz), cada pocos días y solo si el bloqueo de anuncios está encendido, para tener las listas al día. Se descargan por Tor si ya está conectado; no se envía nada tuyo. Si no se pueden bajar, se usan las que van dentro del programa.

## Control para IAs

La puerta para IAs está **apagada** por defecto. Si la activas, solo escucha en tu propio equipo (`127.0.0.1`), con una clave que cambia cada vez; cada IA nueva necesita tu permiso, enviar formularios también, y las IAs nunca ven tus contraseñas.

## Programas externos

En una pestaña normal, Sombra puede abrir **AutoFirma** (si la tienes instalada) cuando una web de la administración lo pide, y el gestor de certificados de Windows cuando tú lo pulsas. En el modo Sombra nunca.

## Contacto

Dudas o problemas: <https://github.com/frankeshb-sudo/sombra/issues>.

---

*English summary: Sombra collects no personal data, has no telemetry and no ads. Everything it stores (history, session, bookmarks, settings, cookies, encrypted password vault) stays on your device and can be erased at any time; Sombra mode stores nothing at all. It only connects to the websites you open, the Tor network (Sombra mode), the secure DNS provider you enable (Cloudflare or AdGuard), your chosen search engine and Microsoft's WebView2 engine updates. The AI control API is off by default and only listens on 127.0.0.1. Contact: GitHub issues.*
