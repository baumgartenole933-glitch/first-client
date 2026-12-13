#!/usr/bin/env node
// Erzeugt pack/manifest.json aus dem Inhalt des pack-Ordners.
//
// Aufruf:   node tools/make-manifest.mjs pack          (Manifest erzeugen)
//           node tools/make-manifest.mjs pack --bump   (Patch-Version in pack.config.json erhöhen)
//
// Alles im pack-Ordner (außer pack.config.json und manifest.json) wird Teil des Modpacks,
// z. B. pack/mods/*.jar, pack/config/*, pack/resourcepacks/*.zip

import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join, relative, resolve, sep } from 'node:path';

const args = process.argv.slice(2);
const bump = args.includes('--bump');
const packDir = resolve(args.find((a) => !a.startsWith('--')) ?? 'pack');
const configPath = join(packDir, 'pack.config.json');

let cfg;
try {
  cfg = JSON.parse(readFileSync(configPath, 'utf8'));
} catch (e) {
  console.error(`Konnte ${configPath} nicht lesen: ${e.message}`);
  process.exit(1);
}

for (const key of ['name', 'version', 'minecraft', 'base_url']) {
  if (!cfg[key]) {
    console.error(`pack.config.json: Feld "${key}" fehlt.`);
    process.exit(1);
  }
}

if (bump) {
  const parts = String(cfg.version).split('.').map((n) => parseInt(n, 10) || 0);
  while (parts.length < 3) parts.push(0);
  parts[2] += 1;
  cfg.version = parts.join('.');
  writeFileSync(configPath, JSON.stringify(cfg, null, 2) + '\n');
  console.log(`Version erhöht auf ${cfg.version}`);
}

const SKIP = new Set(['pack.config.json', 'manifest.json']);

function walk(dir) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith('.')) continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walk(full));
    else if (entry.isFile()) out.push(full);
  }
  return out;
}

const baseUrl = cfg.base_url.endsWith('/') ? cfg.base_url : cfg.base_url + '/';
const locked = new Set(cfg.locked ?? []);
const keepLocal = new Set(cfg.keep_local ?? []);

// Mods, die nicht ins Pack sollen (Teil des Dateinamens, Groß-/Kleinschreibung egal)
const blocked = (cfg.blocked ?? []).map((b) => String(b).toLowerCase());

const files = [];
for (const full of walk(packDir).sort()) {
  const rel = relative(packDir, full).split(sep).join('/');
  if (SKIP.has(rel)) continue;
  if (rel.startsWith('mods/') && blocked.some((b) => rel.toLowerCase().includes(b))) {
    console.warn(`Übersprungen (gesperrt): ${rel}`);
    continue;
  }
  const data = readFileSync(full);
  files.push({
    path: rel,
    url: baseUrl + rel.split('/').map(encodeURIComponent).join('/'),
    sha256: createHash('sha256').update(data).digest('hex'),
    size: statSync(full).size,
    locked: locked.has(rel),
    keep_local: keepLocal.has(rel),
  });
}

// Warnung, falls eine als Pflicht markierte Datei nicht existiert
for (const l of locked) {
  if (!files.some((f) => f.path === l)) {
    console.warn(`Warnung: "${l}" steht unter "locked", existiert aber nicht im pack-Ordner.`);
  }
}

const manifest = {
  name: cfg.name,
  version: cfg.version,
  changelog: cfg.changelog ?? '',
  minecraft: cfg.minecraft,
  fabric_loader: cfg.fabric_loader || null,
  server: cfg.server?.address ? { name: cfg.server.name ?? cfg.name, address: cfg.server.address } : null,
  files,
};

const target = join(packDir, 'manifest.json');
writeFileSync(target, JSON.stringify(manifest, null, 2) + '\n');
console.log(`${files.length} Dateien -> ${target} (Version ${manifest.version})`);
