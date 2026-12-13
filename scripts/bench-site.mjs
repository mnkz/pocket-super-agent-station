#!/usr/bin/env node
// Génère le site statique du banc (M12, idée 85) : site/index.html, autonome
// (CSS en ligne, polices système, aucun script ni requête réseau).
//
// Source : un export Markdown du banc (par défaut docs/BENCH.md ; le bouton
// d'export du banc produit le même format de tableaux).
// Usage : node scripts/bench-site.mjs [source.md] [dossier-de-sortie]
//
// Données agrégées seulement : le script refuse de publier un texte qui
// contient un chemin local (lecteur Windows, /Users, /home) ou un bloc de code
// (aucun contenu de conversation).
import { readFileSync, writeFileSync, mkdirSync, copyFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import process from "node:process";
import { Console } from "node:console";

const console = new Console(process.stdout, process.stderr);

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const src = resolve(process.argv[2] ?? `${root}/docs/BENCH.md`);
const outDir = resolve(process.argv[3] ?? `${root}/site`);
const REPO = "https://github.com/mnkz/pocket-super-agent-station";

// Les passages entre `<!-- site:skip-start -->` et `<!-- site:skip-end -->`
// (explications et schémas Mermaid) ne vont pas sur la page : ils restent
// dans docs/BENCH.md, lu sur GitHub.
const md = readFileSync(src, "utf8")
  .replace(/\r\n/g, "\n")
  .replace(/<!-- site:skip-start -->[\s\S]*?<!-- site:skip-end -->\n?/g, "");

const LOCAL_PATH = /[A-Za-z]:[\\/]|\/Users\/|\/home\/|\\Users\\/;
if (LOCAL_PATH.test(md)) throw new Error("Chemin local détecté dans la source : publication refusée.");
if (md.includes("```")) throw new Error("Bloc de code détecté dans la source : publication refusée.");

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const inline = (s) =>
  esc(s)
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\[([^\]]+)\]\((https?:[^)]+)\)/g, '<a href="$2">$1</a>');

const cells = (line) => line.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());

const lines = md.split("\n");
let title = "Banc de mesure";
let titled = false;
const body = [];
for (let i = 0; i < lines.length; i++) {
  const l = lines[i];
  if (l.trim() === "") continue;
  let m;
  if ((m = /^# (.+)/.exec(l))) {
    if (titled) body.push(`<h2>${inline(m[1])}</h2>`);
    else title = m[1];
    titled = true;
  }
  else if ((m = /^## (.+)/.exec(l))) body.push(`<h2>${inline(m[1])}</h2>`);
  else if ((m = /^#{3,4} (.+)/.exec(l))) body.push(`<h3>${inline(m[1])}</h3>`);
  else if (/^\|/.test(l) && /^\|?\s*:?-{2,}/.test(lines[i + 1] ?? "")) {
    const head = cells(l);
    const align = cells(lines[i + 1]).map((c) => (c.endsWith(":") ? "r" : "l"));
    i += 2;
    const rows = [];
    while (i < lines.length && /^\|/.test(lines[i])) rows.push(cells(lines[i++]));
    i--;
    const td = (tag, c, k) => `<${tag} class="${align[k] ?? "l"}">${inline(c)}</${tag}>`;
    body.push(
      `<div class="tw"><table><thead><tr>${head.map((c, k) => td("th", c, k)).join("")}</tr></thead><tbody>${rows
        .map((r) => `<tr>${r.map((c, k) => td("td", c, k)).join("")}</tr>`)
        .join("")}</tbody></table></div>`,
    );
  } else if (/^- /.test(l)) {
    const items = [];
    while (i < lines.length && /^- /.test(lines[i])) items.push(`<li>${inline(lines[i++].slice(2))}</li>`);
    i--;
    body.push(`<ul>${items.join("")}</ul>`);
  } else body.push(`<p>${inline(l)}</p>`);
}

const html = `<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8">
<link rel="icon" href="logo.svg" type="image/svg+xml">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(title)} · Pocket Super Agent Station</title>
<style>
:root{--bg:#07050d;--panel:#100b1a;--border:rgba(190,150,255,.16);--text:#f4ebe0;--dim:#b3a6c4;--accent:#ffb000;--mag:#ff2e88;--vio:#7b2ff7}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:15px/1.6 "Segoe UI Variable Text","Segoe UI",system-ui,sans-serif}
.hero{position:relative;overflow:hidden;height:260px;border-bottom:1px solid var(--border);background:radial-gradient(ellipse 60% 90% at 78% 100%,rgba(255,46,136,.30),transparent 70%),radial-gradient(ellipse 40% 60% at 0% 0%,rgba(123,47,247,.22),transparent 70%),#07050d}
.hero::after{content:"";position:absolute;inset:0;background:repeating-linear-gradient(0deg,rgba(255,255,255,.03) 0 1px,transparent 1px 4px);pointer-events:none}
.sun{position:absolute;right:max(6%,24px);bottom:70px;width:210px;height:105px;border-radius:210px 210px 0 0;background:linear-gradient(180deg,#ffc233 0%,#ff3d8f 62%,#9b3bff 100%);-webkit-mask:repeating-linear-gradient(180deg,#000 0 62%,transparent 62% 100%);mask:linear-gradient(180deg,#000 0,#000 52%,transparent 52%,transparent 56%,#000 56%,#000 66%,transparent 66%,transparent 72%,#000 72%,#000 82%,transparent 82%,transparent 90%,#000 90%)}
.hz{position:absolute;left:0;right:0;bottom:70px;height:2px;background:linear-gradient(90deg,transparent,var(--mag) 60%,var(--accent))}
.grid{position:absolute;left:-20%;right:-20%;bottom:0;height:70px;background-image:linear-gradient(rgba(164,75,255,.6) 1px,transparent 1px),linear-gradient(90deg,rgba(164,75,255,.6) 1px,transparent 1px);background-size:48px 14px;transform-origin:50% 0;opacity:.55;-webkit-mask-image:linear-gradient(to bottom,#000,transparent);mask-image:linear-gradient(to bottom,#000,transparent)}
.brand{position:relative;z-index:1;max-width:960px;margin:0 auto;padding:44px 20px 0;display:flex;align-items:center;gap:20px}
.brand img{width:76px;height:76px;filter:drop-shadow(0 0 24px rgba(255,46,136,.35))}
.kicker{color:var(--accent);font:600 12px Consolas,"Cascadia Mono",monospace;letter-spacing:.3em;text-transform:uppercase;margin:0 0 6px}
.brand h1{font:600 30px/1.1 Bahnschrift,"Segoe UI",sans-serif;letter-spacing:.05em;text-transform:uppercase;margin:0}
main{max-width:960px;margin:0 auto;padding:36px 20px 64px}
h2{font:600 17px Bahnschrift,"Segoe UI",sans-serif;letter-spacing:.04em;margin:32px 0 10px;padding-top:8px;border-top:1px solid var(--border)}
h3{font:600 15px Bahnschrift,"Segoe UI",sans-serif;margin:22px 0 6px;color:var(--text)}
h2::before{content:"";display:inline-block;width:8px;height:8px;margin-right:10px;background:linear-gradient(135deg,var(--accent),var(--mag));border-radius:2px}
.doc-title{font:600 24px Bahnschrift,"Segoe UI",sans-serif;margin:0 0 8px}
p,li{color:var(--dim)}
strong{color:var(--text)}
a{color:var(--accent)}
code{font:13px Consolas,"Cascadia Mono",monospace;background:var(--panel);padding:1px 5px;border-radius:4px;color:var(--text);border:1px solid var(--border)}
.tw{overflow-x:auto;border:1px solid var(--border);border-radius:8px;margin:12px 0;background:var(--panel)}
table{border-collapse:collapse;width:100%;font-size:14px}
th,td{padding:8px 12px;border-bottom:1px solid var(--border);white-space:nowrap}
tr:last-child td{border-bottom:0}
th{background:#171025;color:var(--text);font-weight:600}
.r{text-align:right;font-variant-numeric:tabular-nums}
footer{margin-top:40px;color:var(--dim);font-size:13px}
</style>
</head>
<body>
<header class="hero"><div class="sun"></div><div class="hz"></div><div class="grid"></div>
<div class="brand"><img src="logo.svg" alt=""><div><p class="kicker">Pocket Super Agent Station</p><h1>Banc de mesure</h1></div></div></header>
<main>
<h1 class="doc-title">${esc(title)}</h1>
${body.join("\n")}
<footer>Données agrégées, sans chemin local ni contenu de conversation. Généré depuis <code>${esc(src.endsWith("BENCH.md") ? "docs/BENCH.md" : "un export du banc")}</code> (méthode et schémas : <a href="${REPO}/blob/main/docs/BENCH.md">docs/BENCH.md</a>).<a href="${REPO}">Code source (MIT)</a>. <a href="${REPO}/blob/main/docs/reports/2026-12-fr.md">Rapport de décembre 2026</a>.</footer>
</main>
</body>
</html>
`;

mkdirSync(outDir, { recursive: true });
writeFileSync(`${outDir}/index.html`, html, "utf8");
copyFileSync(`${root}/docs/media/logo.svg`, `${outDir}/logo.svg`);
console.log(`Site écrit : ${outDir}/index.html (${html.length} octets)`);
