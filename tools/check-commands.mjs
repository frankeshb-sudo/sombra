// Comprueba que cada orden que usa la interfaz (invoke('...') en ui/app.js) está dada de alta
// en src-tauri/build.rs y permitida en src-tauri/capabilities/ui.json. Si falta, la app da
// «Command ... not allowed by ACL» y el botón no hace nada. Uso: node tools/check-commands.mjs
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = process.argv[2] || join(dirname(fileURLToPath(import.meta.url)), '..');
const read = p => readFileSync(join(root, p), 'utf8');
const used = new Set([...read('ui/app.js').matchAll(/invoke\(\s*['"]([a-z_]+)['"]/g)].map(m => m[1]));
const list = read('src-tauri/build.rs').match(/COMMANDS[^=]*= &\[([\s\S]*?)\];/);
const declared = new Set([...(list ? list[1] : '').matchAll(/"([a-z_]+)"/g)].map(m => m[1]));
const allowed = new Set(JSON.parse(read('src-tauri/capabilities/ui.json')).permissions.filter(p => typeof p === 'string' && p.startsWith('allow-')).map(p => p.slice(6).replace(/-/g, '_')));
let bad = 0;
for (const c of [...used].sort()) {
  if (!declared.has(c)) { bad++; console.log(`falta en build.rs: ${c}`); }
  if (!allowed.has(c)) { bad++; console.log(`falta en capabilities/ui.json: allow-${c.replace(/_/g, '-')}`); }
}
if (bad) { console.log(`${bad} problemas`); process.exit(1); }
console.log(`${used.size} órdenes de la interfaz, todas con permiso. Todo correcto.`);
