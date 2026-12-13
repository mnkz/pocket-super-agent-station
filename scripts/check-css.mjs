/* global console, process */
// Vérifie que chaque feuille CSS de src/ a ses accolades équilibrées :
// une accolade perdue à une fusion casse en silence tous les styles qui suivent.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const files = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
  e.isDirectory() ? files(join(dir, e.name)) : e.name.endsWith(".css") ? [join(dir, e.name)] : []);
let bad = 0;
for (const f of files("src")) {
  const s = readFileSync(f, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const diff = (s.match(/{/g) ?? []).length - (s.match(/}/g) ?? []).length;
  if (diff !== 0) { console.error(`${f} : accolades déséquilibrées (${diff > 0 ? "+" : ""}${diff})`); bad++; }
}
process.exit(bad ? 1 : 0);
