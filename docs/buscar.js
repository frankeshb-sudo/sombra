// Buscador de la ayuda: filtra las preguntas (sin tildes ni mayúsculas) y abre las que encajan.
// Cada palabra buscada tiene que ser el comienzo de alguna palabra de la respuesta
// ("contra" encuentra "contraseñas"; "tor" no encuentra "historial").
(() => {
  const norm = (s) => s.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
  const words = (s) => norm(s).split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const input = document.getElementById('buscar');
  const status = document.getElementById('estado');
  const items = [...document.querySelectorAll('details')];
  const heads = [...document.querySelectorAll('h2')];
  const texts = items.map((d) => words(d.textContent));
  const run = () => {
    const q = words(input.value);
    const match = texts.map((t) => q.every((w) => t.some((x) => x.startsWith(w))));
    const shown = match.filter(Boolean).length;
    // Con pocas respuestas, se abren solas; con muchas, solo se ven las preguntas.
    const open = q.join('').length > 2 && shown <= 3;
    items.forEach((d, i) => { d.hidden = !match[i]; d.open = match[i] && open; });
    // Un título sin preguntas visibles debajo, también se oculta.
    heads.forEach((h) => {
      let n = h.nextElementSibling, any = false;
      while (n && n.tagName !== 'H2' && n.tagName !== 'FOOTER') { if (n.tagName === 'DETAILS' && !n.hidden) any = true; n = n.nextElementSibling; }
      h.hidden = !any;
    });
    document.getElementById('nada').style.display = shown ? 'none' : 'block';
    // Para lectores de pantalla: cuántas preguntas quedan.
    status.textContent = q.length ? status.dataset.n.replace('{n}', shown) : '';
  };
  input.addEventListener('input', run);
  // ?q=texto en la dirección: busca al abrir (Sombra puede enlazar a una duda concreta).
  const q = new URLSearchParams(location.search).get('q');
  if (q) { input.value = q; run(); }
})();
