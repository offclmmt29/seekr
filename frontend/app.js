// Seekr window. The list is virtual: only the rows that are visible are asked for.
const T = window.__TAURI__;
const call = (cmd, args) => T.core.invoke(cmd, args);
const $ = (s) => document.querySelector(s);
const ROW = 30;

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => '&#' + c.charCodeAt(0) + ';');
const kb = (b) => (b < 0 ? '' : Math.ceil(b / 1024).toLocaleString() + ' KB');
const when = (ms) => (ms ? new Date(ms).toLocaleString([], { year: 'numeric', month: '2-digit', day: '2-digit', hour: 'numeric', minute: '2-digit' }) : '');
const bytes = (b) => (b >= 1e12 ? (b / 1e12).toFixed(1) + ' TB' : b >= 1e9 ? Math.round(b / 1e9) + ' GB' : b ? Math.round(b / 1e6) + ' MB' : '');

const st = {
  total: 0, sel: null, sortKey: 'name', sortDir: 1, ctx: null, screen: 'main',
  upd: { state: 'idle', current: '' }, settings: { auto_include: true, bookmarks: [] }, drives: [], bmSel: 0, error: '', dismissed: {}, delRow: null,
  all: false, mn: null, showStatus: true, showPreview: false, last: null, pvKey: '',
};
let rowsAt = { start: 0, count: 0, rows: [] };
let busy = false, again = false;

// ---------- results ----------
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
const extOf = (r) => (r.is_dir ? 'fol' : r.name.includes('.') ? r.name.split('.').pop().slice(0, 4).toLowerCase() : '');
const typeOf = (r) => (r.is_dir ? 'Folder' : r.name.lastIndexOf('.') > 0 && r.name.lastIndexOf('.') < r.name.length - 1 ? r.name.slice(r.name.lastIndexOf('.')).toLowerCase() : '');
const chip = (r) => `<span class="chip ${r.fs.toLowerCase() === 'exfat' ? 'exfat' : ''}"><i></i>${esc(r.drive)} <em>${esc(r.fs)}</em></span>`;

async function runSearch() {
  if (busy) { again = true; return; }
  busy = true;
  try {
    do {
      again = false;
      try {
        st.total = await call('search', {
          q: $('#q').value, case: $('#tcase').classList.contains('on'), path: $('#tpath').classList.contains('on'),
          regex: $('#tre').classList.contains('on'), sort: st.sortKey, desc: st.sortDir < 0,
        });
        st.error = '';
      } catch (e) { st.error = String(e); }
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
  if (!st.total) {
    const q = $('#q').value;
    el.innerHTML = `<div class="empty"><b>${q ? 'No results for "' + esc(q) + '"' : 'Nothing indexed yet'}</b>${q ? 'Check the spelling, or search by path. All connected drives were searched.' : 'Connect a drive or wait for indexing to start.'}</div>`;
  } else {
    el.innerHTML = rows.map((r, k) => {
      const i = start + k, ext = extOf(r);
      return `<div class="row ${st.all || st.sel === i ? 'sel' : ''}" data-i="${i}"><div class="nm"><span class="ic ${ext}">${ext === 'fol' ? '' : esc(ext)}</span><span>${mark(r.name)}</span></div><div class="ty">${esc(typeOf(r))}</div><div class="pa">${esc(r.path)}</div><div>${chip(r)}</div><div class="num sz">${kb(r.size)}</div><div class="dt">${when(r.mtime)}</div></div>`;
    }).join('');
  }
  $('#cols').querySelectorAll('[data-sort]').forEach((e) => {
    e.textContent = e.textContent.replace(/ [▲▼]$/, '') + (e.dataset.sort === st.sortKey ? (st.sortDir > 0 ? ' ▲' : ' ▼') : '');
  });
}

function drawStatus() {
  const used = st.drives.filter((d) => d.state !== 'off');
  const on = used.filter((d) => d.connected);
  const lost = used.filter((d) => !d.connected);
  const scanning = on.find((d) => d.state === 'indexing');
  let live;
  if (scanning) {
    const part = scanning.percent != null
      ? ` ${scanning.percent}% <span class="prog"><b style="width:${scanning.percent}%"></b></span>`
      : ` · ${scanning.files.toLocaleString()} files so far`;
    live = `<span class="live warn">Indexing ${esc(scanning.id)} (${esc(scanning.fs)})${part} · results appear as the scan goes</span>`;
  } else if (lost.length) {
    live = `<span class="live warn">${on.length} drives indexed · ${lost.map((d) => esc(d.id)).join(', ')} disconnected</span>`;
  } else {
    const n = (k) => on.filter((d) => d.fs.toLowerCase() === k).length;
    const other = on.length - n('ntfs') - n('exfat');
    live = `<span class="live">Index live · ${on.length} drives (${n('ntfs')} NTFS, ${n('exfat')} exFAT${other ? ', ' + other + ' other' : ''})</span>`;
  }
  const sel = st.sel != null && rowsAt.rows[st.sel - rowsAt.start];
  const picked = st.all ? `<span>${st.total.toLocaleString()} selected</span>`
    : sel ? `<span>1 selected: ${esc(sel.drive + ' ' + sel.path + '\\' + sel.name)}</span>` : '';
  $('#stat').innerHTML = `<span>${st.total.toLocaleString()} objects</span>${picked}<span class="sp"></span>${live}`;
  $('#stat').style.display = st.showStatus ? '' : 'none';
  drawPreview(sel);
  const err = $('#err');
  err.hidden = !st.error;
  err.textContent = st.error;
  err.style.color = st.error && st.error === st.info ? '#aab0c0' : '';
  const gone = lost.find((d) => d.state === 'disconnected' && !st.dismissed[d.key]);
  $('#note').innerHTML = gone
    ? `<div class="toast" data-c="Drive notice">${esc(gone.id)} (${esc(gone.label || 'drive')}) was unplugged. Its results were removed and come back when it is reconnected.<button data-dismiss="${esc(gone.key)}">Dismiss</button></div>`
    : '';
}

async function poll() {
  const sig = (ds) => JSON.stringify(ds.map((d) => [d.key, d.state, d.percent]));
  const before = sig(st.drives);
  try { st.drives = await call('statuses'); } catch (e) { return; }
  for (const d of st.drives) if (d.connected) delete st.dismissed[d.key];
  const scanning = st.drives.some((d) => d.state === 'indexing');
  if (scanning || before !== sig(st.drives)) {
    if (st.screen === 'main') await runSearch();
    if (st.screen === 'options') drawOverlay();
  }
  drawStatus();
}

// ---------- dialogs ----------
function showModal(title, body, foot) {
  $('#ov').className = 'show';
  $('#ov').innerHTML = `<div class="dlg" style="min-width:420px"><div class="dh">${title}<span data-go="main">&#10005;</span></div><div class="db">${body}</div><div class="df">${foot}</div></div>`;
}

const tabs = (a) => `<div class="tabs"><button data-go="options" class="${a === 'o' ? 'on' : ''}">Indexes</button><button data-go="settings" class="${a === 's' ? 'on' : ''}">Updates</button></div>`;
const mb = (n) => (n / 1048576).toFixed(1);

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
  $('#ov').innerHTML = `<div class="dlg" style="width:640px"><div class="dh">Options<span data-go="main">&#10005;</span></div>${tabs('s')}<div class="db">
 <div class="upd"><div style="display:flex;align-items:center"><div><div class="hint" style="margin:0 0 2px">Seekr version ${esc(cur)}</div>${body}</div><div style="margin-left:auto;white-space:nowrap;padding-left:16px">${pill}</div></div></div>
 <div class="df" style="padding:12px 0 0;border:0">${btns}</div></div>
 <div class="df"><button class="btn" data-go="main">Cancel</button><button class="btn pri" data-go="main">OK</button></div></div>`;
}

async function refreshUpdates() {
  const before = JSON.stringify(st.upd);
  st.upd = await call('update_status');
  if (st.screen === 'settings' && JSON.stringify(st.upd) !== before) drawUpdates();
}

function drawOverlay() {
  const ov = $('#ov');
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
    ov.innerHTML = `<div class="dlg" style="width:800px"><div class="dh">Options<span data-go="main">&#10005;</span></div>${tabs('o')}<div class="db">
 <div class="chk" id="auto"><i class="${s.auto_include ? '' : 'off'}">${s.auto_include ? '&#10003;' : ''}</i>Automatically include new drives (removable disks, HDDs and SSDs)</div>
 <table><tr><th></th><th>Drive</th><th>Label</th><th>Type</th><th>File system</th><th>Index method</th><th>Files</th><th>Status</th></tr>${rowsHtml}</table>
 <div class="hint">exFAT has no change journal. Seekr keeps a saved index, watches the drive while it is connected, and re-checks changed folders when it is reconnected.</div></div>
 <div class="df"><button class="btn" data-act="rebuild">Rebuild Index</button><span style="flex:1"></span><button class="btn pri" data-go="main">OK</button></div></div>`;
  } else if (st.screen === 'settings') {
    drawUpdates();
  } else if (st.screen === 'bookmarks') {
    const list = st.settings.bookmarks, b = list[st.bmSel];
    ov.className = 'show';
    ov.innerHTML = `<div class="dlg"><div class="dh">Bookmarks<span data-go="main">&#10005;</span></div><div class="db"><div class="bmw">
 <div class="bml">${list.length ? list.map((x, i) => `<div class="${i === st.bmSel ? 'sel' : ''}" data-bm="${i}">${esc(x.name)}<small>${esc(x.query)}</small></div>`).join('') : '<div style="cursor:default;color:#7f869a;padding:40px 14px;text-align:center">No bookmarks yet.<br>Use Add to save the current search.</div>'}</div>
 <div><div class="fld"><label>Name</label><div>${b ? esc(b.name) : '&nbsp;'}</div></div><div class="fld"><label>Search</label><div>${b ? esc(b.query) : '&nbsp;'}</div></div></div></div></div>
 <div class="df"><button class="btn" data-go="main">Close</button><button class="btn" data-act="add">Add current search</button><button class="btn" data-act="del">Delete</button><button class="btn pri" data-act="goto">Go To</button></div></div>`;
  } else if (st.screen === 'main') {
    ov.className = '';
    ov.innerHTML = '';
  }
}

async function openScreen(name) {
  st.ctx = null; drawContext();
  st.screen = name;
  if (name === 'settings') st.upd = await call('update_status');
  if (name !== 'main') {
    st.settings = await call('get_settings');
    st.drives = await call('statuses');
  }
  drawOverlay();
}

// ---------- menu bar ----------
const MENUS = {
  File: [['New Search Window', 'new'], ['Close Window', 'close'], ['-'], ['Exit', 'exit']],
  Edit: [['Copy Full Path', 'copypath'], ['Copy Name', 'copyname'], ['Select All', 'all']],
  View: [['Status Bar', 'v:status'], ['Preview Pane', 'v:preview']],
  Search: [['Match Case', 't:#tcase'], ['Match Path', 't:#tpath'], ['Regular Expression', 't:#tre']],
  Bookmarks: [['Add to Bookmarks', 'addbm'], ['Organize Bookmarks…', 'bookmarks']],
  Tools: [['Options…', 'options'], ['Check for Updates…', 'update']],
  Help: [['Search Syntax', 'syntax'], ['About Seekr', 'about']],
};
const checked = (id) => id === 'v:status' ? st.showStatus : id === 'v:preview' ? st.showPreview : id.startsWith('t:') ? $(id.slice(2)).classList.contains('on') : false;

function drawMenu() {
  const d = $('#dd');
  document.querySelectorAll('[data-mn]').forEach((b) => b.classList.toggle('open', b.dataset.mn === st.mn));
  if (!st.mn) { d.hidden = true; return; }
  const b = document.querySelector(`[data-mn="${st.mn}"]`).getBoundingClientRect();
  d.hidden = false;
  d.style.left = b.left + 'px';
  d.style.top = b.bottom + 2 + 'px';
  d.innerHTML = MENUS[st.mn].map(([t, id]) => t === '-' ? '<hr>' : `<div data-mi="${id}">${t}${checked(id) ? '<b>&#10003;</b>' : ''}</div>`).join('');
}

function flash(msg) {
  st.error = msg; st.info = msg; drawStatus();
  setTimeout(() => { if (st.error === msg) { st.error = ''; drawStatus(); } }, 3000);
}

function saveView() {
  try { localStorage.setItem('seekr-view', JSON.stringify({ s: st.showStatus, p: st.showPreview })); } catch (e) { /* not saved */ }
}

async function copySelection(kind) {
  if (st.all) {
    const paths = await call('full_paths');
    if (!paths.length) return flash('Nothing to copy.');
    await navigator.clipboard.writeText((kind === 'copyname' ? paths.map((p) => p.split('\\').pop()) : paths).join('\r\n'));
    return flash(`Copied ${paths.length.toLocaleString()} ${kind === 'copyname' ? 'names' : 'paths'}.`);
  }
  if (st.sel == null) return flash('Select a result first.');
  await doAction(kind === 'copyname' ? 'Copy Name' : 'Copy Full Path');
}

async function addCurrentSearch() {
  const q = $('#q').value;
  st.settings = await call('get_settings');
  st.settings.bookmarks.push({ name: q || 'Current search', query: q });
  st.bmSel = st.settings.bookmarks.length - 1;
  await call('set_bookmarks', { bookmarks: st.settings.bookmarks });
  await openScreen('bookmarks');
}

async function menuAction(id) {
  if (id.startsWith('t:')) { $(id.slice(2)).classList.toggle('on'); st.all = false; runSearch(); return; }
  if (id === 'v:status') { st.showStatus = !st.showStatus; saveView(); drawStatus(); return; }
  if (id === 'v:preview') { st.showPreview = !st.showPreview; st.pvKey = ''; saveView(); drawStatus(); drawRows(true); return; }
  if (id === 'new') return call('new_window');
  if (id === 'close') return win.close();
  if (id === 'exit') return call('exit_app');
  if (id === 'all') { if (!st.total) return flash('There are no results to select.'); st.all = true; st.ctx = null; drawContext(); drawRows(true); drawStatus(); return; }
  if (id === 'copypath' || id === 'copyname') return copySelection(id);
  if (id === 'addbm') return addCurrentSearch();
  if (id === 'bookmarks' || id === 'options') return openScreen(id);
  if (id === 'update') { await openScreen('settings'); await call('update_check'); setTimeout(refreshUpdates, 150); return; }
  if (id === 'syntax') return showSyntax();
  if (id === 'about') return showAbout();
}

function showSyntax() {
  st.screen = 'modal';
  const rows = [
    ['report invoice', 'Both words must be in the name'], ['report|invoice', 'Either word'], ['!draft', 'Leave out names with this word'],
    ['"annual report"', 'An exact phrase with spaces'], ['rep*t  ·  inv?ice', '* is any text, ? is one letter'], ['path:windows', 'Match the word in the whole path'],
    ['ext:pdf;docx', 'Only these file types'], ['size:>10mb', 'Size: >, <, >=, <= or = with kb, mb or gb'], ['dm:>2026-12-01', 'Modified after a date (YYYY-MM-DD)'],
    ['folder:  ·  file:', 'Only folders, or only files'],
  ];
  showModal('Search Syntax', `<table class="sx">${rows.map(([a, b]) => `<tr><td>${esc(a)}</td><td>${esc(b)}</td></tr>`).join('')}</table><div class="hint">Aa, Path and .* next to the search box switch on match case, match path and regular expressions.</div>`,
    '<button class="btn pri" data-go="main">Close</button>');
}

async function showAbout() {
  st.screen = 'modal';
  let v = '';
  try { v = ' ' + (await call('update_status')).current; } catch (e) { /* no version */ }
  const on = st.drives.filter((d) => d.state !== 'off' && d.connected);
  showModal('About Seekr', `<div class="abt"><div class="logo"></div><h3 style="margin:0 0 4px">Seekr${esc(v)}</h3><div class="hint" style="margin:0 0 12px">Fast file search for all your drives</div>${on.length} drives indexed · ${on.reduce((n, d) => n + d.files, 0).toLocaleString()} files</div>`,
    '<button class="btn pri" data-go="main">Close</button>');
}

// ---------- preview pane ----------
function drawPreview(sel) {
  const p = $('#pv');
  p.hidden = !st.showPreview;
  if (!st.showPreview) return;
  if (sel) st.last = sel;
  const r = st.all ? null : st.sel != null ? st.last : null;
  const key = st.all ? 'all' + st.total : r ? [r.name, r.path, r.size, r.mtime].join('|') : 'none';
  if (key === st.pvKey) return;
  st.pvKey = key;
  if (st.all) { p.innerHTML = `<div class="none">${st.total.toLocaleString()} items selected</div>`; return; }
  if (!r) { p.innerHTML = '<div class="none">Select a result to see its details.</div>'; return; }
  const ext = extOf(r), long = r.name.includes('.') ? r.name.split('.').pop().toUpperCase() : '';
  p.innerHTML = `<span class="ic big ${ext}">${ext === 'fol' ? '' : esc(ext)}</span><h3>${esc(r.name)}</h3><dl><dt>Location</dt><dd>${esc(r.path)}</dd><dt>Type</dt><dd>${r.is_dir ? 'Folder' : long ? esc(long) + ' file' : 'File'}</dd><dt>Size</dt><dd>${r.is_dir ? '—' : kb(r.size)}</dd><dt>Date modified</dt><dd>${esc(when(r.mtime))}</dd><dt>Drive</dt><dd>${esc(r.drive)} · ${esc(r.fs)}</dd></dl>`;
}

// ---------- right-click menu ----------
const MENU = ['Open', 'Open Path', 'Open With…', '—', 'Copy Full Path', 'Copy Name', 'Copy Path', '—', 'Add to Bookmarks', 'Properties', '—', 'Delete'];

function drawContext() {
  const c = $('#ctx');
  if (!st.ctx) { c.hidden = true; return; }
  c.hidden = false;
  c.style.left = st.ctx.x + 'px';
  c.style.top = st.ctx.y + 'px';
  c.innerHTML = MENU.map((t) => t === '—' ? '<hr>' : `<div data-ctx="${t}" class="${t === 'Delete' ? 'dn' : ''}">${t}${t === 'Open' ? '<b>Enter</b>' : t === 'Delete' ? '<b>Del</b>' : t === 'Properties' ? '<b>Alt+Enter</b>' : ''}</div>`).join('');
}

async function doAction(action) {
  const i = st.sel;
  if (i == null) return;
  if (st.all) { flash('Click one result first.'); return; }
  const r = rowsAt.rows[i - rowsAt.start];
  if (!r) return;
  try {
    const full = await call('full_path', { row: i });
    if (action === 'Delete') {
      st.screen = 'modal';
      st.delRow = i;
      showModal('Delete', `<p>Move <b>${esc(r.name)}</b> to the Recycle Bin?</p><div class="hint">${esc(full || '')}</div>`,
        '<button class="btn" data-go="main">Cancel</button><button class="btn pri" data-act="confirmdel">Delete</button>');
      return;
    }
    if (!full) { st.error = 'That item is no longer in the list.'; drawStatus(); return; }
    if (action === 'Open') await call('shell', { row: i, verb: 'open' });
    else if (action === 'Open Path') await call('shell', { row: i, verb: 'path' });
    else if (action === 'Open With…') await call('shell', { row: i, verb: 'openas' });
    else if (action === 'Properties') await call('shell', { row: i, verb: 'properties' });
    else if (action === 'Copy Full Path') await navigator.clipboard.writeText(full);
    else if (action === 'Copy Name') await navigator.clipboard.writeText(r.name);
    else if (action === 'Copy Path') await navigator.clipboard.writeText(r.path);
    else if (action === 'Add to Bookmarks') {
      const q = $('#q').value;
      st.settings.bookmarks.push({ name: q || r.name, query: q });
      await call('set_bookmarks', { bookmarks: st.settings.bookmarks });
    }
  } catch (e) { st.error = String(e); drawStatus(); }
}

// ---------- events ----------
document.addEventListener('click', async (e) => {
  const t = e.target;
  const mn = t.closest('[data-mn]');
  if (mn) { st.mn = st.mn === mn.dataset.mn ? null : mn.dataset.mn; st.ctx = null; drawContext(); drawMenu(); return; }
  const mi = t.closest('[data-mi]');
  if (mi) { st.mn = null; drawMenu(); menuAction(mi.dataset.mi).catch((err) => flash(String(err))); return; }
  if (st.mn) { st.mn = null; drawMenu(); }
  const go = t.closest('[data-go]');
  if (go) { await openScreen(go.dataset.go); return; }
  const sort = t.closest('[data-sort]');
  if (sort) { st.sortDir = st.sortKey === sort.dataset.sort ? -st.sortDir : 1; st.sortKey = sort.dataset.sort; runSearch(); return; }
  const dismiss = t.closest('[data-dismiss]');
  if (dismiss) { st.dismissed[dismiss.dataset.dismiss] = 1; drawStatus(); return; }
  const item = t.closest('[data-ctx]');
  if (item) { const a = item.dataset.ctx; st.ctx = null; drawContext(); doAction(a); return; }
  const upd = t.closest('[data-upd]');
  if (upd) {
    const k = upd.dataset.upd;
    try {
      if (k === 'check') await call('update_check');
      else if (k === 'install') await call('update_install');
      else if (k === 'cancel') await call('update_cancel');
    } catch (err) { st.upd.state = 'fail'; st.upd.error = String(err); }
    setTimeout(refreshUpdates, 150);
    return;
  }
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
    const k = act.dataset.act, list = st.settings.bookmarks;
    if (k === 'goto' && list[st.bmSel]) { $('#q').value = list[st.bmSel].query; await openScreen('main'); runSearch(); }
    else if (k === 'add') { list.push({ name: $('#q').value || 'Current search', query: $('#q').value }); st.bmSel = list.length - 1; await call('set_bookmarks', { bookmarks: list }); drawOverlay(); }
    else if (k === 'del' && list.length) { list.splice(st.bmSel, 1); st.bmSel = 0; await call('set_bookmarks', { bookmarks: list }); drawOverlay(); }
    else if (k === 'rebuild') { await call('rebuild_index'); setTimeout(poll, 300); }
    else if (k === 'confirmdel') {
      try { await call('delete_row', { row: st.delRow }); } catch (err) { st.error = String(err); }
      st.sel = null;
      await openScreen('main');
      runSearch();
    }
    return;
  }
  const row = t.closest('.row');
  if (row) { st.sel = +row.dataset.i; st.all = false; st.ctx = null; drawRows(true); drawContext(); drawStatus(); return; }
  if (st.ctx && !t.closest('#ctx')) { st.ctx = null; drawContext(); }
});

$('#list').addEventListener('contextmenu', (e) => {
  const row = e.target.closest('.row');
  if (!row) return;
  e.preventDefault();
  st.sel = +row.dataset.i;
  st.all = false;
  st.ctx = { x: Math.min(e.clientX, innerWidth - 240), y: Math.min(e.clientY, innerHeight - 340) };
  drawRows(true);
  drawContext();
});
$('#list').addEventListener('dblclick', (e) => {
  const row = e.target.closest('.row');
  if (row) { st.sel = +row.dataset.i; doAction('Open'); }
});
$('#list').addEventListener('scroll', () => drawRows(false));
addEventListener('resize', () => drawRows(true));
$('#q').addEventListener('input', () => { st.all = false; st.ctx = null; drawContext(); runSearch(); });
for (const id of ['#tcase', '#tpath', '#tre']) {
  $(id).addEventListener('click', (e) => { e.currentTarget.classList.toggle('on'); st.all = false; runSearch(); });
}

addEventListener('keydown', (e) => {
  const typing = document.activeElement === $('#q');
  if (e.ctrlKey && e.key === 'f') { e.preventDefault(); $('#q').focus(); $('#q').select(); }
  else if (e.key === 'Escape') { if (st.screen !== 'main') openScreen('main'); st.ctx = null; st.mn = null; drawContext(); drawMenu(); }
  else if (st.screen === 'main' && !typing && st.sel != null) {
    if (e.key === 'Enter' && e.altKey) doAction('Properties');
    else if (e.key === 'Enter') doAction('Open');
    else if (e.key === 'Delete') doAction('Delete');
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      st.all = false;
      st.sel = Math.max(0, Math.min(st.total - 1, st.sel + (e.key === 'ArrowDown' ? 1 : -1)));
      const box = $('#list');
      if (st.sel * ROW < box.scrollTop) box.scrollTop = st.sel * ROW;
      else if ((st.sel + 1) * ROW > box.scrollTop + box.clientHeight) box.scrollTop = (st.sel + 1) * ROW - box.clientHeight;
      drawRows(true);
      drawStatus();
    }
  } else if (e.key === 'ArrowDown' && typing && st.total) { st.sel = 0; $('#q').blur(); drawRows(true); drawStatus(); }
});

const win = T.window.getCurrentWindow();
$('#wmin').onclick = () => win.minimize();
$('#wmax').onclick = () => win.toggleMaximize();
$('#wclose').onclick = () => win.close();
T.event.listen('open-screen', (ev) => openScreen(ev.payload));

(async () => {
  try { const v = JSON.parse(localStorage.getItem('seekr-view') || '{}'); st.showStatus = v.s !== false; st.showPreview = !!v.p; } catch (e) { /* defaults */ }
  st.settings = await call('get_settings');
  st.drives = await call('statuses');
  await runSearch();
  setInterval(poll, 1000);
  setInterval(() => { if (st.screen === 'settings') refreshUpdates(); }, 400);
  $('#q').focus();
})();
