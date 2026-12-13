// Castcrafter Launcher – Oberfläche
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const appWindow = window.__TAURI__.window.getCurrentWindow();

const $ = (id) => document.getElementById(id);
const q = (sel, root = document) => root.querySelector(sel);
const qa = (sel, root = document) => [...root.querySelectorAll(sel)];

const state = {
  account: null,
  settings: null,
  pack: null,
  busy: false,
  running: false,
  view: 'home',
  modFilter: '',
  loginUrl: '',
};

// ------------------------------------------------------------------ Hilfen

function el(tag, props = {}, ...children) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === 'class') e.className = v;
    else if (k === 'text') e.textContent = v;
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (v === true) e.setAttribute(k, '');
    else if (v !== false && v != null) e.setAttribute(k, v);
  }
  for (const c of children) if (c != null) e.append(c);
  return e;
}

function toast(msg, kind = '') {
  const t = el('div', { class: `toast ${kind}`, text: String(msg) });
  $('toasts').append(t);
  setTimeout(() => t.remove(), kind === 'err' ? 9000 : 4000);
}

const msg = (e) => (typeof e === 'string' ? e : e?.message || String(e));

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    toast(msg(e), 'err');
    throw e;
  }
}

function formatSize(n) {
  if (!n) return '';
  if (n > 1048576) return (n / 1048576).toFixed(1) + ' MB';
  return Math.max(1, Math.round(n / 1024)) + ' KB';
}

function setProgress(label, current = 0, total = 0) {
  const wrap = q('.progress');
  const bar = $('progress-bar');
  wrap.classList.add('on');
  $('progress-label').textContent = label || ' ';
  if (total > 0) {
    wrap.classList.remove('indeterminate');
    bar.style.width = Math.min(100, (current / total) * 100) + '%';
  } else {
    wrap.classList.add('indeterminate');
    bar.style.width = '';
  }
}

function clearProgress(text = '') {
  const wrap = q('.progress');
  wrap.classList.remove('on', 'indeterminate');
  $('progress-bar').style.width = '0%';
  $('progress-label').textContent = text || ' ';
}

// ------------------------------------------------------------------ Navigation

function showView(name) {
  state.view = name;
  qa('.view').forEach((v) => v.classList.toggle('active', v.id === `view-${name}`));
  qa('.nav-btn').forEach((b) => b.classList.toggle('active', b.dataset.view === name));
  if (name === 'mods') loadMods();
  if (name === 'resourcepacks') loadResourcePacks();
  if (name === 'datapacks') loadWorlds();
  if (name === 'settings') renderSettings();
}
qa('.nav-btn').forEach((b) => b.addEventListener('click', () => showView(b.dataset.view)));

$('win-min').onclick = () => appWindow.minimize();
$('win-max').onclick = () => appWindow.toggleMaximize();
$('win-close').onclick = () => appWindow.close();

// ------------------------------------------------------------------ Konto

function renderAccount() {
  const a = state.account;
  $('account-name').textContent = a ? a.username : 'Nicht angemeldet';
  const av = $('account-avatar');
  av.textContent = '';
  if (a) {
    const img = el('img', { src: `https://mc-heads.net/avatar/${a.uuid}/64`, alt: '' });
    img.onerror = () => {
      av.textContent = a.username.slice(0, 1).toUpperCase();
    };
    av.append(img);
  } else {
    av.textContent = '?';
  }
  $('settings-account').textContent = a ? `Angemeldet als ${a.username}` : 'Nicht angemeldet';
  $('btn-login').classList.toggle('hidden', !!a);
  $('btn-logout').classList.toggle('hidden', !a);
  renderPlay();
}

function renderPlay() {
  const b = $('play-btn');
  if (state.running) {
    b.textContent = 'BEENDEN';
    b.disabled = false;
    b.classList.add('running');
    return;
  }
  b.classList.remove('running');
  if (state.busy) {
    b.textContent = 'BITTE WARTEN…';
    b.disabled = true;
  } else if (!state.account) {
    b.textContent = 'ANMELDEN';
    b.disabled = false;
  } else {
    b.textContent = 'SPIELEN';
    b.disabled = false;
  }
}

function openLogin() {
  $('login-code-wrap').classList.add('hidden');
  $('login-error').classList.add('hidden');
  $('login-start').disabled = false;
  $('modal-login').classList.remove('hidden');
}

async function startLogin() {
  $('login-start').disabled = true;
  $('login-error').classList.add('hidden');
  $('login-hint').textContent = 'Warte auf Anmeldung im Browser…';
  try {
    state.account = await invoke('login');
    $('modal-login').classList.add('hidden');
    $('login-hint').textContent = 'Melde dich mit dem Konto an, das Minecraft: Java Edition besitzt.';
    renderAccount();
    toast(`Angemeldet als ${state.account.username}`, 'ok');
  } catch (e) {
    const err = $('login-error');
    err.textContent = msg(e);
    err.classList.remove('hidden');
    $('login-hint').textContent = 'Anmeldung fehlgeschlagen.';
    $('login-start').disabled = false;
  }
}

$('account-chip').onclick = () => (state.account ? showView('settings') : openLogin());
$('btn-login').onclick = openLogin;
$('login-start').onclick = startLogin;
$('login-cancel').onclick = () => $('modal-login').classList.add('hidden');
$('login-copy').onclick = () => {
  navigator.clipboard?.writeText($('login-code').textContent).then(() => toast('Code kopiert', 'ok'));
};
$('login-open').onclick = () => {
  if (state.loginUrl) window.open(state.loginUrl, '_blank');
};
$('btn-logout').onclick = async () => {
  await call('logout');
  state.account = null;
  renderAccount();
};

// ------------------------------------------------------------------ Start / Modpack

function renderPack() {
  const p = state.pack;
  if (!p) return;
  $('home-title').textContent = p.name;
  $('brand-name').textContent = p.name.split(' ')[0];
  const parts = [`Minecraft ${p.minecraft}`, p.fabric_loader ? `Fabric ${p.fabric_loader}` : 'Fabric', `Version ${p.version}`];
  if (p.offline) parts.push('Offline-Modus');
  $('home-meta').textContent = parts.join('  ·  ');

  const hasLog = !!p.changelog;
  $('changelog-btn').classList.toggle('hidden', !hasLog);
  let seen = '';
  try {
    seen = localStorage.getItem('changelog_seen') || '';
  } catch {}
  $('changelog-badge').classList.toggle('hidden', seen === p.version);

  const s = $('server-card');
  if (p.server) {
    s.classList.remove('hidden');
    $('server-name').textContent = p.server.name;
    $('server-detail').textContent = p.server.address;
  } else {
    s.classList.add('hidden');
  }
}

async function loadPack() {
  try {
    state.pack = await invoke('pack_info');
    renderPack();
    refreshServer();
  } catch (e) {
    $('home-meta').textContent = 'Modpack-Informationen konnten nicht geladen werden.';
    toast(msg(e), 'err');
  }
}

async function refreshServer() {
  if (!state.pack?.server) return;
  try {
    const r = await invoke('server_status');
    if (!r) return;
    const dot = $('server-dot');
    dot.className = 'dot ' + (r.status.online ? 'on' : 'off');
    $('server-detail').textContent = r.status.online
      ? `${r.status.players_online}/${r.status.players_max} Spieler · ${r.status.latency_ms} ms`
      : `${r.address} · offline`;
  } catch {}
}

$('changelog-btn').onclick = () => {
  const p = state.pack;
  $('changelog-title').textContent = `Version ${p.version}`;
  $('changelog-text').textContent = p.changelog;
  $('modal-changelog').classList.remove('hidden');
  try {
    localStorage.setItem('changelog_seen', p.version);
  } catch {}
  $('changelog-badge').classList.add('hidden');
};
$('changelog-close').onclick = () => $('modal-changelog').classList.add('hidden');

$('play-btn').onclick = async () => {
  if (state.running) {
    await call('stop_game');
    return;
  }
  if (!state.account) {
    openLogin();
    return;
  }
  state.busy = true;
  renderPlay();
  setProgress('Wird vorbereitet…');
  try {
    await invoke('play');
    state.running = true;
    clearProgress('Minecraft läuft.');
  } catch (e) {
    clearProgress();
    toast(msg(e), 'err');
  } finally {
    state.busy = false;
    renderPlay();
  }
};

listen('progress', (ev) => {
  const { label, current, total } = ev.payload;
  setProgress(label, current, total);
});
listen('login_code', (ev) => {
  state.loginUrl = ev.payload.url;
  $('login-code').textContent = ev.payload.code;
  $('login-code-wrap').classList.remove('hidden');
});
listen('game_exit', (ev) => {
  state.running = false;
  clearProgress();
  renderPlay();
  const code = ev.payload.code;
  if (code && code !== 0) {
    toast(`Minecraft wurde mit Fehlercode ${code} beendet. Unter Einstellungen > Logs findest du Details.`, 'err');
  }
  loadPack();
});

// ------------------------------------------------------------------ Listen-Helfer

function toggleSwitch(checked, onChange, disabled = false) {
  const input = el('input', { type: 'checkbox', disabled });
  input.checked = checked;
  input.addEventListener('change', () => onChange(input.checked, input));
  return el('label', { class: 'switch' }, input, el('span'));
}

function iconBox(src, fallback) {
  const box = el('div', { class: 'icon' });
  if (src) box.append(el('img', { src, alt: '', loading: 'lazy' }));
  else box.textContent = (fallback || '?').slice(0, 1).toUpperCase();
  return box;
}

function emptyBox(text) {
  return el('div', { class: 'empty', text });
}

// ------------------------------------------------------------------ Mods

async function loadMods() {
  const list = $('mods-list');
  let mods;
  try {
    mods = await invoke('list_mods');
  } catch (e) {
    toast(msg(e), 'err');
    return;
  }
  const f = state.modFilter.toLowerCase();
  const shown = mods.filter((m) => !f || m.name.toLowerCase().includes(f) || m.id.toLowerCase().includes(f));
  const active = mods.filter((m) => m.enabled).length;
  $('mods-count').textContent = `${mods.length} Mods · ${active} aktiv`;
  list.textContent = '';
  if (!shown.length) {
    list.append(emptyBox(mods.length ? 'Keine Treffer.' : 'Noch keine Mods. Starte zuerst das Modpack oder füge Mods hinzu.'));
    return;
  }
  for (const m of shown) {
    const title = el('div', { class: 'title' }, document.createTextNode(m.name));
    if (m.locked) title.append(el('span', { class: 'tag lock', text: 'Pflicht' }));
    else if (m.from_pack) title.append(el('span', { class: 'tag pack', text: 'Modpack' }));

    const subText = [m.version, m.description].filter(Boolean).join(' · ') || m.file;
    const item = el(
      'div',
      { class: 'item' + (m.enabled ? '' : ' off') },
      iconBox(m.icon, m.name),
      el('div', { class: 'info' }, title, el('div', { class: 'sub', text: subText, title: m.file })),
    );
    if (!m.from_pack) {
      item.append(
        el('button', {
          class: 'icon-btn',
          title: 'Entfernen',
          text: '🗑',
          onclick: async () => {
            if (!confirm(`„${m.name}“ wirklich entfernen?`)) return;
            await call('remove_mod', { file: m.file }).then(loadMods).catch(() => {});
          },
        }),
      );
    }
    item.append(
      toggleSwitch(
        m.enabled,
        async (on, input) => {
          try {
            await invoke('set_mod_enabled', { file: m.file, enabled: on });
            loadMods();
          } catch (e) {
            input.checked = !on;
            toast(msg(e), 'err');
          }
        },
        m.locked,
      ),
    );
    list.append(item);
  }
}

$('mods-filter').addEventListener('input', (e) => {
  state.modFilter = e.target.value;
  loadMods();
});
$('mods-add-file').onclick = async () => {
  try {
    const added = await invoke('add_mods_from_disk');
    if (added.length) toast(`${added.length} Mod(s) hinzugefügt`, 'ok');
    loadMods();
  } catch (e) {
    toast(msg(e), 'err');
  }
};

// Modrinth
function openModrinth() {
  $('modal-modrinth').classList.remove('hidden');
  $('mr-query').focus();
}
async function searchModrinth() {
  const box = $('mr-results');
  box.textContent = '';
  box.append(emptyBox('Suche…'));
  try {
    const hits = await invoke('modrinth_search', { query: $('mr-query').value.trim() });
    box.textContent = '';
    if (!hits.length) {
      box.append(emptyBox('Keine Mods gefunden.'));
      return;
    }
    for (const h of hits) {
      const btn = el('button', { class: 'btn small primary', text: 'Installieren' });
      btn.onclick = async () => {
        btn.disabled = true;
        btn.textContent = 'Lädt…';
        try {
          const done = await invoke('modrinth_install', { projectId: h.project_id });
          btn.textContent = done.length ? 'Installiert' : 'Schon vorhanden';
          if (done.length) toast(`${h.title} installiert`, 'ok');
          loadMods();
        } catch (e) {
          btn.disabled = false;
          btn.textContent = 'Installieren';
          toast(msg(e), 'err');
        }
      };
      box.append(
        el(
          'div',
          { class: 'item' },
          iconBox(h.icon_url, h.title),
          el(
            'div',
            { class: 'info' },
            el('div', { class: 'title', text: h.title }),
            el('div', { class: 'sub', text: `${h.author} · ${h.description}` }),
          ),
          btn,
        ),
      );
    }
  } catch (e) {
    box.textContent = '';
    toast(msg(e), 'err');
  }
}
$('mods-add-modrinth').onclick = openModrinth;
$('mr-close').onclick = () => $('modal-modrinth').classList.add('hidden');
$('mr-search').onclick = searchModrinth;
$('mr-query').addEventListener('keydown', (e) => e.key === 'Enter' && searchModrinth());

// ------------------------------------------------------------------ Resource Packs

function packRow(p, { onToggle, onRemove }) {
  const title = el('div', { class: 'title' }, document.createTextNode(p.name));
  if (p.from_pack) title.append(el('span', { class: 'tag pack', text: 'Modpack' }));
  const item = el(
    'div',
    { class: 'item' + (p.enabled ? '' : ' off') },
    iconBox(null, p.name),
    el('div', { class: 'info' }, title, el('div', { class: 'sub', text: (p.is_dir ? 'Ordner' : 'ZIP') + (p.size ? ' · ' + formatSize(p.size) : '') })),
  );
  if (!p.from_pack) {
    item.append(
      el('button', {
        class: 'icon-btn',
        title: 'Entfernen',
        text: '🗑',
        onclick: () => {
          if (confirm(`„${p.name}“ wirklich entfernen?`)) onRemove();
        },
      }),
    );
  }
  item.append(
    toggleSwitch(p.enabled, async (on, input) => {
      try {
        await onToggle(on);
      } catch (e) {
        input.checked = !on;
        toast(msg(e), 'err');
      }
    }),
  );
  return item;
}

async function loadResourcePacks() {
  const list = $('rp-list');
  let packs;
  try {
    packs = await invoke('list_resourcepacks');
  } catch (e) {
    toast(msg(e), 'err');
    return;
  }
  $('rp-count').textContent = `${packs.length} Resource Packs · ${packs.filter((p) => p.enabled).length} aktiv`;
  list.textContent = '';
  if (!packs.length) {
    list.append(emptyBox('Noch keine Resource Packs. Füge eine ZIP-Datei hinzu.'));
    return;
  }
  for (const p of packs) {
    list.append(
      packRow(p, {
        onToggle: async (on) => {
          await invoke('set_resourcepack_enabled', { name: p.name, enabled: on });
          loadResourcePacks();
        },
        onRemove: () => call('remove_resourcepack', { name: p.name }).then(loadResourcePacks).catch(() => {}),
      }),
    );
  }
}
$('rp-add').onclick = async () => {
  try {
    const added = await invoke('add_resourcepacks_from_disk');
    if (added.length) toast(`${added.length} Resource Pack(s) hinzugefügt`, 'ok');
    loadResourcePacks();
  } catch (e) {
    toast(msg(e), 'err');
  }
};

// ------------------------------------------------------------------ Data Packs

async function loadWorlds() {
  const sel = $('dp-world');
  const previous = sel.value;
  let worlds;
  try {
    worlds = await invoke('list_worlds');
  } catch (e) {
    toast(msg(e), 'err');
    return;
  }
  sel.textContent = '';
  for (const w of worlds) sel.append(el('option', { value: w, text: w }));
  if (worlds.includes(previous)) sel.value = previous;
  $('dp-add').disabled = !worlds.length;
  loadDataPacks();
}

async function loadDataPacks() {
  const list = $('dp-list');
  const world = $('dp-world').value;
  list.textContent = '';
  if (!world) {
    list.append(emptyBox('Noch keine Welten. Erstelle zuerst eine Welt in Minecraft.'));
    return;
  }
  let packs;
  try {
    packs = await invoke('list_datapacks', { world });
  } catch (e) {
    toast(msg(e), 'err');
    return;
  }
  if (!packs.length) {
    list.append(emptyBox('Diese Welt hat keine Data Packs.'));
    return;
  }
  for (const p of packs) {
    list.append(
      packRow(p, {
        onToggle: async (on) => {
          await invoke('set_datapack_enabled', { world, name: p.name, enabled: on });
          loadDataPacks();
        },
        onRemove: () => call('remove_datapack', { world, name: p.name }).then(loadDataPacks).catch(() => {}),
      }),
    );
  }
}
$('dp-world').addEventListener('change', loadDataPacks);
$('dp-add').onclick = async () => {
  const world = $('dp-world').value;
  if (!world) return;
  try {
    const added = await invoke('add_datapacks_from_disk', { world });
    if (added.length) toast(`${added.length} Data Pack(s) hinzugefügt`, 'ok');
    loadDataPacks();
  } catch (e) {
    toast(msg(e), 'err');
  }
};

// ------------------------------------------------------------------ Einstellungen

function renderSettings() {
  const s = state.settings;
  if (!s) return;
  $('set-ram').value = s.ram_mb;
  $('ram-label').textContent = (s.ram_mb / 1024).toFixed(s.ram_mb % 1024 ? 1 : 0) + ' GB';
  $('set-java').value = s.java_path;
  $('set-jvm').value = s.jvm_args;
  $('set-width').value = s.width || '';
  $('set-height').value = s.height || '';
  $('set-fullscreen').checked = s.fullscreen;
  $('set-hide').checked = s.hide_on_launch;
  $('set-autoupdate').checked = s.auto_update_pack;
}

let saveTimer;
function collectSettings() {
  return {
    ram_mb: parseInt($('set-ram').value, 10),
    java_path: $('set-java').value.trim(),
    jvm_args: $('set-jvm').value.trim(),
    fullscreen: $('set-fullscreen').checked,
    width: parseInt($('set-width').value, 10) || 0,
    height: parseInt($('set-height').value, 10) || 0,
    hide_on_launch: $('set-hide').checked,
    auto_update_pack: $('set-autoupdate').checked,
  };
}
function queueSave() {
  const s = collectSettings();
  state.settings = s;
  $('ram-label').textContent = (s.ram_mb / 1024).toFixed(s.ram_mb % 1024 ? 1 : 0) + ' GB';
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => invoke('save_settings', { settings: s }).catch((e) => toast(msg(e), 'err')), 400);
}
['set-ram', 'set-java', 'set-jvm', 'set-width', 'set-height', 'set-fullscreen', 'set-hide', 'set-autoupdate'].forEach((id) => {
  $(id).addEventListener('input', queueSave);
  $(id).addEventListener('change', queueSave);
});

qa('[data-open]').forEach((b) => (b.onclick = () => call('open_folder', { which: b.dataset.open }).catch(() => {})));

$('btn-repair').onclick = async () => {
  if (!confirm('Alle Spieldateien werden geprüft und fehlende oder beschädigte neu geladen. Fortfahren?')) return;
  state.busy = true;
  renderPlay();
  showView('home');
  setProgress('Dateien werden repariert…');
  try {
    await invoke('repair');
    toast('Reparatur abgeschlossen', 'ok');
  } catch (e) {
    toast(msg(e), 'err');
  } finally {
    state.busy = false;
    clearProgress();
    renderPlay();
    loadPack();
  }
};

async function showLog(which) {
  try {
    $('logs-text').textContent = await invoke('read_log', { which });
  } catch (e) {
    $('logs-text').textContent = msg(e);
  }
  const box = $('logs-text');
  box.scrollTop = box.scrollHeight;
}
$('btn-logs').onclick = () => {
  $('modal-logs').classList.remove('hidden');
  showLog('game');
};
$('logs-game').onclick = () => showLog('game');
$('logs-latest').onclick = () => showLog('latest');
$('logs-close').onclick = () => $('modal-logs').classList.add('hidden');
$('logs-copy').onclick = () => navigator.clipboard?.writeText($('logs-text').textContent).then(() => toast('Log kopiert', 'ok'));

// ------------------------------------------------------------------ Launcher-Update

let updateAvailable = null;
async function checkLauncherUpdate(silent = true) {
  try {
    updateAvailable = await invoke('check_launcher_update');
  } catch (e) {
    if (!silent) toast('Update-Prüfung fehlgeschlagen: ' + msg(e), 'err');
    return;
  }
  if (updateAvailable) {
    $('update-text').textContent = `Neue Launcher-Version ${updateAvailable} verfügbar.`;
    $('update-banner').classList.remove('hidden');
  } else if (!silent) {
    toast('Der Launcher ist aktuell.', 'ok');
  }
}
$('btn-check-update').onclick = () => checkLauncherUpdate(false);
$('update-install').onclick = async () => {
  $('update-install').disabled = true;
  $('update-text').textContent = 'Update wird geladen…';
  try {
    await invoke('install_launcher_update');
  } catch (e) {
    $('update-install').disabled = false;
    toast(msg(e), 'err');
  }
};
listen('launcher_update', (ev) => {
  const { downloaded, total } = ev.payload;
  if (total) $('update-text').textContent = `Update wird geladen… ${Math.round((downloaded / total) * 100)} %`;
});

// ------------------------------------------------------------------ Start

(async function init() {
  document.addEventListener('contextmenu', (e) => {
    if (!['INPUT', 'TEXTAREA'].includes(e.target.tagName)) e.preventDefault();
  });

  let boot;
  try {
    boot = await invoke('bootstrap');
  } catch (e) {
    toast(msg(e), 'err');
    return;
  }
  state.account = boot.account;
  state.settings = boot.settings;
  state.running = boot.game_running;
  $('about').textContent = `Launcher ${boot.launcher_version}`;
  if (boot.client_id_missing) {
    toast('In src-tauri/launcher.json fehlt noch die Azure-Client-ID. Ohne sie ist kein Login möglich.', 'err');
  }
  renderAccount();

  await checkLauncherUpdate(true);
  await loadPack();

  // Modpack automatisch aktualisieren, wenn eine neue Version da ist
  if (state.settings.auto_update_pack && state.pack?.update_available && !state.pack.offline && !state.running) {
    state.busy = true;
    renderPlay();
    setProgress('Modpack wird aktualisiert…');
    try {
      state.pack = await invoke('sync_pack');
      renderPack();
      toast(`Modpack auf Version ${state.pack.version} aktualisiert`, 'ok');
    } catch (e) {
      toast(msg(e), 'err');
    } finally {
      state.busy = false;
      clearProgress();
      renderPlay();
    }
  }
  setInterval(refreshServer, 60000);
})();
