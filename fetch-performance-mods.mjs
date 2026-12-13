#!/usr/bin/env node
// Lädt Performance-Mods (Fabric) von Modrinth in pack/mods, passend zur Minecraft-Version
// aus pack/pack.config.json. Fehlende Abhängigkeiten werden mitgeladen.
//
// Aufruf: node tools/fetch-performance-mods.mjs pack

import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const packDir = resolve(process.argv[2] ?? 'pack');
const cfg = JSON.parse(readFileSync(join(packDir, 'pack.config.json'), 'utf8'));
const mc = cfg.minecraft;
const modsDir = join(packDir, 'mods');
mkdirSync(modsDir, { recursive: true });

// Modrinth-Slugs. Auf schwachen PCs bringen vor allem Sodium, Lithium, FerriteCore,
// ModernFix, EntityCulling und ImmediatelyFast viel.
const SLUGS = [
  'fabric-api',
  'sodium',
  'sodium-extra',
  'reeses-sodium-options',
  'lithium',
  'ferrite-core',
  'modernfix',
  'entityculling',
  'immediatelyfast',
  'krypton',
  'dynamic-fps',
  'moreculling',
  'noisium',
];

const API = 'https://api.modrinth.com/v2';
const headers = { 'User-Agent': 'castcrafter-launcher/pack-tools' };

async function get(path, params = {}) {
  const url = new URL(API + path);
  for (const [k, v] of Object.entries(params)) url.searchParams.set(k, v);
  const res = await fetch(url, { headers });
  if (!res.ok) throw new Error(`${res.status} ${url}`);
  return res.json();
}

const seen = new Set();
const done = [];
const skipped = [];

async function install(idOrSlug, required = false) {
  if (seen.has(idOrSlug)) return;
  seen.add(idOrSlug);
  let versions;
  try {
    versions = await get(`/project/${idOrSlug}/version`, {
      loaders: JSON.stringify(['fabric']),
      game_versions: JSON.stringify([mc]),
    });
  } catch (e) {
    skipped.push(`${idOrSlug} (${e.message})`);
    return;
  }
  const version = versions.find((v) => v.version_type === 'release') ?? versions[0];
  if (!version) {
    skipped.push(`${idOrSlug} (keine Fabric-Version für ${mc})`);
    return;
  }
  const file = version.files.find((f) => f.primary) ?? version.files[0];
  const target = join(modsDir, file.filename);
  if (!existsSync(target)) {
    const res = await fetch(file.url, { headers });
    if (!res.ok) {
      skipped.push(`${idOrSlug} (Download ${res.status})`);
      return;
    }
    const data = Buffer.from(await res.arrayBuffer());
    const sha512 = createHash('sha512').update(data).digest('hex');
    if (file.hashes?.sha512 && sha512 !== file.hashes.sha512) {
      skipped.push(`${idOrSlug} (Prüfsumme falsch)`);
      return;
    }
    writeFileSync(target, data);
  }
  done.push(file.filename);
  for (const dep of version.dependencies ?? []) {
    if (dep.dependency_type === 'required' && dep.project_id) await install(dep.project_id, true);
  }
}

for (const slug of SLUGS) await install(slug);

console.log(`\nMinecraft ${mc}: ${done.length} Mods in ${modsDir}`);
for (const f of done) console.log('  + ' + f);
if (skipped.length) {
  console.log('\nÜbersprungen:');
  for (const s of skipped) console.log('  - ' + s);
}
