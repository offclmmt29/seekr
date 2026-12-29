// Seekr window. The list is virtual: only the rows that are visible are asked for.
const T = window.__TAURI__;
const call = (cmd, args) => T.core.invoke(cmd, args);
const $ = (s) => document.querySelector(s);
const ROW = 30;

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => '&#' + c.charCodeAt(0) + ';');
const kb = (b) => (b < 0 ? '' : Math.ceil(b / 1024).toLocaleString() + ' KB');
const when = (ms) => (ms ? new Date(ms).toLocaleString([], { year: 'numeric', month: '2-digit', day: '2-digit', hour: 'numeric', minute: '2-digit' }) : '');
const bytes = (b) => (b >= 1e12 ? (b / 1e12).toFixed(1) + ' TB' : b >= 1e9 ? Math.round(b / 1e9) + ' GB' : b ? Math.round(b / 1e6) + ' MB' : '');
const mb = (n) => (n / 1048576).toFixed(1);

const st = {
  total: 0, sortKey: 'name', sortDir: 1, ctx: null, screen: 'main', mn: null,
  // selection: row numbers in the result list; `all` means every row
  sels: [], all: false, foc: null, anc: null, kb: false, ren: null,
  del: null, props: null,
  flt: { cat: 'all', size: 'any', date: 'any' },
  settings: { auto_include: true, bookmarks: [], hotkey_enabled: true, hotkey: 'Ctrl+Alt+S', excluded: [] },
  drives: [], bmSel: 0, error: '', info: '', dismissed: {}, rev: 0,
  upd: { state: 'idle', current: '' },
  hkrec: false, hkwarn: '', showStatus: true, showPreview: false, pvKey: '',
};
let rowsAt = { start: 0, count: 0, rows: [] };
let busy = false, again = false, drawing = false;

// ---------- selection ----------
const isSel = (i) => st.all || st.sels.includes(i);
const selCount = () => (st.all ? st.total : st.sels.length);
const selRows = () => (st.all ? Array.from({ length: st.total }, (_, i) => i) : [...st.sels].sort((a, b) => a - b));
const selOne = (i) => { st.all = false; st.sels = [i]; st.foc = i; st.anc = i; };
const selToggle = (i) => { st.all = false; st.sels = st.sels.includes(i) ? st.sels.filter((x) => x !== i) : [...st.sels, i]; st.foc = i; st.anc = i; };
function selRange(i) {
  const a = st.anc == null ? (st.foc == null ? i : st.foc) : st.anc, lo = Math.min(a, i), hi = Math.max(a, i);
  st.all = false;
  st.sels = Array.from({ length: hi - lo + 1 }, (_, k) => lo + k);
  st.foc = i;
}
const selClear = () => { st.all = false; st.sels = []; st.foc = null; st.anc = null; };
const rowAt = (i) => (i == null ? null : rowsAt.rows[i - rowsAt.start]);

// ---------- results ----------
function filterArgs() {
  const f = { cat: st.flt.cat };
  if (st.flt.size === 's') f.max_size = 1048575;
  else if (st.flt.size === 'm') { f.min_size = 1048576; f.max_size = 104857600; }
  else if (st.flt.size === 'l') f.min_size = 104857601;
  const now = new Date();
  if (st.flt.date === 'today') f.min_mtime = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  else if (st.flt.date === 'week') f.min_mtime = now.getTime() - 7 * 864e5;
  else if (st.flt.date === 'month') f.min_mtime = new Date(now.getFullYear(), now.getMonth(), 1).getTime();
  return f;
}

function mark(text) {
  if ($('#tre').classList.contains('on')) return esc(text);
  const words = $('#q').value.split(/\s+/)
    .map((w) => w.replace(/^!/, ''))
    .filter((w) => w && !w.includes(':') && !w.includes('|'))
    .map((w) => w.replace(/[*?]/g, ''))
    .filter(Boolean)
    .map((w) => esc(w).replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  return words.length ? esc(text).replace(new RegExp('(' + words.join('|') + ')', 'gi'), '<mark>$1</mark>') : esc(text);
}
// "report.pdf" -> base "report", ext ".pdf". Folders and names like ".gitignore" have no extension.
function splitName(r) {
  const dot = r.name.lastIndexOf('.');
  if (r.is_dir || dot <= 0 || dot === r.name.length - 1) return [r.name, ''];
  return [r.name.slice(0, dot), r.name.slice(dot)];
}
const extOf = (r) => (r.is_dir ? 'fol' : splitName(r)[1].slice(1, 5).toLowerCase());
const typeOf = (r) => (r.is_dir ? 'Folder' : splitName(r)[1].toLowerCase());
const chip = (r) => `<span class="chip ${r.fs.toLowerCase() === 'exfat' ? 'exfat' : ''}"><i></i>${esc(r.drive)} <em>${esc(r.fs)}</em></span>`;

async function runSearch() {
  if (busy) { again = true; return; }
  busy = true;
  try {
    do {
      again = false;
      const before = st.total;
      try {
        st.total = await call('search', {
          q: $('#q').value, case: $('#tcase').classList.contains('on'), path: $('#tpath').classList.contains('on'),
          regex: $('#tre').classList.contains('on'), sort: st.sortKey, desc: st.sortDir < 0, filter: filterArgs(),
        });
        st.error = '';
      } catch (e) { st.error = String(e); }
      if (st.total !== before) selClear();
      $('#sp').style.height = st.total * ROW + 'px';
      await drawRows(true);
    } while (again);
  } finally { busy = false; }
  drawStatus();
}

async function drawRows(force) {
  const box = $('#list');
  const start = Math.max(0, Math.floor(box.scrollTop / ROW) - 8);
  const count = Math.ceil(box.clientHeight / ROW) + 16;
  if (!force && rowsAt.start === start && rowsAt.count === count) return;
  const rows = st.total ? await call('rows', { start, count }) : [];
  rowsAt = { start, count, rows };
  const el = $('#rows');
  el.style.top = start * ROW + 'px';
  drawing = true;
  if (!st.total) {
    const q = $('#q').value;
    el.innerHTML = `<div class="empty"><b>${q ? 'No results for "' + esc(q) + '"' : 'No results'}</b>${q ? 'Check the spelling or the filters. All connected drives were searched.' : 'Connect a drive or wait for indexing to start.'}</div>`;
  } else {
    el.innerHTML = rows.map((r, k) => {
      const i = start + k, ext = extOf(r), [base, raw] = splitName(r), sel = isSel(i);
      const name = st.ren === i
        ? `<span class="ic ${ext}">${ext === 'fol' ? '' : esc(ext)}</span><input class="ren" value="${esc(base)}" aria-label="New name"><span class="rext">${esc(raw)}</span>`
        : `<span class="ic ${ext}">${ext === 'fol' ? '' : esc(ext)}</span><span>${mark(base)}</span>`;
      return `<div class="row${sel ? ' sel' : ''}${st.foc === i ? ' foc' : ''}" data-i="${i}" aria-selected="${sel}"><div class="nm">${name}</div><div class="ty">${esc(typeOf(r))}</div><div class="pa">${esc(r.path)}</div><div>${chip(r)}</div><div class="num sz">${kb(r.size)}</div><div class="dt">${when(r.mtime)}</div></div>`;
    }).join('');
  }
  $('#list').classList.toggle('kb', st.kb);
  $('#cols').querySelectorAll('[data-sort]').forEach((e) => {
    e.firstChild.nodeValue = e.firstChild.nodeValue.replace(/ [▲▼]$/, '') + (e.dataset.sort === st.sortKey ? (st.sortDir > 0 ? ' ▲' : ' ▼') : '');
  });
  document.querySelectorAll('[data-cat]').forEach((b) => b.classList.toggle('on', b.dataset.cat === st.flt.cat));
  document.querySelectorAll('[data-flt]').forEach((s) => { s.value = st.flt[s.dataset.flt]; });
  if (st.ren != null) { const inp = el.querySelector('.ren'); if (inp) { inp.focus(); inp.select(); } }
  drawing = false;
}

function drawStatus() {
  const used = st.drives.filter((d) => d.state !== 'off');
  const on = used.filter((d) => d.connected);
  const lost = used.filter((d) => !d.connected);
  const scanning = on.find((d) => d.state === 'indexing');
  let live;
  if (scanning) {
    const part = scanning.percent != null ? ` · ${scanning.percent}% <span class="prog"><b style="width:${scanning.percent}%"></b></span>` : '';
    live = `<span class="live warn">Scanning ${esc(scanning.current || scanning.id)} · ${scanning.files.toLocaleString()} files${part} · results appear as the scan goes</span>`;
  } else if (lost.length) {
    live = `<span class="live warn">${on.length} drives indexed · ${lost.map((d) => esc(d.id)).join(', ')} disconnected</span>`;
  } else {
    const n = (k) => on.filter((d) => d.fs.toLowerCase() === k).length;
    const other = on.length - n('ntfs') - n('exfat');
    live = `<span class="live">Index live · ${on.length} drives (${n('ntfs')} NTFS, ${n('exfat')} exFAT${other ? ', ' + other + ' other' : ''})</span>`;
  }
  const n = selCount(), one = !st.all && n === 1 ? rowAt(st.sels[0]) : null;
  let picked = '';
  if (one) picked = `<span>1 selected: ${esc(one.path + '\\' + one.name)}</span>`;
  else if (n > 1) {
    const rs = st.all ? [] : st.sels.map(rowAt);
    const size = rs.length && rs.every(Boolean) ? ' · ' + (kb(rs.reduce((a, r) => a + Math.max(0, r.size), 0)) || '0 KB') : '';
    picked = `<span>${n.toLocaleString()} selected${size}</span>`;
  }
  $('#stat').innerHTML = `<span>${st.total.toLocaleString()} objects</span>${picked}<span class="sp"></span>${live}`;
  $('#stat').style.display = st.showStatus ? '' : 'none';
  const err = $('#err');
  err.hidden = !st.error;
  err.textContent = st.error;
  err.style.color = st.error && st.error === st.info ? '#aab0c0' : '';
  const gone = lost.find((d) => d.state === 'disconnected' && !st.dismissed[d.key]);
  $('#note').innerHTML = gone
    ? `<div class="toast">${esc(gone.id)} (${esc(gone.label || 'drive')}) was unplugged. Its results were removed and come back when it is reconnected.<button data-dismiss="${esc(gone.key)}">Dismiss</button></div>`
    : '';
  drawPreview(one || rowAt(st.foc));
}

function flash(msg) {
  st.error = msg; st.info = msg; drawStatus();
  setTimeout(() => { if (st.error === msg) { st.error = ''; drawStatus(); } }, 3500);
}

async function poll() {
  const sig = (ds) => JSON.stringify(ds.map((d) => [d.key, d.state, d.percent, d.current]));
  const before = sig(st.drives), beforeRev = st.rev;
  try { st.drives = await call('statuses'); } catch (e) { return; }
  st.rev = st.drives.reduce((n, d) => n + d.rev, 0);
  for (const d of st.drives) if (d.connected) delete st.dismissed[d.key];
  const scanning = st.drives.some((d) => d.state === 'indexing');
  // files changed on disk (the live watcher) or the scan moved on: show the new results
  if (scanning || before !== sig(st.drives) || st.rev !== beforeRev) {
    if (st.screen === 'main' && st.ren == null) await runSearch();
    if (st.screen === 'options') drawOverlay();
  }
  drawStatus();
}

// ---------- preview pane ----------
function drawPreview(r) {
  const p = $('#pv');
  p.hidden = !st.showPreview;
  if (!st.showPreview) return;
  const key = selCount() > 1 ? 'many' + selCount() : r ? [r.name, r.path, r.size, r.mtime].join('|') : 'none';
  if (key === st.pvKey) return;
  st.pvKey = key;
  if (selCount() > 1) { p.innerHTML = `<div class="none">${selCount().toLocaleString()} items selected</div>`; return; }
  if (!r) { p.innerHTML = '<div class="none">Select a result to see its details.</div>'; return; }
  const ext = extOf(r);
  p.innerHTML = `<span class="ic big ${ext}">${ext === 'fol' ? '' : esc(ext)}</span><h3>${esc(r.name)}</h3><dl><dt>Location</dt><dd>${esc(r.path)}</dd><dt>Type</dt><dd>${r.is_dir ? 'Folder' : esc(typeOf(r) || 'File')}</dd><dt>Size</dt><dd>${r.is_dir ? '—' : kb(r.size)}</dd><dt>Date modified</dt><dd>${esc(when(r.mtime))}</dd><dt>Drive</dt><dd>${esc(r.drive)} · ${esc(r.fs)}</dd></dl>`;
}

// ---------- menu bar ----------
const MENUS = {
  File: [['New Search Window', 'new'], ['Close Window', 'close'], ['-'], ['Exit', 'exit']],
  View: [['Status Bar', 'v:status'], ['Preview Pane', 'v:preview']],
  Settings: [['Options…', 'options'], ['Check for Updates…', 'update']],
};
const checked = (id) => id === 'v:status' ? st.showStatus : id === 'v:preview' ? st.showPreview : id.startsWith('t:') ? $(id.slice(2)).classList.contains('on') : false;
const saved = () => st.settings.bookmarks;

function drawMenu() {
  const d = $('#dd');
  document.querySelectorAll('[data-mn]').forEach((b) => b.classList.toggle('open', b.dataset.mn === st.mn));
  if (!st.mn) { d.hidden = true; return; }
  const b = document.querySelector(`[data-mn="${st.mn}"]`).getBoundingClientRect();
  d.hidden = false;
  d.style.left = b.left + 'px';
  d.style.top = b.bottom + 2 + 'px';
  if (st.mn === 'Bookmarks') {
    const q = $('#q').value, has = saved().some((x) => x.query === q), list = saved();
    d.style.minWidth = '270px';
    d.innerHTML = `<div data-mi="savesearch" class="${q && !has ? '' : 'dis'}">${has ? 'This search is saved ✓' : 'Save this search'}</div><hr>`
      + (list.length ? list.map((x, i) => `<div class="bi" data-run="${i}">${esc(x.name)}<small>${esc(x.query)}</small><span class="x" data-bmdel="${i}" title="Remove">&#10005;</span></div>`).join('') : '<div class="dis">No saved searches</div>')
      + '<hr><div data-mi="bookmarks">Organize Bookmarks…</div>';
    return;
  }
  d.style.minWidth = '200px';
  d.innerHTML = MENUS[st.mn].map(([t, id]) => t === '-' ? '<hr>' : `<div data-mi="${id}">${t}${checked(id) ? '<b>&#10003;</b>' : ''}</div>`).join('');
}

function saveView() {
  try { localStorage.setItem('seekr-view', JSON.stringify({ s: st.showStatus, p: st.showPreview })); } catch (e) { /* not saved */ }
}

// Saving the list rebuilds the indexes, so the change shows in the results.
async function setExcluded(list) {
  st.settings.excluded = list;
  drawOverlay();
  await call('set_excluded', { folders: list });
  setTimeout(poll, 300);
}

async function saveBookmarks() { await call('set_bookmarks', { bookmarks: saved() }); }

function togglePreview() {
  st.showPreview = !st.showPreview; st.pvKey = ''; saveView(); drawStatus(); drawRows(true);
  $('#pvt').title = (st.showPreview ? 'Hide' : 'Show') + ' preview pane';
}

async function menuAction(id) {
  if (id.startsWith('t:')) { $(id.slice(2)).classList.toggle('on'); runSearch(); return; }
  if (id === 'v:status') { st.showStatus = !st.showStatus; saveView(); drawStatus(); return; }
  if (id === 'v:preview') return togglePreview();
  if (id === 'new') return call('new_window');
  if (id === 'close') return win.close();
  if (id === 'exit') return call('exit_app');
  if (id === 'all') { if (!st.total) return flash('There are no results to select.'); st.all = true; st.foc = st.foc ?? 0; st.anc = st.foc; st.ctx = null; drawContext(); drawRows(true); drawStatus(); return; }
  if (id === 'copypath') return copyRows('path');
  if (id === 'copyname') return copyRows('name');
  if (id === 'savesearch') {
    const q = $('#q').value;
    if (q && !saved().some((x) => x.query === q)) { saved().push({ name: q, query: q }); await saveBookmarks(); }
    drawMenu();
    return 'keep';
  }
  if (id === 'bookmarks' || id === 'options' || id === 'general') return openScreen(id);
  if (id === 'update') { await openScreen('settings'); await call('update_check'); setTimeout(refreshUpdates, 150); }
}

// ---------- dialogs ----------
const tabs = (a) => `<div class="tabs"><button data-go="options" class="${a === 'o' ? 'on' : ''}">Indexes</button><button data-go="general" class="${a === 'g' ? 'on' : ''}">General</button><button data-go="settings" class="${a === 's' ? 'on' : ''}">Updates</button></div>`;

function drawUpdates() {
  const u = st.upd, cur = u.current;
  const pill = {
    idle: '', checking: '<span class="busy">● Checking…</span>', ok: '<span class="ok">● Up to date</span>', avail: '<span class="busy">● Update available</span>',
    dl: '<span class="busy">● Downloading</span>', installing: '<span class="busy">● Installing</span>', fail: '<span style="color:#ff7b86">● Update failed</span>',
  }[u.state] || '';
  const pct = u.size ? Math.min(100, Math.floor((u.done / u.size) * 100)) : 0;
  const body = {
    idle: '<b>Check whether a newer version is out.</b><div class="hint">Seekr only looks when you ask it to.</div>',
    checking: '<b>Checking for updates…</b>',
    ok: `<b>Seekr is up to date.</b><div class="hint">You have the latest version (${esc(cur)}).</div>`,
    avail: `<b>Version ${esc(u.latest)} is available.</b><div class="hint">Download size ${mb(u.size)} MB. Seekr installs it for you and restarts. Your index and settings are kept, so there is no need to download the installer again.</div>`,
    dl: `<b>Downloading version ${esc(u.latest)}…</b><div class="hint">${pct}% · ${mb(u.done)} of ${mb(u.size)} MB. You can keep searching while it downloads.</div><div class="prog" style="width:100%;height:8px;margin-top:10px"><b style="width:${pct}%;background:var(--ac)"></b></div>`,
    installing: `<b>Installing version ${esc(u.latest)}…</b><div class="hint">The download is checked. Seekr will close and open again in a moment.</div>`,
    fail: `<b style="color:#ff7b86">Couldn’t update.</b><div class="hint">${esc(u.error)} Your current version (${esc(cur)}) still works.</div>`,
  }[u.state] || '';
  const btn = (k, t, pri) => `<button class="btn${pri ? ' pri' : ''}" data-upd="${k}">${t}</button>`;
  const btns = {
    idle: btn('check', 'Check for updates', 1), ok: btn('check', 'Check for updates', 1), checking: '',
    avail: btn('check', 'Check for updates') + btn('install', 'Install update', 1), dl: btn('cancel', 'Cancel'), installing: '',
    fail: btn('check', 'Check for updates') + (u.latest ? btn('install', 'Retry', 1) : ''),
  }[u.state] || '';
  $('#ov').className = 'show';
  $('#ov').innerHTML = `<div class="dlg opt"><div class="dh">Options<span data-go="main">&#10005;</span></div>${tabs('s')}<div class="db">
 <div class="upd"><div style="display:flex;align-items:center"><div><div class="hint" style="margin:0 0 2px">Seekr version ${esc(cur)}</div>${body}</div><div style="margin-left:auto;white-space:nowrap;padding-left:16px">${pill}</div></div></div>
 <div class="df" style="padding:12px 0 0;border:0"><button class="btn" data-upd="copyerr">Copy error details</button><span style="flex:1"></span>${btns}</div></div>
 <div class="df"><button class="btn" data-go="main">Cancel</button><button class="btn pri" data-go="main">OK</button></div></div>`;
}

async function refreshUpdates() {
  const before = JSON.stringify(st.upd);
  st.upd = await call('update_status');
  if (st.screen === 'settings' && JSON.stringify(st.upd) !== before) drawUpdates();
}

const hkParts = () => st.settings.hotkey.split('+');

function drawOverlay() {
  const ov = $('#ov');
  if (st.screen === 'main' && st.del) {
    const n = st.del.length, one = n === 1 ? rowAt(st.del[0]) : null;
    ov.className = 'show';
    ov.innerHTML = `<div class="dlg" style="width:420px"><div class="dh">Delete ${n === 1 ? 'this file' : n.toLocaleString() + ' items'}?<span data-dl="cancel">&#10005;</span></div><div class="db">${n === 1 ? `Move <b>${esc(one ? one.name : 'this item')}</b> to the Recycle Bin?` : `Move ${n.toLocaleString()} selected items to the Recycle Bin?`}<div class="hint">You can restore them from the Recycle Bin.</div></div><div class="df"><button class="btn" data-dl="cancel">Cancel</button><button class="btn dng" data-dl="ok">Delete</button></div></div>`;
    return;
  }
  if (st.screen === 'main' && st.props != null) {
    const r = st.props;
    const d = st.drives.find((x) => x.id === r.drive);
    ov.className = 'show';
    ov.innerHTML = `<div class="dlg" style="width:460px"><div class="dh">Properties<span data-pr="close">&#10005;</span></div><div class="db"><table class="pr"><tr><td>Name</td><td>${esc(r.name)}</td></tr><tr><td>Type</td><td>${r.is_dir ? 'Folder' : esc(typeOf(r) || 'File') + (typeOf(r) ? ' file' : '')}</td></tr><tr><td>Location</td><td>${esc(r.path)}</td></tr><tr><td>Drive</td><td>${esc(r.drive)} ${esc(d && d.label ? d.label : '')} · ${esc(r.fs)}</td></tr><tr><td>Size</td><td>${r.is_dir ? '—' : kb(r.size)}</td></tr><tr><td>Modified</td><td>${esc(when(r.mtime))}</td></tr></table></div><div class="df"><button class="btn pri" data-pr="close">Close</button></div></div>`;
    return;
  }
  if (st.screen === 'options') {
    const s = st.settings;
    ov.className = 'show';
    const rowsHtml = st.drives.map((d) => {
      const dim = d.state === 'off' || !d.connected;
      const status = d.state === 'off' ? '<span class="gone">● Off</span>'
        : !d.connected ? '<span class="gone">● Disconnected</span>'
        : d.state === 'indexing' ? `<span class="busy">● Indexing${d.percent != null ? ' ' + d.percent + '%' : ''}</span>`
        : '<span class="ok">● Up to date</span>';
      return `<tr class="${dim ? 'off' : ''}"><td><div class="chk" style="margin:0" data-drive="${esc(d.key)}"><i class="${d.enabled ? '' : 'off'}">${d.enabled ? '&#10003;' : ''}</i></div></td><td>${esc(d.id)}</td><td>${esc(d.label)}</td><td>${d.removable ? 'Removable' : 'Fixed disk'}${d.total_bytes ? ' · ' + bytes(d.total_bytes) : ''}</td><td><span class="fs ${d.fs.toLowerCase() === 'exfat' ? 'exfat' : ''}">${esc(d.fs)}</span></td><td>${esc(d.method)}</td><td>${d.connected ? d.files.toLocaleString() : '—'}</td><td>${status}</td></tr>`;
    }).join('') || '<tr><td colspan="8" style="color:#7f869a">No drives found.</td></tr>';
    ov.innerHTML = `<div class="dlg opt"><div class="dh">Options<span data-go="main">&#10005;</span></div>${tabs('o')}<div class="db">
 <div class="chk" id="auto"><i class="${s.auto_include ? '' : 'off'}">${s.auto_include ? '&#10003;' : ''}</i>Automatically include new drives (removable disks, HDDs and SSDs)</div>
 <table><tr><th></th><th>Drive</th><th>Label</th><th>Type</th><th>File system</th><th>Index method</th><th>Files</th><th>Status</th></tr>${rowsHtml}</table>
 <div class="hint">exFAT has no change journal. Seekr keeps a saved index, watches the drive while it is connected, and re-checks changed folders when it is reconnected.</div>
 <div style="margin-top:16px"><b>Excluded folders</b><div class="hint" style="margin:2px 0 8px">Seekr skips these folders and everything inside them.</div><div class="bml exl">${s.excluded.length ? s.excluded.map((x, i) => `<div>${esc(x)}<span class="x" data-exdel="${i}" title="Remove">&#10005;</span></div>`).join('') : '<div style="color:#7f869a">No excluded folders.</div>'}</div><button class="btn" data-act="exadd" style="margin-top:8px">Add folder…</button></div></div>
 <div class="df"><button class="btn" data-act="rebuild">Rebuild Index</button><span style="flex:1"></span><button class="btn pri" data-go="main">OK</button></div></div>`;
  } else if (st.screen === 'general') {
    const s = st.settings;
    ov.className = 'show';
    ov.innerHTML = `<div class="dlg opt"><div class="dh">Options<span data-go="main">&#10005;</span></div>${tabs('g')}<div class="db">
 <div class="chk" data-hk="toggle" style="cursor:pointer"><i class="${s.hotkey_enabled ? '' : 'off'}">${s.hotkey_enabled ? '&#10003;' : ''}</i>Show Seekr with a global hotkey</div>
 <div class="hkrow ${st.hkrec ? 'rec' : ''}" style="${s.hotkey_enabled ? '' : 'opacity:.5'}">${st.hkrec ? '<span style="color:var(--ac)">Press the new shortcut…</span><button class="btn" style="margin-left:auto" data-hk="cancel">Cancel</button>' : `<span>${hkParts().map((k) => `<kbd class="k">${esc(k)}</kbd>`).join('')}</span><button class="btn" style="margin-left:auto" data-hk="change">Change</button>`}</div>
 ${st.hkwarn ? `<div class="hint" style="color:#ffd79a">${esc(st.hkwarn)}</div>` : ''}
 <div class="hint">Works even when Seekr is in the tray or another app is in front.</div></div>
 <div class="df"><button class="btn" data-go="main">Cancel</button><button class="btn pri" data-go="main">OK</button></div></div>`;
  } else if (st.screen === 'settings') {
    drawUpdates();
  } else if (st.screen === 'bookmarks') {
    const list = saved(), b = list[st.bmSel];
    ov.className = 'show';
    ov.innerHTML = `<div class="dlg"><div class="dh">Bookmarks<span data-go="main">&#10005;</span></div><div class="db"><div class="bmw">
 <div class="bml">${list.length ? list.map((x, i) => `<div class="${i === st.bmSel ? 'sel' : ''}" data-bm="${i}">${esc(x.name)}<small>${esc(x.query)}</small></div>`).join('') : '<div style="cursor:default;color:#7f869a;padding:40px 14px;text-align:center">No bookmarks yet.<br>Use Add to save the current search.</div>'}</div>
 <div><div class="fld"><label>Name</label><div>${b ? esc(b.name) : '&nbsp;'}</div></div><div class="fld"><label>Search</label><div>${b ? esc(b.query) : '&nbsp;'}</div></div></div></div></div>
 <div class="df"><button class="btn" data-go="main">Close</button><button class="btn" data-act="add">Add current search</button><button class="btn" data-act="del">Delete</button><button class="btn pri" data-act="goto">Go To</button></div></div>`;
  } else {
    ov.className = '';
    ov.innerHTML = '';
  }
}

async function openScreen(name) {
  st.ctx = null; drawContext();
  st.mn = null; drawMenu();
  st.del = null; st.props = null;
  st.screen = name;
  st.hkrec = false; st.hkwarn = '';
  if (name === 'settings') st.upd = await call('update_status');
  if (name !== 'main') {
    st.settings = await call('get_settings');
    st.drives = await call('statuses');
  }
  drawOverlay();
  if (name === 'main') $('#list').focus({ preventScroll: true });
}

// ---------- right-click menu ----------
const MENU = ['Open', 'Open containing folder', 'Open With…', '—', 'Copy Full Path', 'Copy Name', 'Copy Path', '—', 'Rename', 'Add to Bookmarks', 'Properties', '—', 'Delete'];
const KEYS = { Open: 'Enter', Rename: 'F2', Properties: 'Alt+Enter', Delete: 'Del' };

function drawContext() {
  const c = $('#ctx');
  if (!st.ctx) { c.hidden = true; return; }
  const multi = selCount() > 1;
  c.hidden = false;
  c.style.left = st.ctx.x + 'px';
  c.style.top = st.ctx.y + 'px';
  c.innerHTML = MENU.map((t) => t === '—' ? '<hr>' : `<div data-ctx="${t}" class="${t === 'Delete' ? 'dn' : ''}${multi && (t === 'Rename' || t === 'Properties' || t === 'Open containing folder') ? ' dis' : ''}">${t}${KEYS[t] ? `<b>${KEYS[t]}</b>` : ''}</div>`).join('');
}

// Copy the full path, name or folder of every selected item (one per line).
async function copyRows(kind) {
  const n = selCount();
  if (!n) return flash('Select a result first.');
  const paths = st.all ? await call('full_paths') : await Promise.all(st.sels.slice().sort((a, b) => a - b).map((i) => call('full_path', { row: i })));
  const list = paths.filter(Boolean);
  if (!list.length) return flash('Those items are no longer in the list.');
  const text = list.map((p) => (kind === 'name' ? p.split('\\').pop() : kind === 'folder' ? p.slice(0, p.lastIndexOf('\\')) : p));
  await navigator.clipboard.writeText(text.join('\r\n'));
  flash(`Copied ${list.length === 1 ? (kind === 'name' ? 'the name' : kind === 'folder' ? 'the path' : 'the full path') : list.length.toLocaleString() + ' items'}.`);
}

async function doAction(action) {
  if (st.foc == null && !st.sels.length) return flash('Select a result first.');
  const multi = selCount() > 1;
  const first = st.foc ?? st.sels[0];
  try {
    if (action === 'Delete') { st.del = selRows(); drawOverlay(); return; }
    if (action === 'Rename') { if (multi) return; st.ren = st.sels[0] ?? first; await drawRows(true); return; }
    if (action === 'Properties') { if (multi) return; const r = rowAt(st.sels[0] ?? first); if (r) { st.props = r; drawOverlay(); } return; }
    if (action === 'Copy Full Path') return copyRows('full');
    if (action === 'Copy Name') return copyRows('name');
    if (action === 'Copy Path') return copyRows('folder');
    if (action === 'Add to Bookmarks') {
      const r = rowAt(first);
      if (!r) return;
      st.settings = await call('get_settings');
      saved().push({ name: r.name, query: r.name });
      st.bmSel = saved().length - 1;
      await saveBookmarks();
      await openScreen('bookmarks');
      return;
    }
    if (action === 'Open containing folder') { if (multi) return; await call('shell', { row: first, verb: 'path' }); return; }
    if (action === 'Open With…') { await call('shell', { row: first, verb: 'openas' }); return; }
    if (action === 'Open') {
      const rows = selRows().slice(0, 20);
      if (selCount() > 20) flash('Opening the first 20 of ' + selCount().toLocaleString() + ' items.');
      for (const i of rows) await call('shell', { row: i, verb: 'open' });
    }
  } catch (e) { st.error = String(e); drawStatus(); }
}

async function finishRename(commit) {
  const i = st.ren, inp = $('#rows .ren');
  if (i == null) return;
  st.ren = null;
  const r = rowAt(i);
  if (commit && inp && r) {
    const next = inp.value.trim() + splitName(r)[1];
    if (inp.value.trim() && next !== r.name) {
      try { await call('rename_row', { row: i, name: next }); } catch (e) { st.error = String(e); }
      selClear();
      await runSearch();
      $('#list').focus({ preventScroll: true });
      return;
    }
  }
  await drawRows(true);
  $('#list').focus({ preventScroll: true });
}

async function confirmDelete() {
  const rows = st.del;
  st.del = null;
  drawOverlay();
  try { await call('delete_rows', { rows }); } catch (e) { st.error = String(e); }
  selClear();
  await runSearch();
}

// ---------- events ----------
document.addEventListener('click', async (e) => {
  const t = e.target;
  if (t.closest('#pvt')) { togglePreview(); return; }
  const cat = t.closest('[data-cat]');
  if (cat) { st.flt.cat = cat.dataset.cat; selClear(); runSearch(); return; }
  const mn = t.closest('[data-mn]');
  if (mn) { st.mn = st.mn === mn.dataset.mn ? null : mn.dataset.mn; st.ctx = null; drawContext(); drawMenu(); return; }
  const bd = t.closest('[data-bmdel]');
  if (bd) { saved().splice(+bd.dataset.bmdel, 1); st.bmSel = 0; await saveBookmarks(); drawMenu(); return; }
  const br = t.closest('[data-run]');
  if (br) { $('#q').value = saved()[+br.dataset.run].query; st.mn = null; drawMenu(); await openScreen('main'); selClear(); runSearch(); return; }
  const mi = t.closest('[data-mi]');
  if (mi) {
    if (mi.classList.contains('dis')) return;
    const keep = await menuAction(mi.dataset.mi).catch((err) => flash(String(err)));
    if (keep !== 'keep') { st.mn = null; drawMenu(); }
    return;
  }
  if (st.mn) { st.mn = null; drawMenu(); }
  const dl = t.closest('[data-dl]');
  if (dl) { if (dl.dataset.dl === 'ok') await confirmDelete(); else { st.del = null; drawOverlay(); } return; }
  const pr = t.closest('[data-pr]');
  if (pr) { st.props = null; drawOverlay(); return; }
  const hk = t.closest('[data-hk]');
  if (hk) {
    const k = hk.dataset.hk;
    st.hkwarn = '';
    if (k === 'change') st.hkrec = true;
    else if (k === 'cancel') st.hkrec = false;
    else if (k === 'toggle') {
      try { await call('set_hotkey', { enabled: !st.settings.hotkey_enabled, combo: st.settings.hotkey }); st.settings.hotkey_enabled = !st.settings.hotkey_enabled; } catch (err) { st.hkwarn = String(err); }
    }
    drawOverlay();
    return;
  }
  const go = t.closest('[data-go]');
  if (go) { await openScreen(go.dataset.go); return; }
  const sort = t.closest('[data-sort]');
  if (sort) { st.sortDir = st.sortKey === sort.dataset.sort ? -st.sortDir : 1; st.sortKey = sort.dataset.sort; selClear(); runSearch(); return; }
  const dismiss = t.closest('[data-dismiss]');
  if (dismiss) { st.dismissed[dismiss.dataset.dismiss] = 1; drawStatus(); return; }
  const item = t.closest('[data-ctx]');
  if (item) { if (item.classList.contains('dis')) return; const a = item.dataset.ctx; st.ctx = null; drawContext(); doAction(a); return; }
  const upd = t.closest('[data-upd]');
  if (upd) {
    const k = upd.dataset.upd;
    if (k === 'copyerr') {
      let label = 'Copied. Paste it into the chat.';
      try { await navigator.clipboard.writeText(await call('error_details')); } catch (err) { label = 'Couldn’t copy'; }
      upd.textContent = label;
      setTimeout(() => { if (st.screen === 'settings') drawUpdates(); }, 2500);
      return;
    }
    try {
      if (k === 'check') await call('update_check');
      else if (k === 'install') await call('update_install');
      else if (k === 'cancel') await call('update_cancel');
    } catch (err) { st.upd.state = 'fail'; st.upd.error = String(err); }
    setTimeout(refreshUpdates, 150);
    return;
  }
  const exdel = t.closest('[data-exdel]');
  if (exdel) { const list = st.settings.excluded.filter((_, i) => i !== +exdel.dataset.exdel); await setExcluded(list); return; }
  const drive = t.closest('[data-drive]');
  if (drive) {
    const d = st.drives.find((x) => x.key === drive.dataset.drive);
    await call('set_drive_enabled', { key: d.key, on: !d.enabled });
    st.drives = await call('statuses');
    drawOverlay();
    return;
  }
  if (t.closest('#auto')) {
    st.settings.auto_include = !st.settings.auto_include;
    await call('set_auto_include', { on: st.settings.auto_include });
    drawOverlay();
    return;
  }
  const bm = t.closest('[data-bm]');
  if (bm) { st.bmSel = +bm.dataset.bm; drawOverlay(); return; }
  const act = t.closest('[data-act]');
  if (act) {
    const k = act.dataset.act, list = saved();
    if (k === 'goto' && list[st.bmSel]) { $('#q').value = list[st.bmSel].query; await openScreen('main'); selClear(); runSearch(); }
    else if (k === 'add') { list.push({ name: $('#q').value || 'Current search', query: $('#q').value }); st.bmSel = list.length - 1; await saveBookmarks(); drawOverlay(); }
    else if (k === 'del' && list.length) { list.splice(st.bmSel, 1); st.bmSel = 0; await saveBookmarks(); drawOverlay(); }
    else if (k === 'exadd') {
      const f = await call('pick_folder');
      if (f && !st.settings.excluded.some((x) => x.toLowerCase() === f.toLowerCase())) await setExcluded([...st.settings.excluded, f]);
    }
    else if (k === 'rebuild') { await call('rebuild_index'); setTimeout(poll, 300); }
    return;
  }
  const row = t.closest('.row');
  if (row) {
    if (t.closest('.ren')) return;
    const i = +row.dataset.i;
    if (e.shiftKey) selRange(i); else if (e.ctrlKey || e.metaKey) selToggle(i); else selOne(i);
    st.ctx = null; st.kb = false;
    drawRows(true); drawContext(); drawStatus();
    $('#list').focus({ preventScroll: true });
    return;
  }
  if (st.ctx && !t.closest('#ctx')) { st.ctx = null; drawContext(); }
});

$('#list').addEventListener('contextmenu', (e) => {
  const row = e.target.closest('.row');
  if (!row) return;
  e.preventDefault();
  const i = +row.dataset.i;
  if (!isSel(i)) selOne(i); else st.foc = i;
  st.kb = false;
  st.ctx = { x: Math.min(e.clientX, innerWidth - 240), y: Math.min(e.clientY, innerHeight - 360) };
  drawRows(true);
  drawContext();
  drawStatus();
});
$('#list').addEventListener('dblclick', (e) => {
  const row = e.target.closest('.row');
  if (row && !e.target.closest('.ren')) { selOne(+row.dataset.i); drawRows(true); doAction('Open'); }
});
$('#list').addEventListener('scroll', () => drawRows(false));
addEventListener('resize', () => drawRows(true));
$('#q').addEventListener('input', () => { st.ctx = null; selClear(); drawContext(); runSearch(); });
for (const id of ['#tcase', '#tpath', '#tre']) {
  $(id).addEventListener('click', (e) => { e.currentTarget.classList.toggle('on'); selClear(); runSearch(); });
}
$('#fb').addEventListener('change', (e) => {
  const s = e.target.closest('[data-flt]');
  if (!s) return;
  st.flt[s.dataset.flt] = s.value;
  selClear();
  runSearch();
});

// keyboard in the results list
$('#list').addEventListener('keydown', async (e) => {
  if (e.target.classList.contains('ren')) {
    e.stopPropagation();
    if (e.key === 'Enter') { e.preventDefault(); finishRename(true); }
    else if (e.key === 'Escape') { e.preventDefault(); finishRename(false); }
    return;
  }
  if (!st.total) return;
  let t = null;
  const cur = st.foc ?? -1, last = st.total - 1, page = Math.max(1, Math.floor($('#list').clientHeight / ROW) - 1);
  const mv = (n) => Math.max(0, Math.min(last, (cur < 0 ? (n > 0 ? -1 : 0) : cur) + n));
  if (e.key === 'ArrowDown') t = mv(1);
  else if (e.key === 'ArrowUp') t = mv(-1);
  else if (e.key === 'PageDown') t = mv(page);
  else if (e.key === 'PageUp') t = mv(-page);
  else if (e.key === 'Home') t = 0;
  else if (e.key === 'End') t = last;
  if (t !== null) {
    e.preventDefault();
    if (e.shiftKey) selRange(t); else if (e.ctrlKey) st.foc = t; else selOne(t);
    st.kb = true; st.ctx = null;
    const box = $('#list');
    if (t * ROW < box.scrollTop) box.scrollTop = t * ROW;
    else if ((t + 1) * ROW > box.scrollTop + box.clientHeight) box.scrollTop = (t + 1) * ROW - box.clientHeight;
    await drawRows(true);
    drawContext(); drawStatus();
    return;
  }
  if (e.key === ' ' && e.ctrlKey && st.foc != null) { e.preventDefault(); selToggle(st.foc); st.kb = true; drawRows(true); drawStatus(); }
  else if ((e.key === 'a' || e.key === 'A') && e.ctrlKey) { e.preventDefault(); menuAction('all'); }
  else if (e.key === 'F2' && selCount() === 1) { e.preventDefault(); doAction('Rename'); }
  else if (e.key === 'Delete' && selCount()) { e.preventDefault(); doAction('Delete'); }
  else if (e.key === 'Enter' && e.altKey && selCount() === 1) { e.preventDefault(); doAction('Properties'); }
  else if (e.key === 'Enter' && selCount()) { e.preventDefault(); doAction('Open'); }
});
$('#list').addEventListener('focusout', (e) => {
  if (!drawing && e.target.classList && e.target.classList.contains('ren') && st.ren != null) finishRename(false);
});

addEventListener('keydown', (e) => {
  // recording a new global hotkey
  if (st.hkrec) {
    e.preventDefault(); e.stopPropagation();
    if (e.key === 'Escape') { st.hkrec = false; st.hkwarn = ''; drawOverlay(); return; }
    if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return;
    if (!(e.ctrlKey || e.altKey || e.metaKey)) { st.hkwarn = 'Include Ctrl, Alt or Win so the shortcut does not clash with typing.'; drawOverlay(); return; }
    const key = /^Key[A-Z]$/.test(e.code) ? e.code.slice(3) : /^Digit\d$/.test(e.code) ? e.code.slice(5) : e.code;
    const combo = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win', key].filter(Boolean).join('+');
    call('set_hotkey', { enabled: st.settings.hotkey_enabled, combo }).then(() => { st.settings.hotkey = combo; st.hkrec = false; st.hkwarn = ''; drawOverlay(); })
      .catch((err) => { st.hkwarn = String(err); drawOverlay(); });
    return;
  }
  const typing = document.activeElement === $('#q');
  if (e.ctrlKey && e.key === 'f') { e.preventDefault(); $('#q').focus(); $('#q').select(); }
  else if (e.key === 'Escape') {
    if (st.screen !== 'main') openScreen('main');
    else if (st.del || st.props) { st.del = null; st.props = null; drawOverlay(); }
    st.ctx = null; st.mn = null; drawContext(); drawMenu();
  } else if (typing && e.key === 'ArrowDown' && st.total) {
    e.preventDefault(); selOne(0); st.kb = true; $('#q').blur(); $('#list').focus({ preventScroll: true }); drawRows(true); drawStatus();
  }
}, true);

// drag the edge of the Name header to change its width
$('#cols').addEventListener('pointerdown', (e) => {
  const z = e.target.closest('.rz');
  if (!z) return;
  e.preventDefault(); e.stopPropagation();
  const x0 = e.clientX, w0 = z.parentNode.getBoundingClientRect().width;
  z.classList.add('drag');
  const mv = (ev) => $('#app').style.setProperty('--namew', Math.max(110, Math.min(520, w0 + ev.clientX - x0)) + 'px');
  const up = () => { z.classList.remove('drag'); removeEventListener('pointermove', mv); removeEventListener('pointerup', up); };
  addEventListener('pointermove', mv);
  addEventListener('pointerup', up);
});
$('#cols').addEventListener('click', (e) => { if (e.target.closest('.rz')) e.stopPropagation(); }, true);

const win = T.window.getCurrentWindow();
$('#wmin').onclick = () => win.minimize();
$('#wmax').onclick = () => win.toggleMaximize();
$('#wclose').onclick = () => win.close();
T.event.listen('open-screen', (ev) => openScreen(ev.payload));
T.event.listen('focus-search', () => { $('#q').focus(); $('#q').select(); });

(async () => {
  try { const v = JSON.parse(localStorage.getItem('seekr-view') || '{}'); st.showStatus = v.s !== false; st.showPreview = !!v.p; } catch (e) { /* defaults */ }
  st.settings = await call('get_settings');
  st.drives = await call('statuses');
  try { $('#ver').textContent = 'v' + (await call('update_status')).current; } catch (e) { /* no version shown */ }
  $('#pvt').title = (st.showPreview ? 'Hide' : 'Show') + ' preview pane';
  await runSearch();
  setInterval(poll, 1000);
  setInterval(() => { if (st.screen === 'settings') refreshUpdates(); }, 400);
  $('#q').focus();
})();
