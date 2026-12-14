// Sombra - lógica de la interfaz. Licencia GPL-3.0-or-later.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

const COUNTRIES = ['', 'DE', 'NL', 'FR', 'US', 'GB', 'CH', 'SE', 'FI', 'NO', 'AT', 'RO', 'CA', 'LU', 'PL', 'ES', 'IT', 'CZ', 'IS', 'JP'];
// [nombre, URL, privacidad: max | good | low]
const ENGINES = [
  ['DuckDuckGo (.onion)', 'https://duckduckgogg42xjoc72x3sjasowoarfbgcmvfimaftt6twagswzczad.onion/?q=%s', 'max'],
  ['DuckDuckGo', 'https://duckduckgo.com/?q=%s', 'good'],
  ['Startpage', 'https://www.startpage.com/do/search?q=%s', 'good'],
  ['Brave Search', 'https://search.brave.com/search?q=%s', 'good'],
  ['Mojeek', 'https://www.mojeek.com/search?q=%s', 'good'],
  ['Qwant', 'https://www.qwant.com/?q=%s', 'good'],
  ['Ecosia', 'https://www.ecosia.org/search?q=%s', 'good'],
  ['Google', 'https://www.google.com/search?q=%s', 'low'],
  ['Bing', 'https://www.bing.com/search?q=%s', 'low'],
];
function engineLevel(url) { const e = ENGINES.find(x => x[1] === url); return e ? e[2] : 'custom'; }
function privacyNote(url) {
  const lvl = engineLevel(url);
  return { cls: lvl, text: lvl === 'max' ? t('engMax') : lvl === 'good' ? t('engGood') : lvl === 'low' ? t('engLow') : t('engCustom') };
}
const ACCENTS = { violet: '#7f77dd', blue: '#378add', green: '#1d9e75', pink: '#d4537e', orange: '#d85a30' };

let S = null;           // último estado recibido de Rust
let editingAddr = false;
let sugOpen = false;    // sugerencias de la barra de direcciones a la vista
let pageOpen = null;    // 'settings' | 'history' | null
let lastLang = null;

/* ---------- utilidades ---------- */
function el(tag, cls, text) { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }
function hostOf(u) { try { return new URL(u).hostname.replace(/^www\./, ''); } catch { return u; } }
function activeTab() { return S && S.tabs.find(x => x.id === S.active); }
let popupNote = null; // el aviso de ventanas bloqueadas que está a la vista (ver popupBlocked)
function engineName(url) { const e = ENGINES.find(x => x[1] === url || x[1].replace('%s', '') === url); return e ? e[0] : hostOf(url); }
function countryName(code) {
  if (!code) return t('any');
  try { return new Intl.DisplayNames([LANG], { type: 'region' }).of(code); } catch { return code; }
}

/* ---------- zona de contenido: le dice a Rust dónde dibujar la web ---------- */
function reportRect() {
  const r = $('content').getBoundingClientRect();
  const narrowPanel = !$('panel').classList.contains('hidden') && window.innerWidth <= 720;
  const hide = narrowPanel || !!pageOpen || sugOpen;
  invoke('set_content_rect', { x: r.left, y: r.top, w: hide ? 0 : r.width, h: hide ? 0 : r.height }).catch(() => {});
}
new ResizeObserver(reportRect).observe($('content'));
window.addEventListener('resize', reportRect);

/* ---------- apariencia ---------- */
function applyAppearance(s) {
  const root = document.documentElement;
  const theme = s.theme === 'system' ? (matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark') : s.theme;
  root.dataset.theme = theme;
  root.dataset.accent = s.accent || 'violet';
  root.dataset.compact = s.compact ? '1' : '0';
  root.style.setProperty('--fs', (s.font_size || 13) + 'px');
  $('bookmarks').classList.toggle('hidden', !s.show_bookmarks);
  if (s.language !== lastLang) {
    lastLang = s.language;
    applyI18n(s.language);
    fillStaticLists();
    if (pageOpen) openPage(pageOpen);
  }
  if (S.tabs) updateSearchUI();
}
matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => S && applyAppearance(S.settings));

/* ---------- pintado ---------- */
const MASK_SVG = '<svg viewBox="0 0 24 24"><path d="M3 11h18M6 11l2.2-6h7.6L18 11"/><circle cx="7.5" cy="16" r="2.6"/><circle cx="16.5" cy="16" r="2.6"/><path d="M10.1 16h3.8"/></svg>';
// Buscador de la pestaña activa: un buscador .onion solo existe dentro de Tor; en modo normal
// Sombra usa su versión de internet (igual que hace el motor al buscar).
function activeSearch() {
  const a = activeTab(), s = S.settings.search;
  const normal = a ? !a.private : !S.settings.default_private;
  return normal && s.includes('.onion') ? 'https://duckduckgo.com/?q=%s' : s;
}
function updateSearchUI() {
  const se = activeSearch();
  const a = activeTab();
  const normal = a ? !a.private : !S.settings.default_private;
  $('search').placeholder = t(normal ? 'searchPhNormal' : 'searchPh', { e: engineName(se) });
  const n = privacyNote(se);
  if (normal) n.text = t('engNormal');
  $('search-note').textContent = n.text;
  $('search-note').className = 'priv ' + n.cls;
}

let lastTabsKey = '';
/* Ordenar pestañas arrastrándolas (con el puntero: el arrastre HTML no siempre llega en
   WebView2). Mientras se arrastra no se redibuja la barra. */
const tabDrag = { id: null, el: null, x0: 0, moved: false };
function tabDragStart(ev, b, id) {
  if (ev.button !== 0 || ev.target.closest('.x')) return;
  Object.assign(tabDrag, { id, el: b, x0: ev.clientX, moved: false });
  b.setPointerCapture(ev.pointerId);
  b.onpointermove = (e) => {
    const dx = e.clientX - tabDrag.x0;
    if (!tabDrag.moved && Math.abs(dx) < 6) return;
    tabDrag.moved = true;
    b.classList.add('dragging');
    b.style.transform = `translateX(${dx}px)`;
  };
  const end = (e) => {
    b.onpointermove = b.onpointerup = b.onpointercancel = null;
    const moved = tabDrag.moved;
    if (moved && e.type === 'pointerup') {
      // Posición nueva: cuántas de las otras pestañas quedan antes del puntero.
      const rtl = document.documentElement.dir === 'rtl';
      const others = [...$('tabs').children].filter(x => x !== b);
      const to = others.filter(x => { const r = x.getBoundingClientRect(); const mid = r.left + r.width / 2; return rtl ? mid > e.clientX : mid < e.clientX; }).length;
      invoke('move_tab', { id, to });
    }
    b.classList.remove('dragging');
    b.style.transform = '';
    tabDrag.id = null;
    // Solo se redibuja a la fuerza si se ha movido: si no, el botón pulsado desaparecería antes
    // de su "click" y la pestaña no se activaría.
    if (moved) lastTabsKey = '';
    renderTabs();
    // El "click" que sigue a soltar no debe activar la pestaña.
    setTimeout(() => { tabDrag.moved = false; }, 0);
  };
  b.onpointerup = end;
  b.onpointercancel = end;
}

function renderTabs() {
  if (tabDrag.id !== null) return;
  // Solo se redibuja si algo ha cambiado (evita parpadeos con webs que cambian sin parar).
  const key = JSON.stringify([S.tabs, S.active, S.bookmarks.map(b => b.url), LANG, editingAddr]);
  if (key === lastTabsKey) return;
  lastTabsKey = key;
  const box = $('tabs');
  box.textContent = '';
  for (const tab of S.tabs) {
    const b = el('button', 'tab' + (tab.id === S.active ? ' active' : '') + (tab.private ? ' private' : ''));
    b.setAttribute('role', 'tab');
    b.title = (tab.private ? t('modeSombra') + ' · ' : '') + (tab.url || t('newTabTitle'));
    if (tab.loading) b.append(el('span', 'spin'));
    else if (tab.private) { const m = el('span', 'pv'); m.innerHTML = MASK_SVG; b.append(m); }
    else if (/^data:image\/png;base64,[A-Za-z0-9+/=]+$/.test(tab.favicon || '')) {
      const f = el('img', 'fav'); f.src = tab.favicon; f.alt = ''; f.draggable = false; b.append(f);
    }
    // Con dirección (abierta o dormida, recuperada de la sesión anterior): su título.
    b.append(el('span', 't', tab.url ? (tab.title || hostOf(tab.url)) : t('newTabTitle')));
    const x = el('span', 'x');
    x.innerHTML = '<svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6L6 18"/></svg>';
    x.onclick = (ev) => { ev.stopPropagation(); invoke('close_tab', { id: tab.id }); };
    b.append(x);
    b.onclick = () => { if (tabDrag.moved) return; closePage(); invoke('activate_tab', { id: tab.id }); };
    b.onauxclick = (ev) => { if (ev.button === 1) invoke('close_tab', { id: tab.id }); };
    b.onpointerdown = (ev) => tabDragStart(ev, b, tab.id);
    box.append(b);
  }
  const a = activeTab();
  // Modo de la pestaña activa: la barra se tiñe en modo Sombra para no confundirlos nunca.
  const priv = !!(a && a.private);
  document.body.classList.toggle('sombra', priv);
  $('mode-name').textContent = t(priv ? 'modeSombra' : 'modeNormal');
  $('mode-note').textContent = t(priv ? 'modeSombraNote' : 'modeNormalNote');
  $('addr').placeholder = t(priv ? 'addrPhSombra' : 'addrPh');
  updateSearchUI();
  const warn = !!(a && !a.has_view && a.https_warn);
  // La web no se pudo abrir: página de error de Sombra, con el motivo y qué se puede hacer.
  const err = a && a.error ? a.error : '';
  $('neterror').classList.toggle('hidden', !err);
  if (err) {
    const host = hostOf(a.url);
    $('ne-text').textContent = has('err_' + err) ? t('err_' + err, { host }) : t('err_connect', { host });
    $('ne-url').textContent = a.url;
    const fix = err === 'securedns' ? 'errDnsOff' : (err === 'tor' || err === 'torwait') ? 'errNewId' : '';
    $('ne-fix').classList.toggle('hidden', !fix);
    if (fix) $('ne-fix').textContent = t(fix);
    $('ne-fix').dataset.fix = fix;
  }
  $('newtab').classList.toggle('hidden', !!(a && a.has_view) || warn || !!err);
  $('httpswarn').classList.toggle('hidden', !warn);
  if (warn) {
    $('hw-text').textContent = t('hwText', { host: hostOf(a.url) });
    $('hw-url').textContent = a.url;
  }
  // Páginas de Sombra (Ajustes, Historial, Contraseñas): la barra lo dice. Una web no puede
  // escribir en la barra, así que una pantalla de contraseñas falsa nunca lleva «Sombra · …».
  document.body.classList.toggle('internal-page', !!pageOpen);
  if (!editingAddr) $('addr').value = pageOpen ? 'Sombra · ' + t(pageOpen) : a && (a.has_view || warn) ? a.url : '';
  const isHttps = a && a.url.startsWith('https://');
  // Certificado no válido aceptado en esta web: aviso, nunca verde.
  const certBad = !!(a && a.cert_bad && (() => { try { return new URL(a.url).hostname === a.cert_bad; } catch { return false; } })());
  $('addr-lock').style.color = !a || (!a.has_view && !warn) ? 'var(--muted)' : isHttps && !certBad ? 'var(--ok)' : 'var(--warn)';
  const marked = a && S.bookmarks.some(b => b.url === a.url);
  $('btn-star').classList.toggle('on', !!marked);
  document.title = a && a.has_view ? (a.title || 'Sombra') + ' · Sombra' : 'Sombra';
}

let bmKey = '';
function renderBookmarks() {
  const key = JSON.stringify(S.bookmarks) + LANG;
  if (key === bmKey) return;
  bmKey = key;
  const bar = $('bookmarks'); bar.textContent = '';
  const sp = $('speed'); sp.textContent = '';
  let dials = 0;
  // En la barra, los favoritos sueltos; los importados en carpetas salen al buscar en la barra
  // de direcciones. En la pestaña nueva, como mucho 24 accesos.
  for (const b of S.bookmarks.filter(b => !b.folder)) {
    const btn = el('button', 'bm', b.title || hostOf(b.url));
    btn.title = b.url + '\n' + t('removeBm');
    btn.onclick = () => { closePage(); invoke('navigate', { id: null, input: b.url }); };
    btn.oncontextmenu = (ev) => { ev.preventDefault(); invoke('remove_bookmark', { url: b.url }).then(refresh); };
    bar.append(btn);
    const d = el('div', 'dial');
    d.append(el('div', 'l', ((b.title || hostOf(b.url)).trim()[0] || '?').toUpperCase()), el('div', 'n', b.title || hostOf(b.url)));
    d.onclick = btn.onclick;
    d.oncontextmenu = btn.oncontextmenu;
    if (dials++ < 24) sp.append(d);
  }
}

function renderStatus() {
  const cur = activeTab();
  if (popupNote && (!cur || cur.id !== popupNote.tab || hostOf(cur.url) !== popupNote.host)) clearPopupNote();
  const tor = S.tor;
  // Tor sin arrancar todavía (solo se pone en marcha al usar el modo Sombra): no es un fallo.
  const idle = tor.idle && !tor.ready;
  const ok = tor.ready || idle;
  const sh = $('shield');
  sh.className = 'pill ' + (ok ? (S.settings.blocking_enabled ? 'ok' : 'warn') : tor.error ? 'bad' : 'warn');
  $('shield-txt').textContent = ok ? (S.settings.blocking_enabled ? t('shieldOk') : t('blockingOff')) : tor.error ? t('shieldBad') : t('shieldWait') + ' ' + Math.round(tor.progress * 100) + '%';
  // Si Tor sabe por qué no conecta, se explica en tu idioma (el error técnico de Tor, en inglés,
  // queda al pasar el ratón).
  $('tor-line').textContent = tor.ready ? t('ready') : idle ? t('torIdle') : tor.blocked ? t('torBlocked_' + tor.blocked) : (tor.error ? t('torErr') : t('shieldWait') + '… ' + Math.round(tor.progress * 100) + '%');
  $('tor-line').title = !tor.ready && tor.error ? tor.error : '';
  $('tor-fill').style.width = Math.round((tor.ready ? 1 : tor.progress) * 100) + '%';
  $('tor-bar').classList.toggle('hidden', ok);
  $('p-tor').textContent = tor.ready ? t('ready') : idle ? t('torIdle') : Math.round(tor.progress * 100) + '%';
  $('p-country').textContent = countryName(tor.country);
  $('p-leaks').textContent = S.stats.leaks;
  $('s-page').textContent = S.stats.page;
  $('s-ads').textContent = S.stats.ads;
  $('s-trk').textContent = S.stats.trackers;
  $('t-block').checked = S.settings.blocking_enabled;
  if (document.activeElement !== $('country')) $('country').value = tor.country || '';
  const c = S.control;
  $('t-ai').checked = c.enabled;
  $('btn-cut').classList.toggle('hidden', !c.enabled);
  // Pestaña normal: no usa Tor; el escudo solo indica el bloqueador.
  const an = activeTab();
  if (an && !an.private) {
    sh.className = 'pill ' + (S.settings.blocking_enabled ? 'ok' : 'warn');
    $('shield-txt').textContent = t('modeNormal') + ' · ' + (S.settings.blocking_enabled ? t('shieldNormal') : t('blockingOff'));
    // Modo pruebas: que no se olvide que el tráfico de esta pestaña pasa por Burp.
    if (S.burp) {
      sh.className = 'pill bad';
      $('shield-txt').textContent = t('burpPill');
    }
  }
  renderBurp();
  let info = c.enabled ? t('aiOn', { p: c.port, f: c.token_file }) : t('aiOff');
  const recent = c.client && (Date.now() / 1000 - c.client.time) < 30;
  if (c.enabled && c.client) info += '\n' + t('aiNow', { n: c.client.name, a: c.client.action });
  $('ai-info').textContent = info;
  $('ai-pill').classList.toggle('hidden', !(c.enabled && recent));
  if (c.client) $('ai-name').textContent = c.client.name;
}

async function refresh() {
  try {
    S = await invoke('get_state');
    $('app-ver').textContent = 'Sombra ' + S.version + (S.edition ? ' · ' + S.edition : '');
    applyAppearance(S.settings);
    renderTabs(); renderBookmarks(); renderStatus();
  } catch (e) { console.error(e); }
}

async function refreshPrivacy() {
  try {
    const p = await invoke('page_privacy');
    renderJs(p);
    if (!p) { $('fp').textContent = t('fpNone'); return; }
    const kinds = Object.keys(p.kinds || {}).join(', ');
    $('fp').textContent = p.fp ? t('fpSome', { n: p.fp, k: kinds }) : t('fpNone');
  } catch { $('fp').textContent = t('fpNone'); renderJs(null); }
}

// Nivel de seguridad: JavaScript de la web abierta, con botón para permitirlo o bloquearlo.
let jsInfo = null;
function renderJs(p) {
  jsInfo = p && p.level > 0 && p.host ? p : null;
  $('js-card').classList.toggle('hidden', !jsInfo);
  if (!jsInfo) return;
  $('js-state').textContent = t(jsInfo.js ? 'jsOn' : 'jsOff', { host: jsInfo.host });
  $('js-toggle').textContent = t(jsInfo.site_allowed ? 'jsBlock' : 'jsAllow', { host: jsInfo.host });
  // Si está permitida solo por el nivel (más seguro + https), no hace falta el botón.
  $('js-toggle').classList.toggle('hidden', jsInfo.js && !jsInfo.site_allowed);
}
$('js-toggle').onclick = async () => {
  if (!jsInfo) return;
  await invoke('set_js_site', { host: jsInfo.host, allow: !jsInfo.site_allowed }).catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]]));
  setTimeout(refreshPrivacy, 1500);
};

// Las horas de la interfaz, en tu zona real (con la huella reforzada el motor va en UTC).
function tzo(o) {
  const z = window.__SYS_TZ;
  try { if (z) { new Intl.DateTimeFormat('en', { timeZone: z }); return Object.assign({ timeZone: z }, o); } } catch (e) {}
  return o || {};
}

function logText(l) {
  if (l.code && has('log_' + l.code)) {
    const p = Object.assign({}, l.params || {});
    if (Array.isArray(p.what)) p.what = p.what.map(w => t('c' + w[0].toUpperCase() + w.slice(1))).join(', ');
    return t('log_' + l.code, p);
  }
  return l.message;
}

async function refreshLogs() {
  const logs = await invoke('get_logs');
  const box = $('logs'); box.textContent = '';
  for (const l of logs.slice(-80).reverse()) {
    const d = el('div', 'log ' + l.kind);
    const time = new Date(l.time * 1000).toLocaleTimeString(LANG, tzo());
    d.append(el('span', 'k', t('kind_' + l.kind) + ' ' + time), document.createTextNode(logText(l)));
    box.append(d);
  }
}

/* ---------- avisos (sobre la web, empujando el contenido hacia abajo) ---------- */
// Los lectores de pantalla los anuncian (role). Los que piden permiso se llevan el foco del
// teclado (al aviso, no a un botón: un Intro nunca acepta nada; con Tab se llega a los
// botones), salvo si estás escribiendo en Sombra (barra, Ajustes). Al cerrarse, el foco vuelve
// a donde estaba.
function showAlert(kind, msg, buttons) {
  const a = el('div', 'alert ' + kind);
  const ask = kind === 'approval' || (kind === 'cred' && buttons.length > 1);
  const before = document.activeElement;
  const typing = before && /^(INPUT|TEXTAREA|SELECT)$/.test(before.tagName);
  a.setAttribute('role', ask ? 'alertdialog' : 'alert');
  const m = el('span', 'msg', msg);
  m.id = 'alert-msg-' + (++alertSeq);
  a.setAttribute('aria-describedby', m.id);
  a.append(m);
  for (const [label, cls, fn] of buttons) {
    const b = el('button', cls, label);
    b.onclick = () => {
      fn && fn(); a.remove(); reportRect();
      if (document.activeElement === document.body && before && before.isConnected && before !== document.body) before.focus();
    };
    a.append(b);
  }
  $('alerts').append(a);
  reportRect();
  if (ask && !typing) { a.tabIndex = -1; a.focus(); }
  return a;
}
let alertSeq = 0;
const approvalEls = new Map();
function errText(e) { const s = String(e); return has(s) ? t(s) : s; }

/* ---------- páginas internas ---------- */
function openPage(which) {
  pageOpen = which;
  $('page').classList.remove('hidden');
  $('view-settings').classList.toggle('hidden', which !== 'settings');
  $('view-history').classList.toggle('hidden', which !== 'history');
  $('view-passwords').classList.toggle('hidden', which !== 'passwords');
  $('page-title').textContent = t(which);
  lastTabsKey = null; renderTabs();
  reportRect();
  if (which === 'settings') fillSettings();
  if (which === 'history') loadHistory();
  if (which === 'passwords') showVault();
}
function closePage() {
  if (!pageOpen) return;
  if (pageOpen === 'passwords') clearVaultForms();
  pageOpen = null;
  $('page').classList.add('hidden');
  lastTabsKey = null; renderTabs();
  reportRect();
}

function fillStaticLists() {
  const sl = $('s-lang'); sl.textContent = '';
  const auto = el('option', null, t('langAuto')); auto.value = 'auto'; sl.append(auto);
  for (const [code, name] of Object.entries(LANG_NAMES)) { const o = el('option', null, name); o.value = code; sl.append(o); }
  const se = $('s-engine'); se.textContent = '';
  for (const [name, url, lvl] of ENGINES) { const o = el('option', null, name + (lvl === 'max' ? ' — ' + t('recommended') : '')); o.value = url; se.append(o); }
  const oc = el('option', null, t('custom')); oc.value = 'custom'; se.append(oc);
  const co = $('country'); const cur = co.value; co.textContent = '';
  for (const code of COUNTRIES) { const o = el('option', null, countryName(code)); o.value = code; co.append(o); }
  co.value = cur;
  const sw = $('s-accent'); sw.textContent = '';
  for (const [k, color] of Object.entries(ACCENTS)) {
    const b = el('button', 'sw'); b.style.background = color; b.title = k; b.dataset.k = k;
    b.onclick = () => save({ accent: k });
    sw.append(b);
  }
}

/* Permisos guardados de las webs: cada uno se puede cambiar o quitar (se volverá a preguntar). */
async function loadPerms() {
  const list = await invoke('site_perms').catch(() => []);
  const box = $('s-perms'); box.textContent = '';
  if (!list.length) { box.append(el('p', 'muted small', t('sitePermsNone'))); return; }
  for (const p of list) {
    const row = el('div', 'perm-row');
    row.append(el('span', 'po', p.origin.replace(/^https:\/\//, '')), el('span', 'pk', t('perm_' + p.perm)));
    const sel = el('select', 'field');
    for (const [v, k] of [['1', 'permAllowed'], ['0', 'permBlocked']]) { const o = el('option', '', t(k)); o.value = v; sel.append(o); }
    sel.value = p.allow ? '1' : '0';
    sel.onchange = () => invoke('site_perm_set', { origin: p.origin, perm: p.perm, allow: sel.value === '1' }).then(loadPerms);
    const rm = el('button', 'rm'); rm.title = t('remove');
    rm.innerHTML = '<svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6L6 18"/></svg>';
    rm.onclick = () => invoke('site_perm_set', { origin: p.origin, perm: p.perm, allow: null }).then(loadPerms);
    row.append(sel, rm);
    box.append(row);
  }
}

/* Ayuda: la web de preguntas frecuentes, en una pestaña normal (en español o en inglés). */
const HELP_URL = 'https://frankeshb-sudo.github.io/sombra/';
function openHelp() {
  closePage();
  invoke('new_tab', { url: HELP_URL + (['es', 'ca'].includes(LANG) ? '' : 'en/'), private: false });
}
$('btn-help').onclick = openHelp;

/* Importar de otro navegador: favoritos (perfil por perfil) y contraseñas (CSV exportado). */
function impMsg(text) { const m = $('imp-msg'); m.textContent = text; m.classList.remove('hidden'); }
async function loadImport() {
  const list = await invoke('import_sources').catch(() => []);
  // Se vacía después de esperar: si se piden dos listas seguidas, no salen repetidas.
  const box = $('imp-list'); box.textContent = '';
  if (!list.length) { box.append(el('p', 'muted small', t('importNone'))); return; }
  for (const s of list) {
    const row = el('div', 'perm-row');
    row.append(el('span', 'po', s.browser + ' · ' + s.profile), el('span', 'pk', t('importCount', { n: s.count })));
    const b = el('button', 'btn', t('importBm'));
    b.disabled = !s.count;
    b.onclick = async () => {
      b.disabled = true;
      try { const r = await invoke('import_bookmarks', { id: s.id }); impMsg(t('importBmDone', { n: r.added })); refresh(); }
      catch (err) { showAlert('notice', errText(err), [[t('ok'), '', null]]); }
      finally { b.disabled = false; }
    };
    row.append(b);
    box.append(row);
  }
}
$('imp-pass').onclick = () => $('imp-file').click();
$('imp-file').onchange = async (e) => {
  const f = e.target.files[0];
  e.target.value = '';
  if (!f) return;
  if (f.size > 5 * 1024 * 1024) { showAlert('notice', t('importTooBig'), [[t('ok'), '', null]]); return; }
  try {
    const r = await invoke('import_passwords', { csv: await f.text() });
    impMsg(t('importPassDone', { a: r.added, u: r.kept, s: r.skipped }));
  } catch (err) { showAlert('notice', errText(err), [[t('ok'), '', null]]); }
};

function fillSettings() {
  loadPerms();
  loadImport();
  const s = S.settings;
  $('s-lang').value = s.language;
  $('s-theme').value = s.theme;
  $('s-fs').value = s.font_size; $('s-fs-val').textContent = s.font_size + 'px';
  $('s-compact').checked = s.compact;
  $('s-bmbar').checked = s.show_bookmarks;
  $('s-cleanexit').checked = s.clean_on_exit;
  $('s-histsearch').checked = s.history_searches;
  $('s-restore').checked = s.restore_session !== false;
  $('s-fpstrict').checked = s.fp_strict !== false;
  $('s-httpsonly').checked = s.https_only !== false;
  $('s-securedns').checked = s.secure_dns !== false;
  $('s-block3p').checked = s.block_3p_cookies !== false;
  $('s-defprivate').checked = !!s.default_private;
  const n = privacyNote(s.search);
  $('s-engine-priv').textContent = n.text;
  $('s-engine-priv').className = 'priv ' + n.cls;
  document.querySelectorAll('input[name=hmode]').forEach(r => { r.checked = r.value === s.history_mode; });
  document.querySelectorAll('input[name=seclvl]').forEach(r => { r.checked = Number(r.value) === (s.security_level || 0); });
  document.querySelectorAll('#s-accent .sw').forEach(b => b.classList.toggle('on', b.dataset.k === s.accent));
  invoke('cert_info').then(c => {
    $('cert-mgr').classList.toggle('hidden', !c.manager);
    $('cert-mgr-note').classList.toggle('hidden', !c.manager);
    $('cert-cancel-note').classList.toggle('hidden', !c.manager);
    $('cert-af').textContent = t(c.autofirma ? 'afOk' : 'afNo');
    $('cert-af').className = 'priv ' + (c.autofirma ? 'max' : 'low');
    $('cert-afdl').classList.toggle('hidden', !!c.autofirma);
  }).catch(() => {});
  const known = ENGINES.find(e => e[1] === s.search);
  $('s-engine').value = known ? s.search : 'custom';
  $('s-engine-custom').classList.toggle('hidden', !!known);
  if (!known) $('s-engine-custom').value = s.search;
}

async function save(patch) {
  try {
    S.settings = await invoke('set_settings', { patch });
    applyAppearance(S.settings);
    if (pageOpen === 'settings') fillSettings();
    $('s-engine-err').classList.add('hidden');
    return true;
  } catch (e) {
    $('s-engine-err').textContent = errText(e);
    $('s-engine-err').classList.remove('hidden');
    return false;
  }
}

// Pestañas cerradas (solo en memoria): arriba del historial, para reabrirlas.
async function loadClosed() {
  const items = await invoke('closed_tabs').catch(() => []);
  const list = $('h-closed-list'); list.textContent = '';
  $('h-closed').classList.toggle('hidden', !items.length);
  items.slice(0, 10).forEach((it, i) => {
    const row = el('div', 'h-item');
    const tx = el('div', 'tx');
    const tt = el('div', 'tt', it.title || hostOf(it.url));
    if (it.private) tt.prepend(el('span', 'h-sombra', 'Sombra'));
    tx.append(tt, el('div', 'uu', it.url));
    row.append(tx);
    row.title = t('reopenTab');
    // La lista viene de la más reciente a la más antigua; Rust la guarda al revés.
    row.onclick = () => { closePage(); invoke('reopen_tab', { index: items.length - 1 - i }); };
    list.append(row);
  });
}

async function loadHistory() {
  loadClosed();
  const q = $('h-search').value;
  const r = await invoke('get_history', { query: q, limit: 500 });
  const list = $('h-list'); list.textContent = '';
  const mode = S.settings.history_mode;
  $('h-mode').textContent = t('historyMode') + ': ' + t(mode === 'off' ? 'histOff' : mode === 'save' ? 'histSave' : 'histSession');
  if (!r.items.length) { list.append(el('p', 'muted', t('histEmpty'))); return; }
  let day = '';
  for (const it of r.items) {
    const d = new Date(it.time * 1000);
    const dk = d.toLocaleDateString(LANG, tzo({ weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' }));
    if (dk !== day) { day = dk; list.append(el('div', 'h-day', dk)); }
    const row = el('div', 'h-item');
    const tx = el('div', 'tx');
    tx.append(el('div', 'tt', it.title || hostOf(it.url)), el('div', 'uu', it.url));
    const rm = el('button', 'rm'); rm.title = t('remove');
    rm.innerHTML = '<svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6L6 18"/></svg>';
    rm.onclick = (ev) => { ev.stopPropagation(); invoke('remove_history', { url: it.url }).then(loadHistory); };
    row.append(el('span', 'tm', d.toLocaleTimeString(LANG, tzo({ hour: '2-digit', minute: '2-digit' }))), tx, rm);
    row.onclick = () => { closePage(); invoke('navigate', { id: null, input: it.url }); };
    list.append(row);
  }
}

/* Sugerencias de la barra de direcciones: favoritos e historial de este equipo.
   Mientras escribes no se envía nada a ningún buscador. */
const SUG_ICONS = {
  search: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>',
  go: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18"/>',
  history: '<path d="M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5M12 7v5l3 2"/>',
  bookmark: '<path d="M12 3l2.8 5.7 6.2.9-4.5 4.4 1 6.2-5.5-2.9-5.5 2.9 1-6.2L3 9.6l6.2-.9z"/>',
};
let sugTimer = null, sugSeq = 0, sugItems = [], sugSel = 0, sugTyped = '';
function looksLikeUrl(v) {
  const l = v.toLowerCase();
  return /^https?:\/\//.test(l) || (!/\s/.test(v) && (v.includes('.') || l.startsWith('localhost')) && !v.startsWith('.'));
}
function sugShow(on) {
  if (sugOpen === on) return;
  sugOpen = on;
  $('sug').classList.toggle('hidden', !on);
  $('addr').setAttribute('aria-expanded', on ? 'true' : 'false');
  if (!on) $('addr').removeAttribute('aria-activedescendant');
  reportRect();
}
function sugClose() { clearTimeout(sugTimer); sugSeq++; sugItems = []; sugShow(false); }
function sugRow(kind, title, url, i) {
  const row = el('div', 'sug-row ' + kind);
  row.id = 'sug-' + i;
  row.setAttribute('role', 'option');
  row.innerHTML = '<svg viewBox="0 0 24 24">' + SUG_ICONS[kind] + '</svg>';
  row.append(el('span', 'tt', title));
  if (url) row.append(el('span', 'uu', url));
  if (i === sugSel) { row.classList.add('sel'); row.setAttribute('aria-selected', 'true'); }
  if (kind === 'history') row.title = t('sugRemoveTip');
  // mousedown: que la barra no pierda el foco antes del clic.
  row.onmousedown = (e) => e.preventDefault();
  row.onclick = () => { sugSel = i; if (i > 0) $('addr').value = sugItems[i - 1].url; else $('addr').value = sugTyped; $('addr-form').requestSubmit(); };
  return row;
}
function sugRender() {
  const box = $('sug'), q = sugTyped.trim();
  box.textContent = '';
  if (!q) { sugShow(false); return; }
  const url = looksLikeUrl(q);
  box.append(sugRow(url ? 'go' : 'search', url ? q : t('sugSearch', { q, e: engineName(activeSearch()) }), '', 0));
  sugItems.forEach((it, i) => box.append(sugRow(it.kind, it.title || hostOf(it.url), it.url.replace(/^https?:\/\/(www\.)?/, ''), i + 1)));
  const f = $('addr-form').getBoundingClientRect(), c = $('content').getBoundingClientRect();
  box.style.left = Math.max(4, f.left - c.left) + 'px';
  box.style.width = Math.max(f.width, Math.min(480, c.width - 8)) + 'px';
  $('addr').setAttribute('aria-activedescendant', 'sug-' + sugSel);
  sugShow(true);
}
function sugMove(d) {
  if (!sugOpen) return;
  const n = sugItems.length + 1;
  sugSel = (sugSel + d + n) % n;
  $('addr').value = sugSel > 0 ? sugItems[sugSel - 1].url : sugTyped;
  sugRender();
}
$('addr').addEventListener('input', () => {
  sugTyped = $('addr').value;
  sugSel = 0;
  clearTimeout(sugTimer);
  const q = sugTyped.trim();
  if (!q) { sugClose(); return; }
  const seq = ++sugSeq;
  sugTimer = setTimeout(async () => {
    const items = await invoke('suggest', { query: q }).catch(() => []);
    if (seq !== sugSeq || !editingAddr) return;
    sugItems = items;
    sugRender();
  }, 60);
});
$('addr').addEventListener('keydown', (e) => {
  if (!sugOpen) return;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); sugMove(e.key === 'ArrowDown' ? 1 : -1); }
  else if (e.key === 'Escape') {
    // Primer Esc: se cierran las sugerencias y vuelve lo escrito. El segundo, el de siempre.
    e.preventDefault(); e.stopImmediatePropagation();
    $('addr').value = sugTyped; sugClose();
  } else if (e.key === 'Delete' && e.shiftKey && sugSel > 0 && sugItems[sugSel - 1].kind === 'history') {
    // Mayús+Supr: quita esa web del historial.
    e.preventDefault(); e.stopImmediatePropagation();
    const u = sugItems[sugSel - 1].url;
    sugItems.splice(sugSel - 1, 1);
    sugSel = Math.min(sugSel, sugItems.length);
    $('addr').value = sugSel > 0 ? sugItems[sugSel - 1].url : sugTyped;
    invoke('remove_history', { url: u }).catch(() => {});
    sugRender();
  }
});
$('addr').addEventListener('blur', sugClose);
window.addEventListener('resize', () => { if (sugOpen) sugRender(); });

/* ---------- contraseñas ---------- */
let vaultPhraseShown = false;
const VSECTIONS = ['v-create', 'v-phrase', 'v-unlock', 'v-recover', 'v-main'];
function vShow(id) { for (const s of VSECTIONS) $(s).classList.toggle('hidden', s !== id); const f = $(id).querySelector('input'); if (f) setTimeout(() => f.focus(), 0); }
function vErr(id, e) { const p = $(id); if (e) { p.textContent = errText(e); p.classList.remove('hidden'); } else p.classList.add('hidden'); }
function clearVaultForms() {
  for (const id of ['vc-pass', 'vc-pass2', 'vu-pass', 'vr-phrase', 'vr-pass', 'vr-pass2']) $(id).value = '';
  $('vm-list').textContent = ''; $('vg-out').value = '';
  if (!vaultPhraseShown) $('vp-words').textContent = '';
}
async function showVault(st) {
  if (vaultPhraseShown) return vShow('v-phrase');   // no tapar la frase mientras se apunta
  st = st || await invoke('vault_status');
  if (!st.exists) { vShow('v-create'); vErr('vc-err', st.damaged ? 'vaultDamagedNote' : null); return; }
  if (!st.unlocked) {
    $('vu-hint').textContent = st.hint ? t('vHintIs', { hint: st.hint }) : '';
    if ($('v-recover').classList.contains('hidden')) vShow('v-unlock');
    return;
  }
  vShow('v-main');
  $('vm-autolock').value = String(S.settings.vault_lock_min ?? 15);
  loadVault();
}
async function loadVault() {
  let r;
  try { r = await invoke('vault_list', { query: $('vm-search').value }); } catch (e) { return showVault(); }
  const list = $('vm-list'); list.textContent = '';
  if (!r.items.length) list.append(el('p', 'muted', t('vEmpty')));
  for (const it of r.items) {
    const row = el('div', 'pw-item');
    const tx = el('div', 'tx');
    const pv = el('div', 'pv hidden');
    tx.append(el('div', 'tt', it.host), el('div', 'uu', it.user || '—'), pv);
    const show = el('button', 'btn', t('vShow'));
    show.onclick = async () => {
      if (!pv.classList.contains('hidden')) { pv.textContent = ''; pv.classList.add('hidden'); show.textContent = t('vShow'); return; }
      pv.textContent = await invoke('vault_reveal', { id: it.id }); pv.classList.remove('hidden'); show.textContent = t('vHide');
    };
    const copy = el('button', 'btn', t('vCopy'));
    copy.onclick = async () => copyPass(await invoke('vault_reveal', { id: it.id }));
    const rm = el('button', 'rm'); rm.title = t('remove');
    rm.innerHTML = '<svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6L6 18"/></svg>';
    rm.onclick = () => showAlert('cred', t('vDeleteQ', { host: it.host, user: it.user || '—' }), [
      [t('remove'), '', () => invoke('vault_delete', { id: it.id }).then(loadVault)], [t('cancel'), 'no', null]]);
    row.append(tx, show, copy, rm);
    list.append(row);
  }
  const nv = $('vm-never'); nv.textContent = '';
  if (!r.never.length) nv.append(el('p', 'muted small', '—'));
  for (const h of r.never) {
    const c = el('span', 'chip-x', h); const x = el('button', null, '×'); x.title = t('remove');
    x.onclick = () => invoke('vault_never_remove', { host: h }).then(loadVault);
    c.append(x); nv.append(c);
  }
}
let clipTimer = null;
async function copyPass(p) {
  // Windows: Sombra copia sin historial (Win+V) ni nube y lo borra a los 30 s si sigue ahí.
  let native = true;
  try { await invoke('copy_secret', { text: p }); } catch (e) {
    if (String(e) !== 'unsupported') return showAlert('notice', errText(e), [[t('ok'), '', null]]);
    native = false;
    try { await navigator.clipboard.writeText(p); } catch { return; }
  }
  const m = $('vm-msg'); m.textContent = t('vCopied'); m.classList.remove('hidden');
  clearTimeout(clipTimer);
  // El portapapeles se vacía a los 30 s para que la contraseña no se quede ahí.
  clipTimer = setTimeout(() => { if (!native) navigator.clipboard.writeText('').catch(() => {}); m.classList.add('hidden'); }, 30000);
}
function genPassword(len, sym) {
  const sets = ['abcdefghijkmnopqrstuvwxyz', 'ABCDEFGHJKLMNPQRSTUVWXYZ', '23456789'];
  if (sym) sets.push('!#$%&*+-=?@_~.:');
  const all = sets.join('');
  const rnd = (n) => { const a = new Uint32Array(1); const lim = Math.floor(0x100000000 / n) * n; do crypto.getRandomValues(a); while (a[0] >= lim); return a[0] % n; };
  for (;;) {
    let p = ''; for (let i = 0; i < len; i++) p += all[rnd(all.length)];
    if (sets.every(s => [...p].some(c => s.includes(c)))) return p;
  }
}
$('vc-go').onclick = async () => {
  const p = $('vc-pass').value, p2 = $('vc-pass2').value;
  if (p.length < 8) return vErr('vc-err', 'vaultShort');
  if (p !== p2) return vErr('vc-err', 'vMismatch');
  vErr('vc-err'); $('vc-go').disabled = true;
  try {
    const phrase = await invoke('vault_create', { password: p, hint: $('vc-hint').value.trim(), lang: LANG });
    $('vc-pass').value = $('vc-pass2').value = '';
    const ol = $('vp-words'); ol.textContent = '';
    for (const w of phrase.split(' ')) ol.append(el('li', null, w));
    $('vp-new').classList.add('hidden');
    $('vp-ok').checked = false; $('vp-go').disabled = true;
    vaultPhraseShown = true; vShow('v-phrase');
  } catch (e) { vErr('vc-err', e); }
  $('vc-go').disabled = false;
};
$('vp-ok').onchange = () => { $('vp-go').disabled = !$('vp-ok').checked; };
$('vp-go').onclick = () => { vaultPhraseShown = false; $('vp-words').textContent = ''; showVault(); retryCred(); };
async function doUnlock() {
  const p = $('vu-pass').value; if (!p) return;
  $('vu-go').disabled = true;
  try { await invoke('vault_unlock', { password: p }); $('vu-pass').value = ''; vErr('vu-err'); showVault(); retryCred(); }
  catch (e) { vErr('vu-err', e); $('vu-pass').select(); }
  $('vu-go').disabled = false;
}
$('vu-go').onclick = doUnlock;
$('vu-form').onsubmit = (e) => { e.preventDefault(); doUnlock(); };
$('vu-forgot').onclick = () => { vErr('vr-err'); vShow('v-recover'); };
$('vr-back').onclick = () => vShow('v-unlock');
$('vr-go').onclick = async () => {
  const p = $('vr-pass').value;
  if (p.length < 8) return vErr('vr-err', 'vaultShort');
  if (p !== $('vr-pass2').value) return vErr('vr-err', 'vMismatch');
  $('vr-go').disabled = true;
  try {
    // Al recuperar, la bóveda cambia de clave y da una frase NUEVA (la vieja deja de servir).
    const phrase = await invoke('vault_recover', { phrase: $('vr-phrase').value, password: p, hint: $('vr-hint').value.trim(), lang: LANG });
    $('vr-phrase').value = $('vr-pass').value = $('vr-pass2').value = ''; vErr('vr-err');
    const ol = $('vp-words'); ol.textContent = '';
    for (const w of phrase.split(' ')) ol.append(el('li', null, w));
    $('vp-new').classList.remove('hidden');
    $('vp-ok').checked = false; $('vp-go').disabled = true;
    vaultPhraseShown = true; vShow('v-phrase');
  } catch (e) { vErr('vr-err', e); }
  $('vr-go').disabled = false;
};
$('vm-lock').onclick = () => invoke('vault_lock').then(() => showVault());
let vTimer = null;
$('vm-search').oninput = () => { clearTimeout(vTimer); vTimer = setTimeout(loadVault, 200); };
$('vm-autolock').onchange = () => save({ vault_lock_min: Number($('vm-autolock').value) });
$('vg-len').oninput = () => { $('vg-len-val').textContent = $('vg-len').value; };
$('vg-go').onclick = () => { $('vg-out').value = genPassword(Number($('vg-len').value), $('vg-sym').checked); };
$('vg-copy').onclick = () => { if ($('vg-out').value) copyPass($('vg-out').value); };
$('btn-keys').onclick = () => (pageOpen === 'passwords' ? closePage() : openPage('passwords'));

/* "¿Guardar la contraseña?" al entrar o registrarse en una web */
let waitingCred = null;   // pregunta pendiente de desbloquear la bóveda
function retryCred() { if (waitingCred) { const c = waitingCred; waitingCred = null; answerCred(c, c.action || 'save'); } }
async function answerCred(c, action) {
  try {
    await invoke('cred_answer', { id: c.id, action });
    if (action === 'save') showAlert('cred', t('credSaved'), [[t('ok'), '', null]]);
  } catch (e) {
    if (String(e) === 'vaultLocked') { waitingCred = Object.assign(c, { action }); openPage('passwords'); }
    else showAlert('notice', errText(e), [[t('ok'), '', null]]);
  }
}
const credAlerts = new Map();   // una pregunta por web
listen('cred', (ev) => {
  const c = ev.payload;
  const old = credAlerts.get(c.host); if (old) { old.remove(); reportRect(); }
  const msg = c.update ? t('credUpdate', { user: c.user || '—', host: c.host })
    : c.user ? t('credSave', { user: c.user, host: c.host }) : t('credSaveNoUser', { host: c.host });
  credAlerts.set(c.host, showAlert('cred', msg, [
    [c.update ? t('vUpdate') : t('save'), '', () => answerCred(c, 'save')],
    [t('notNow'), 'no', () => answerCred(c, 'no')],
    [t('neverHere'), 'no', () => answerCred(c, 'never')],
  ]));
});
listen('vault', (ev) => {
  if (pageOpen === 'passwords') showVault(ev.payload);
  updateFill();
});

/* Botón de la llave en la barra: rellenar en esta web */
async function updateFill() {
  const a = activeTab();
  if (!a || !a.has_view) { $('btn-fill').classList.add('hidden'); return; }
  const r = await invoke('vault_matches').catch(() => null);
  $('btn-fill').classList.toggle('hidden', !r || !r.host);
  $('btn-fill').classList.toggle('on', !!(r && r.items.length));
}
let fillT = null, fillKey = '';
function updateFillSoon() { const a = activeTab(); const k = a ? a.id + a.url + a.loading : ''; if (k === fillKey) return; fillKey = k; clearTimeout(fillT); fillT = setTimeout(updateFill, 300); }
$('btn-fill').onclick = async () => {
  const r = await invoke('vault_matches');
  if (!r.vault.exists || !r.vault.unlocked) return openPage('passwords');
  const fill = (args) => invoke('vault_fill', args).then(res => { if (res === 'nofield' || res === 'unsafe') showAlert('notice', t(res === 'unsafe' ? 'vUnsafe' : 'vNoField'), [[t('ok'), '', null]]); });
  const btns = r.items.slice(0, 4).map(it => [it.user || it.host, '', () => fill({ id: it.id, generated: null })]);
  btns.push([t('vGenFill'), 'no', () => fill({ id: null, generated: genPassword(20, true) })]);
  btns.push([t('cancel'), 'no', null]);
  showAlert('cred', r.items.length ? t('vFillFor', { host: r.host }) : t('vNoMatch'), btns);
};

/* ---------- eventos ---------- */
$('btn-newtab').onclick = () => { closePage(); invoke('new_tab', { url: null, private: false }); };
$('btn-newtab-private').onclick = () => { closePage(); invoke('new_tab', { url: null, private: true }); };
$('btn-back').onclick = () => invoke('nav_action', { action: 'back' });
$('btn-fwd').onclick = () => invoke('nav_action', { action: 'forward' });
$('btn-reload').onclick = () => invoke('nav_action', { action: 'reload' });
$('btn-home').onclick = () => { closePage(); invoke('nav_action', { action: 'home' }); };
$('addr').onfocus = () => { editingAddr = true; setTimeout(() => $('addr').select(), 0); };
$('addr').onblur = () => { editingAddr = false; };
$('addr').addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  const a = activeTab();
  $('addr').value = a && (a.has_view || a.https_warn) ? a.url : '';
  $('addr').blur();
});
$('addr-form').onsubmit = (e) => { e.preventDefault(); sugClose(); const v = $('addr').value; if (!v.trim()) return; $('addr').blur(); closePage(); invoke('navigate', { id: null, input: v }).catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]])); };
$('search-form').onsubmit = (e) => { e.preventDefault(); const v = $('search').value; $('search').value = ''; invoke('navigate', { id: null, input: v }); };
$('btn-star').onclick = async () => {
  const a = activeTab(); if (!a || !a.has_view) return;
  if (S.bookmarks.some(b => b.url === a.url)) await invoke('remove_bookmark', { url: a.url });
  else await invoke('add_bookmark', { url: a.url, title: a.title || hostOf(a.url), folder: null });
  refresh();
};
$('btn-panel').onclick = () => {
  $('panel').classList.toggle('hidden'); reportRect(); refreshLogs();
  if (!$('panel').classList.contains('hidden')) refreshPrivacy();
};
// Al volver a la ventana, todo al día enseguida.
document.addEventListener('visibilitychange', () => {
  if (document.hidden) return;
  refresh();
  if (!$('panel').classList.contains('hidden')) refreshPrivacy();
});
$('shield').onclick = $('btn-panel').onclick;
$('ai-pill').onclick = $('btn-panel').onclick;
$('btn-settings').onclick = () => (pageOpen === 'settings' ? closePage() : openPage('settings'));
$('btn-history').onclick = () => (pageOpen === 'history' ? closePage() : openPage('history'));
$('page-close').onclick = closePage;
$('country').onchange = (e) => invoke('set_country', { code: e.target.value || null }).then(refresh).catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]]));
$('btn-newid').onclick = () => {
  const run = () => invoke('new_identity').then(refreshLogs, e => showAlert('notice', errText(e), [[t('ok'), '', null]]));
  // Cierra las pestañas Sombra: se pregunta antes (solo si hay alguna).
  if (!(S.tabs || []).some(x => x.private)) return run();
  showAlert('approval', t('newIdConfirm'), [[t('newId'), '', run], [t('cancel'), 'no', null]]);
};
$('btn-checkip').onclick = () => { closePage(); invoke('new_tab', { url: 'https://check.torproject.org/', private: true }); };
$('t-block').onchange = (e) => invoke('set_blocking', { enabled: e.target.checked }).then(refresh);
$('t-ai').onchange = (e) => invoke('set_control', { enabled: e.target.checked }).then(refresh).then(refreshLogs);
$('btn-cut').onclick = () => invoke('cut_ai').then(refresh).then(refreshLogs);
$('btn-clearlog').onclick = () => invoke('clear_logs').then(refreshLogs);
$('btn-quickclean').onclick = () => { openPage('settings'); setTimeout(() => $('cleaner').scrollIntoView({ behavior: 'smooth' }), 50); };

// Ajustes
$('s-lang').onchange = (e) => save({ language: e.target.value });
$('s-theme').onchange = (e) => save({ theme: e.target.value });
$('s-fs').oninput = (e) => { $('s-fs-val').textContent = e.target.value + 'px'; document.documentElement.style.setProperty('--fs', e.target.value + 'px'); };
$('s-fs').onchange = (e) => save({ font_size: Number(e.target.value) });
$('s-compact').onchange = (e) => save({ compact: e.target.checked });
$('s-bmbar').onchange = (e) => save({ show_bookmarks: e.target.checked });
$('s-cleanexit').onchange = (e) => save({ clean_on_exit: e.target.checked });
$('s-histsearch').onchange = (e) => save({ history_searches: e.target.checked });
$('s-restore').onchange = (e) => save({ restore_session: e.target.checked });
$('s-fpstrict').onchange = (e) => save({ fp_strict: e.target.checked });
$('s-httpsonly').onchange = (e) => save({ https_only: e.target.checked });
$('s-securedns').onchange = (e) => save({ secure_dns: e.target.checked });
$('s-block3p').onchange = (e) => save({ block_3p_cookies: e.target.checked });
$('s-defprivate').onchange = (e) => save({ default_private: e.target.checked });
$('cert-mgr').onclick = () => invoke('open_cert_manager').catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]]));
$('cert-afdl').onclick = () => { closePage(); invoke('new_tab', { url: 'https://firmaelectronica.gob.es/Home/Descargas.html', private: false }); };
$('hw-back').onclick = () => invoke('nav_action', { action: 'home' });
// Página de error: reintentar (y, según el motivo, apagar el DNS seguro o pedir circuitos nuevos).
function retryActive() { const a = activeTab(); if (a && a.url) invoke('navigate', { id: a.id, input: a.url }).catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]])); }
$('ne-retry').onclick = retryActive;
$('ne-fix').onclick = async () => {
  const fix = $('ne-fix').dataset.fix;
  if (fix === 'errDnsOff') await save({ secure_dns: false });
  if (fix === 'errNewId') await invoke('new_identity');
  retryActive();
};
$('hw-go').onclick = () => { const a = activeTab(); if (a) invoke('allow_http', { id: a.id }).catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]])); };
// Botones de la ventana: Sombra no lleva la barra del sistema, las pestañas van arriba del todo.
const FRAMELESS = true;
const IS_WIN = /Windows/.test(navigator.userAgent);
let maximized = false;
if (FRAMELESS) { $('winctl').classList.remove('hidden'); document.documentElement.classList.add('frameless'); }
if (IS_WIN) document.documentElement.classList.add('win');
const setMaximized = (on) => { maximized = !!on; document.documentElement.classList.toggle('maximized', maximized); };
listen('maximized', (ev) => setMaximized(ev.payload));
// Al arrancar se pregunta: el aviso pudo llegar antes de que la interfaz estuviera lista.
invoke('window_action', { action: 'state' }).then(setMaximized).catch(() => {});
// Sin barra del sistema, los bordes de la ventana (5 px) sirven para cambiar su tamaño.
const EDGE = 5;
const edgeDir = (e) => {
  if (maximized) return '';
  let d = e.clientY < EDGE ? 'North' : e.clientY >= innerHeight - EDGE ? 'South' : '';
  d += e.clientX < EDGE ? 'West' : e.clientX >= innerWidth - EDGE ? 'East' : '';
  return d;
};
const EDGE_CURSOR = { North: 'ns-resize', South: 'ns-resize', East: 'ew-resize', West: 'ew-resize', NorthEast: 'nesw-resize', SouthWest: 'nesw-resize', NorthWest: 'nwse-resize', SouthEast: 'nwse-resize' };
if (FRAMELESS) {
  document.addEventListener('mousemove', (e) => { document.documentElement.style.cursor = EDGE_CURSOR[edgeDir(e)] || ''; });
  document.addEventListener('mousedown', (e) => {
    const d = e.button === 0 && edgeDir(e);
    if (!d) return;
    e.preventDefault(); e.stopPropagation();
    invoke('window_action', { action: 'resize:' + d });
  }, true);
}
$('btn-min').onclick = () => invoke('window_action', { action: 'min' });
$('btn-max').onclick = () => invoke('window_action', { action: 'max' });
$('btn-close').onclick = () => invoke('window_action', { action: 'close' });
// La zona vacía de la barra de pestañas mueve la ventana; doble clic la maximiza.
const dragZone = (e) => e.button === 0 && !$('winctl').classList.contains('hidden') &&
  (e.target === $('tabbar') || e.target === $('tabs') || !!e.target.closest('.brand'));
if (IS_WIN) {
  // Windows: el movimiento empieza al arrastrar unos píxeles (si empezara al pulsar, el
  // sistema se queda el clic y el doble clic no llegaría).
  let press = null;
  $('tabbar').addEventListener('mousedown', (e) => { if (dragZone(e)) { e.preventDefault(); press = [e.screenX, e.screenY]; } });
  document.addEventListener('mousemove', (e) => {
    if (!press || !(e.buttons & 1)) { press = null; return; }
    if (Math.abs(e.screenX - press[0]) + Math.abs(e.screenY - press[1]) < 4) return;
    press = null;
    invoke('window_action', { action: 'drag' });
  });
  document.addEventListener('mouseup', () => { press = null; });
  $('tabbar').addEventListener('dblclick', (e) => { if (dragZone(e)) invoke('window_action', { action: 'max' }); });
} else {
  $('tabbar').addEventListener('mousedown', (e) => {
    if (!dragZone(e)) return;
    e.preventDefault();
    invoke('window_action', { action: e.detail === 2 ? 'max' : 'drag' });
  });
}
document.querySelectorAll('input[name=hmode]').forEach(r => { r.onchange = () => save({ history_mode: r.value }); });
document.querySelectorAll('input[name=seclvl]').forEach(r => { r.onchange = () => save({ security_level: Number(r.value) }); });
$('s-engine').onchange = (e) => {
  const custom = e.target.value === 'custom';
  $('s-engine-custom').classList.toggle('hidden', !custom);
  if (custom) $('s-engine-custom').focus(); else save({ search: e.target.value });
};
$('s-engine-custom').onchange = (e) => save({ search: e.target.value });
$('s-viewhist').onclick = () => openPage('history');
// Borrar cookies cierra tus sesiones en todas las webs del modo normal: se pregunta antes.
$('btn-clean').onclick = () => {
  const opts = {};
  document.querySelectorAll('[data-clean]').forEach(c => { opts[c.dataset.clean] = c.checked; });
  const run = async () => {
    const r = await invoke('clean', { opts }).catch(() => null);
    const none = opts.cache && !(r && r.done && r.done.includes('cache'));
    $('clean-msg').textContent = none ? t('cleanCacheNone') : t('cleanedMsg');
    $('clean-msg').classList.remove('hidden');
    setTimeout(() => $('clean-msg').classList.add('hidden'), none ? 6000 : 3000);
    refresh(); refreshLogs();
  };
  if (!opts.cache) return run();
  showAlert('approval', t('cleanCacheConfirm'), [[t('cleanNow'), '', run], [t('cancel'), 'no', null]]);
};

// Modo pruebas (Burp Suite). Escondido: aparece al pulsar 5 veces seguidas en la versión (lo
// explica la Ayuda). Nunca se guarda: al cerrar Sombra se apaga y se vuelve a esconder.
let burpShown = false, verClicks = 0, verTimer = null, burpBusy = false;
function renderBurp() {
  if (!S) return;
  $('burp-card').classList.toggle('hidden', !(burpShown || S.burp));
  if (burpBusy) return;
  $('burp-on').checked = !!S.burp;
  $('burp-addr').disabled = !!S.burp;
  if (S.burp) $('burp-addr').value = S.burp.addr;
  const m = $('burp-msg');
  m.className = 'priv' + (S.burp ? ' low' : '');
  m.textContent = S.burp ? t(S.burp.ca ? 'burpOnCa' : 'burpOnNoCa', { a: S.burp.addr }) : '';
}
$('app-ver').onclick = () => {
  clearTimeout(verTimer);
  verTimer = setTimeout(() => { verClicks = 0; }, 2000);
  if (++verClicks >= 5) { verClicks = 0; burpShown = true; renderBurp(); $('burp-card').scrollIntoView({ block: 'center' }); }
};
$('burp-on').onchange = async (e) => {
  burpBusy = true;
  const on = e.target.checked;
  try {
    await invoke('set_burp', { addr: on ? $('burp-addr').value : null });
  } catch (err) {
    $('burp-on').checked = false;
    $('burp-msg').className = 'priv low';
    $('burp-msg').textContent = String(err);
    burpBusy = false;
    return;
  }
  burpBusy = false;
  await refresh();
};

// Historial
let hTimer = null;
$('h-search').oninput = () => { clearTimeout(hTimer); hTimer = setTimeout(loadHistory, 200); };
$('h-clear').onclick = () => showAlert('approval', t('historyClearConfirm'), [
  [t('clearAllHistory'), '', () => invoke('clean', { opts: { history: true } }).then(loadHistory)],
  [t('cancel'), 'no', null],
]);

// Atajos. Los mismos llegan también desde dentro de las páginas (evento 'shortcut', ver
// tabs::shortcut en el motor), así que funcionan esté donde esté el foco.
function runShortcut(n) {
  const ids = S ? S.tabs.map(x => x.id) : [];
  const i = ids.indexOf(S && S.active);
  switch (n) {
    // Pestaña nueva: el cursor queda en la barra de direcciones, vacía, para escribir (como en
    // Chrome). Se vacía ya: mientras se escribe no se repinta, y se quedaría la de la pestaña anterior.
    case 'newtab': $('btn-newtab').click(); $('addr').value = ''; $('addr').focus(); break;
    case 'newtab-private': $('btn-newtab-private').click(); $('addr').value = ''; $('addr').focus(); break;
    case 'reopen': invoke('reopen_tab', {}).catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]])); break;
    case 'close': if (S && S.active) invoke('close_tab', { id: S.active }); break;
    case 'addr': $('addr').focus(); break;
    case 'reload': invoke('nav_action', { action: 'reload' }); break;
    case 'history': openPage('history'); break;
    case 'home': $('btn-home').click(); break;
    case 'clean': $('btn-quickclean').click(); break;
    case 'help': openHelp(); break;
    case 'next-tab': case 'prev-tab':
      if (ids.length > 1) invoke('activate_tab', { id: ids[(i + (n === 'next-tab' ? 1 : ids.length - 1)) % ids.length] });
      break;
  }
}
function keyShortcut(e) {
  const k = e.key.toLowerCase(), c = e.ctrlKey, s = e.shiftKey, a = e.altKey;
  if (c && !s && !a && k === 't') return 'newtab';
  if (c && s && !a && k === 't') return 'reopen';
  if (c && s && !a && k === 'n') return 'newtab-private';
  if (c && !s && !a && (k === 'w' || k === 'f4')) return 'close';
  if ((c && !s && !a && k === 'l') || (a && !c && !s && k === 'd') || (k === 'f6' && !c && !a)) return 'addr';
  if ((k === 'f5' && !c && !a) || (c && !s && !a && k === 'r')) return 'reload';
  if (c && !s && !a && k === 'h') return 'history';
  if (a && !c && e.key === 'Home') return 'home';
  if (c && !a && k === 'tab') return s ? 'prev-tab' : 'next-tab';
  if (c && s && (k === 'delete' || k === 'supr')) return 'clean';
  return null;
}
window.addEventListener('keydown', (e) => {
  const n = keyShortcut(e);
  if (n) { e.preventDefault(); runShortcut(n); return; }
  if (e.key === 'Escape' && pageOpen) closePage();
});
listen('shortcut', (ev) => runShortcut(ev.payload));

/* ---------- descargas: cuánto queda y en qué carpeta ---------- */
const DL_ICONS = {
  file: '<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  x: '<path d="M6 6l12 12M18 6L6 18"/>',
};
function fmtBytes(n) {
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return new Intl.NumberFormat(LANG, { maximumFractionDigits: i < 2 ? 0 : 1 }).format(n) + ' ' + u[i];
}
function fmtLeft(s) {
  if (s < 60) return t('dlLeftS', { n: s });
  if (s < 3600) return t('dlLeftM', { n: Math.ceil(s / 60) });
  return t('dlLeftH', { n: new Intl.NumberFormat(LANG, { maximumFractionDigits: 1 }).format(s / 3600) });
}
function dlButton(icon, title, fn) {
  const b = el('button', 'icon small');
  b.title = title;
  b.innerHTML = '<svg viewBox="0 0 24 24">' + DL_ICONS[icon] + '</svg>';
  b.onclick = fn;
  return b;
}
function renderDownloads(list) {
  const box = $('downloads');
  box.textContent = '';
  box.classList.toggle('hidden', !list.length);
  for (const d of list.slice().reverse()) {
    const row = el('div', 'dl ' + d.state);
    row.innerHTML = '<svg viewBox="0 0 24 24">' + DL_ICONS.file + '</svg>';
    const info = el('div', 'info'), top = el('div', 'top');
    let st;
    if (d.state === 'progress') {
      st = d.total ? t('dlOf', { a: fmtBytes(d.received), b: fmtBytes(d.total) }) : fmtBytes(d.received);
      if (d.eta != null) st += ' · ' + fmtLeft(d.eta);
      st += ' · ' + d.folder;
    } else if (d.state === 'done') st = t('dlDone', { f: d.folder }) + ' · ' + fmtBytes(d.received);
    else st = t(d.state === 'cancelled' ? 'dlCancelled' : 'dlFailed');
    const nm = el('span', 'nm', d.name || '…');
    if (d.private) nm.prepend(el('span', 'h-sombra', 'Sombra'));
    top.append(nm, el('span', 'st', st));
    top.title = d.folder ? d.folder + (d.name ? (d.folder.includes('\\') ? '\\' : '/') + d.name : '') : '';
    info.append(top);
    if (d.state === 'progress') {
      const bar = el('div', 'bar' + (d.total ? '' : ' unknown')), fill = el('div');
      if (d.total) fill.style.width = Math.min(100, d.received / d.total * 100).toFixed(1) + '%';
      bar.append(fill); info.append(bar);
    }
    row.append(info);
    if (d.state !== 'failed' && d.state !== 'cancelled') row.append(dlButton('folder', t('dlShow'), () => invoke('download_show', { id: d.id }).catch(err => showAlert('notice', errText(err), [[t('ok'), '', null]]))));
    if (d.state === 'progress') row.append(dlButton('x', t('dlCancel'), () => invoke('download_cancel', { id: d.id })));
    else row.append(dlButton('x', t('dlDismiss'), () => invoke('download_dismiss', { id: d.id })));
    box.append(row);
  }
}
listen('downloads', (ev) => renderDownloads(ev.payload || []));
invoke('downloads_list').then(renderDownloads).catch(() => {});
// Pantalla completa de una página: detrás solo negro (si quedan bordes, no se ve la interfaz).
listen('fullscreen', (ev) => { document.documentElement.classList.toggle('fs', !!ev.payload); if (!ev.payload) $('fs-note').classList.add('hidden'); });
let fsNoteT = null;
listen('fs-note', (ev) => {
  const n = $('fs-note'); n.textContent = t('fsNote', { host: ev.payload || '' }); n.classList.remove('hidden');
  clearTimeout(fsNoteT); fsNoteT = setTimeout(() => n.classList.add('hidden'), 4000);
});

listen('tabs', (ev) => { if (!S) return; S.tabs = ev.payload.list; S.active = ev.payload.active; renderTabs(); updateFillSoon(); });
listen('log', () => { if (!$('panel').classList.contains('hidden')) refreshLogs(); });
listen('approval', (ev) => {
  const { id, kind, message } = ev.payload;
  const params = { ...(ev.payload.params || {}) };
  if (kind === 'perm') params.what = t('perm_' + params.perm);
  const msg = has('ap_' + kind) ? t('ap_' + kind, params) : message;
  const a = showAlert('approval', msg, [
    [t('allow'), '', () => invoke('resolve_approval', { id, allow: true })],
    [t('deny'), 'no', () => invoke('resolve_approval', { id, allow: false })],
  ]);
  approvalEls.set(id, a);
});
// Una IA ha llegado a un campo de contraseña: la escribes tú aquí y Sombra la pone en la web
// (la IA no la ve). El nombre de la web lo pone Sombra, no la IA.
listen('pw-ask', (ev) => {
  const { id, client, host } = ev.payload;
  const inp = el('input', 'pw-ask');
  inp.type = 'password'; inp.autocomplete = 'off'; inp.spellcheck = false;
  inp.setAttribute('aria-label', host);
  const go = () => { const p = inp.value; inp.value = ''; invoke('resolve_password', { id, pass: p || null }); };
  const a = showAlert('approval', t('ap_pwAsk', { client, host }), [
    [t('pwAskGo'), '', go],
    [t('cancel'), 'no', () => { inp.value = ''; invoke('resolve_password', { id, pass: null }); }],
  ]);
  a.insertBefore(inp, a.querySelector('button'));
  inp.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); a.querySelector('button').click(); } };
  // No se quita el cursor a quien ya está escribiendo en Sombra (otra casilla, la barra).
  const ae = document.activeElement;
  if (!(ae && /^(INPUT|TEXTAREA|SELECT)$/.test(ae.tagName))) inp.focus();
  approvalEls.set(id, a);
});
listen('approval-closed', (ev) => { const a = approvalEls.get(ev.payload); if (a) { a.remove(); approvalEls.delete(ev.payload); reportRect(); } });
listen('captcha', (ev) => showAlert('captcha', t('captcha', { h: ev.payload }), [[t('ok'), '', null]]));
listen('intruder', (ev) => showAlert('intruder', t('intruder', { m: logText(ev.payload) }), [[t('ok'), '', null]]));
listen('notice', (ev) => {
  const p = ev.payload;
  // Ventana bloqueada: el aviso dice a qué web iba (solo el nombre, sin el resto de la dirección).
  const popupHost = p && p.code === 'popupBlocked' ? (() => { try { return new URL(p.url).hostname; } catch { return ''; } })() : '';
  const msg = typeof p === 'string' ? p : (p.code === 'popupBlocked' ? t('notice_popupBlocked', { h: popupHost }) : has('notice_' + p.code) ? t('notice_' + p.code) : p.message);
  // Certificado o AutoFirma en modo Sombra: se ofrece abrir la misma web en una pestaña normal.
  if (p && p.code === 'popupBlocked' && /^https?:/.test(p.url || '')) return popupBlocked(p, msg, popupHost);
  // El mismo aviso ya a la vista: no se repite.
  if ([...$('alerts').querySelectorAll('.alert.notice .msg')].some(m => m.textContent === msg)) return;
  // Salir de Tor nunca es lo propuesto: «Aceptar» es el botón principal y se abre solo la
  // portada de la web (Sombra ya quita el resto de la dirección).
  const btns = [[t('ok'), 'primary', null]];
  // Un .onion que una web normal quiso abrir: solo si tú lo pides, y en una pestaña Sombra.
  // Ventana bloqueada: «Abrir» la abre en una pestaña del mismo modo que la que la pidió.
  if (p && p.code === 'onionFromWeb' && /^https?:/.test(p.url || '')) btns.push([t('openSombra'), '', () => invoke('new_tab', { url: p.url, private: true })]);
  else if (p && /^https?:/.test(p.url || '')) btns.push([t('openNormal'), '', () => invoke('new_tab', { url: p.url, private: false })]);
  showAlert('notice', msg, btns);
});
listen('ai-activity', () => refresh());
// Ventanas bloqueadas: un solo aviso, que cuenta cuántas lleva y ofrece abrir la última. Se
// quita solo al cambiar de pestaña o de web (ya no se refiere a lo que tienes delante).
function clearPopupNote() { if (popupNote) { popupNote.el.remove(); popupNote = null; reportRect(); } }
function popupBlocked(p, msg, host) {
  const at = activeTab();
  const open = () => invoke('new_tab', { url: popupNote ? popupNote.url : p.url, private: !!p.private });
  if (popupNote && popupNote.el.isConnected) {
    popupNote.n++; popupNote.url = p.url;
    popupNote.el.querySelector('.msg').textContent = t('notice_popupBlockedN', { n: popupNote.n, h: host });
    return;
  }
  const el = showAlert('notice', msg, [[t('ok'), 'primary', () => { popupNote = null; }], [t('openPopup'), '', () => { open(); popupNote = null; }]]);
  popupNote = { el, n: 1, url: p.url, tab: at && at.id, host: at ? hostOf(at.url) : '' };
}

/* ---------- arranque ---------- */
(async () => {
  await refresh();
  if (!S.tabs.length) await invoke('new_tab', { url: null });
  reportRect();
  $('search').focus();
  // Con Sombra minimizada no se pregunta nada; el panel de privacidad mira la página (un
  // script dentro de ella) solo mientras está abierto.
  setInterval(() => { if (!document.hidden) refresh(); }, 1000);
  setInterval(() => { if (!document.hidden && !$('panel').classList.contains('hidden')) refreshPrivacy(); }, 3000);
})();
