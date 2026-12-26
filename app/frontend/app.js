const T = window.__TAURI__, inv = (c, a) => T.core.invoke(c, a);
const RH = 30;
const $ = s => document.querySelector(s);
const esc = s => String(s).replace(/[&<>"]/g, c => '&#' + c.charCodeAt(0) + ';');
const kb = b => b < 0 ? '' : (Math.ceil(b / 1024)).toLocaleString() + ' KB';
const fmtDate = ms => ms ? new Date(ms).toLocaleString([], { year: 'numeric', month: '2-digit', day: '2-digit', hour: 'numeric', minute: '2-digit' }) : '';
const fmtBytes = b => b >= 1e12 ? (b / 1e12).toFixed(1) + ' TB' : b >= 1e9 ? Math.round(b / 1e9) + ' GB' : b ? Math.round(b / 1e6) + ' MB' : '';

let st = { total: 0, sel: null, sortK: 'name', sortD: 1, ctx: null, screen: 'main', settings: null, drives: [], bmSel: 0, error: '', dismissed: {}, lost: null };
let seq = 0, rowsCache = { start: 0, rows: [] }, busy = false, again = false;

function hl(t) {
  const q = $('#q').value;
  if ($('#tre').classList.contains('on')) return esc(t);
  const w = q.split(/\s+/).map(x => x.replace(/^!/, '')).filter(x => x && !x.includes(':') && !x.includes('|')).map(x => x.replace(/[*?]/g, ''))
    .filter(Boolean).map(x => esc(x).replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  return w.length ? esc(t).replace(new RegExp('(' + w.join('|') + ')', 'gi'), '<mark>$1</mark>') : esc(t);
}
const extOf = r => r.is_dir ? 'fol' : (r.name.includes('.') ? r.name.split('.').pop().slice(0, 4).toLowerCase() : '');
const chip = r => `<span class="chip ${r.fs.toLowerCase() === 'exfat' ? 'exfat' : ''}"><i></i>${esc(r.drive)} <em>${esc(r.fs)}</em></span>`;

async function runSearch() {
  if (busy) { again = true; return; }
  busy = true;
  try {
    do {
      again = false;
      const my = ++seq;
      try {
        st.total = await inv('search', { q: $('#q').value, case: $('#tcase').classList.contains('on'), path: $('#tpath').classList.contains('on'), regex: $('#tre').classList.contains('on'), sort: st.sortK, desc: st.sortD < 0 });
        st.error = '';
      } catch (e) { st.error = String(e); }
      if (my === seq) { $('#sp').style.height = st.total * RH + 'px'; await renderRows(true); }
    } while (again);
  } finally { busy = false; }
  drawStatus();
}

async function renderRows(force) {
  const l = $('#list'), start = Math.max(0, Math.floor(l.scrollTop / RH) - 8), count = Math.ceil(l.clientHeight / RH) + 16;
  if (!force && rowsCache.start === start && rowsCache.n === count) return;
  const rows = st.total ? await inv('rows', { start, count }) : [];
  rowsCache = { start, rows, n: count };
  const el = $('#rows');
  el.style.top = start * RH + 'px';
  el.innerHTML = rows.map((r, k) => {
    const i = start + k, ext = extOf(r);
    return `<div class="row ${st.sel === i ? 'sel' : ''}" data-i="${i}"><div class="nm"><span class="ic ${ext}">${ext === 'fol' ? '' : esc(ext)}</span><span>${hl(r.name)}</span></div><div class="pa">${esc(r.path)}</div><div>${chip(r)}</div><div class="num sz">${kb(r.size)}</div><div class="dt">${fmtDate(r.mtime)}</div></div>`;
  }).join('');
  if (!st.total) el.innerHTML = `<div class="empty"><b>${$('#q').value ? 'No results for "' + esc($('#q').value) + '"' : 'Nothing indexed yet'}</b>${$('#q').value ? 'Check the spelling, or search by path. All connected drives were searched.' : 'Connect a drive or wait for indexing to start.'}</div>`;
  $('#cols').querySelectorAll('[data-sort]').forEach(e => e.textContent = e.textContent.replace(/ [▲▼]$/, '') + (e.dataset.sort === st.sortK ? (st.sortD > 0 ? ' ▲' : ' ▼') : ''));
}

function drawStatus() {
  const ds = st.drives.filter(d => d.state !== 'off'), on = ds.filter(d => d.connected);
  const idx = on.find(d => d.state === 'indexing'), lost = ds.filter(d => !d.connected);
  let live;
  if (idx) live = `<span class="live warn">Indexing ${esc(idx.id)} (${esc(idx.fs)})${idx.percent != null ? ' ' + idx.percent + '% <span class="prog"><b style="width:' + idx.percent + '%"></b></span>' : ' · ' + idx.files.toLocaleString() + ' files so far'} · results appear as the scan goes</span>`;
  else if (lost.length) live = `<span class="live warn">${on.length} drives indexed · ${lost.map(d => esc(d.id)).join(', ')} disconnected</span>`;
  else { const n = k => on.filter(d => d.fs.toLowerCase() === k).length; live = `<span class="live">Index live · ${on.length} drives (${n('ntfs')} NTFS, ${n('exfat')} exFAT${on.length - n('ntfs') - n('exfat') ? ', ' + (on.length - n('ntfs') - n('exfat')) + ' other' : ''})</span>`; }
  const r = st.sel != null && rowsCache.rows[st.sel - rowsCache.start];
  $('#stat').innerHTML = `<span>${st.total.toLocaleString()} objects</span>${r ? `<span>1 selected: ${esc(r.drive + ' ' + r.path + '\\' + r.name)}</span>` : ''}<span class="sp"></span>${live}`;
  const e = $('#err'); e.hidden = !st.error; e.textContent = st.error;
  // drive unplugged notice
  const gone = lost.find(d => !st.dismissed[d.key] && d.state === 'disconnected');
  $('#note').innerHTML = gone ? `<div class="toast">${esc(gone.id)} (${esc(gone.label || 'drive')}) was unplugged. Its results were removed and come back when it is reconnected.<button data-dismiss="${esc(gone.key)}">Dismiss</button></div>` : '';
}

async function poll() {
  const prev = JSON.stringify(st.drives.map(d => [d.key, d.state, d.files > 0 && d.state === 'indexing' ? d.percent : 0]));
  try { st.drives = await inv('statuses'); } catch (e) {}
  for (const d of st.drives) if (d.connected) delete st.dismissed[d.key];
  const now = JSON.stringify(st.drives.map(d => [d.key, d.state, d.files > 0 && d.state === 'indexing' ? d.percent : 0]));
  const scanning = st.drives.some(d => d.state === 'indexing');
  if (scanning || prev !== now) { if (st.screen === 'main') await runSearch(); else drawStatus(); if (st.screen === 'options') drawOv(); }
  drawStatus();
}

// ---- dialogs ----
function modal(title, body, foot) { $('#ov').className = 'show'; $('#ov').innerHTML = `<div class="dlg" style="min-width:420px"><div class="dh">${title}<span data-go="main">&#10005;</span></div><div class="db">${body}</div><div class="df">${foot}</div></div>`; }
function drawOv() {
  const ov = $('#ov');
  if (st.screen === 'options') {
    const s = st.settings;
    ov.className = 'show';
    ov.innerHTML = `<div class="dlg" style="width:800px"><div class="dh">Options · Indexes<span data-go="main">&#10005;</span></div><div class="db">
 <div class="chk" id="auto"><i class="${s.auto_include ? '' : 'off'}">${s.auto_include ? '&#10003;' : ''}</i>Automatically include new drives (removable disks, HDDs and SSDs)</div>
 <table><tr><th></th><th>Drive</th><th>Label</th><th>Type</th><th>File system</th><th>Index method</th><th>Files</th><th>Status</th></tr>
 ${st.drives.map(d => { const off = d.state === 'off' || !d.connected; const stt = d.state === 'off' ? '<span class="gone">● Off</span>' : !d.connected ? '<span class="gone">● Disconnected</span>' : d.state === 'indexing' ? `<span class="busy">● Indexing${d.percent != null ? ' ' + d.percent + '%' : ''}</span>` : '<span class="ok">● Up to date</span>';
   return `<tr class="${off ? 'off' : ''}"><td><div class="chk" style="margin:0" data-drive="${esc(d.key)}"><i class="${d.enabled ? '' : 'off'}">${d.enabled ? '&#10003;' : ''}</i></div></td><td>${esc(d.id)}</td><td>${esc(d.label)}</td><td>${d.removable ? 'Removable' : 'Fixed disk'}${d.total_bytes ? ' · ' + fmtBytes(d.total_bytes) : ''}</td><td><span class="fs ${d.fs.toLowerCase() === 'exfat' ? 'exfat' : ''}">${esc(d.fs)}</span></td><td>${esc(d.method)}</td><td>${d.connected ? d.files.toLocaleString() : '—'}</td><td>${stt}</td></tr>`; }).join('') || '<tr><td colspan="8" style="color:#7f869a">No drives found.</td></tr>'}</table>
 <div class="hint">exFAT has no change journal. Seekr keeps a saved index, watches the drive while it is connected, and re-checks changed folders when it is reconnected.</div></div>
 <div class="df"><button class="btn" data-act="rebuild">Rebuild Index</button><span style="flex:1"></span><button class="btn pri" data-go="main">OK</button></div></div>`;
  } else if (st.screen === 'bookmarks') {
    const list = st.settings.bookmarks, b = list[st.bmSel];
    ov.className = 'show';
    ov.innerHTML = `<div class="dlg"><div class="dh">Bookmarks<span data-go="main">&#10005;</span></div><div class="db"><div class="bmw">
 <div class="bml">${list.length ? list.map((x, i) => `<div class="${i === st.bmSel ? 'sel' : ''}" data-bm="${i}">${esc(x.name)}<small>${esc(x.query)}</small></div>`).join('') : '<div style="cursor:default;color:#7f869a;padding:40px 14px;text-align:center">No bookmarks yet.<br>Use Add to save the current search.</div>'}</div>
 <div><div class="fld"><label>Name</label><div>${b ? esc(b.name) : '&nbsp;'}</div></div><div class="fld"><label>Search</label><div>${b ? esc(b.query) : '&nbsp;'}</div></div></div></div></div>
 <div class="df"><button class="btn" data-go="main">Close</button><button class="btn" data-act="add">Add current search</button><button class="btn" data-act="del">Delete</button><button class="btn pri" data-act="goto">Go To</button></div></div>`;
  } else if (st.screen !== 'modal') ov.className = '';
}
async function saveBm() { await inv('set_bookmarks', { bookmarks: st.settings.bookmarks }); }

// ---- context menu ----
const CTX = ['Open', 'Open Path', 'Open With…', '—', 'Copy Full Path', 'Copy Name', 'Copy Path', '—', 'Add to Bookmarks', 'Properties', '—', 'Delete'];
function drawCtx() {
  const c = $('#ctx'); if (!st.ctx) { c.hidden = true; return; }
  c.hidden = false; c.style.left = st.ctx.x + 'px'; c.style.top = st.ctx.y + 'px';
  c.innerHTML = CTX.map(t => t === '—' ? '<hr>' : `<div data-ctx="${t}" class="${t === 'Delete' ? 'dn' : ''}">${t}${t === 'Open' ? '<b>Enter</b>' : t === 'Delete' ? '<b>Del</b>' : t === 'Properties' ? '<b>Alt+Enter</b>' : ''}</div>`).join('');
}
async function ctxAction(a) {
  const i = st.sel; if (i == null) return;
  const r = rowsCache.rows[i - rowsCache.start]; if (!r) return;
  const full = await inv('full_path', { row: i }).catch(() => null);
  const sep = full && full.includes('\\') ? '\\' : '/';
  try {
    if (a === 'Open') await inv('shell', { row: i, verb: 'open' });
    else if (a === 'Open Path') await inv('shell', { row: i, verb: 'path' });
    else if (a === 'Open With…') await inv('shell', { row: i, verb: 'openas' });
    else if (a === 'Properties') await inv('shell', { row: i, verb: 'properties' });
    else if (a === 'Copy Full Path') await navigator.clipboard.writeText(full);
    else if (a === 'Copy Name') await navigator.clipboard.writeText(r.name);
    else if (a === 'Copy Path') await navigator.clipboard.writeText(r.path);
    else if (a === 'Add to Bookmarks') { const q = $('#q').value; st.settings.bookmarks.push({ name: q || r.name, query: q }); await saveBm(); }
    else if (a === 'Delete') {
      st.screen = 'modal';
      modal('Delete', `<p>Move <b>${esc(r.name)}</b> to the Recycle Bin?</p><div class="hint">${esc(full || '')}</div>`, '<button class="btn" data-go="main">Cancel</button><button class="btn pri" data-act="confirmdel">Delete</button>');
      st.delRow = i;
    }
  } catch (e) { st.error = String(e); drawStatus(); }
}

// ---- events ----
document.addEventListener('click', async e => {
  const t = e.target;
  const g = t.closest('[data-go]'); if (g) { st.screen = g.dataset.go; st.ctx = null; if (st.screen === 'main') { $('#ov').className = ''; $('#ov').innerHTML = ''; } else { st.settings = await inv('get_settings'); st.drives = await inv('statuses'); drawOv(); } drawCtx(); return; }
  const m = t.closest('[data-menu]'); if (m) { return; }
  const so = t.closest('[data-sort]'); if (so) { st.sortD = st.sortK === so.dataset.sort ? -st.sortD : 1; st.sortK = so.dataset.sort; runSearch(); return; }
  const dm = t.closest('[data-dismiss]'); if (dm) { st.dismissed[dm.dataset.dismiss] = 1; drawStatus(); return; }
  const c = t.closest('[data-ctx]'); if (c) { const a = c.dataset.ctx; st.ctx = null; drawCtx(); ctxAction(a); return; }
  const dr = t.closest('[data-drive]'); if (dr) { const d = st.drives.find(x => x.key === dr.dataset.drive); await inv('set_drive_enabled', { key: d.key, on: !d.enabled }); setTimeout(async () => { st.drives = await inv('statuses'); drawOv(); }, 150); return; }
  if (t.closest('#auto')) { st.settings.auto_include = !st.settings.auto_include; await inv('set_auto_include', { on: st.settings.auto_include }); drawOv(); return; }
  const bm = t.closest('[data-bm]'); if (bm) { st.bmSel = +bm.dataset.bm; drawOv(); return; }
  const a = t.closest('[data-act]');
  if (a) {
    const k = a.dataset.act, list = st.settings.bookmarks;
    if (k === 'goto' && list[st.bmSel]) { $('#q').value = list[st.bmSel].query; st.screen = 'main'; drawOv(); $('#ov').innerHTML = ''; runSearch(); }
    else if (k === 'add') { list.push({ name: $('#q').value || 'Current search', query: $('#q').value }); st.bmSel = list.length - 1; await saveBm(); drawOv(); }
    else if (k === 'del' && list.length) { list.splice(st.bmSel, 1); st.bmSel = 0; await saveBm(); drawOv(); }
    else if (k === 'rebuild') { await inv('rebuild_index'); setTimeout(poll, 300); }
    else if (k === 'confirmdel') { try { await inv('delete_row', { row: st.delRow }); } catch (e) { st.error = String(e); } st.screen = 'main'; $('#ov').className = ''; $('#ov').innerHTML = ''; st.sel = null; runSearch(); }
    return;
  }
  const r = t.closest('.row'); if (r) { st.sel = +r.dataset.i; st.ctx = null; renderRows(true); drawCtx(); drawStatus(); return; }
  if (st.ctx && !t.closest('#ctx')) { st.ctx = null; drawCtx(); }
});
$('#list').addEventListener('contextmenu', e => {
  const r = e.target.closest('.row'); if (!r) return; e.preventDefault();
  st.sel = +r.dataset.i; st.ctx = { x: Math.min(e.clientX, innerWidth - 240), y: Math.min(e.clientY, innerHeight - 340) }; renderRows(true); drawCtx();
});
$('#list').addEventListener('dblclick', e => { const r = e.target.closest('.row'); if (r) { st.sel = +r.dataset.i; ctxAction('Open'); } });
$('#list').addEventListener('scroll', () => renderRows(false));
addEventListener('resize', () => renderRows(true));
$('#q').addEventListener('input', () => { st.ctx = null; drawCtx(); runSearch(); });
for (const id of ['#tcase', '#tpath', '#tre']) $(id).addEventListener('click', e => { e.currentTarget.classList.toggle('on'); runSearch(); });
addEventListener('keydown', e => {
  if (e.ctrlKey && e.key === 'f') { e.preventDefault(); $('#q').focus(); $('#q').select(); }
  else if (e.key === 'Escape') { if (st.screen !== 'main') { st.screen = 'main'; $('#ov').className = ''; $('#ov').innerHTML = ''; } st.ctx = null; drawCtx(); }
  else if (st.screen === 'main' && st.sel != null && document.activeElement !== $('#q')) {
    if (e.key === 'Enter' && e.altKey) ctxAction('Properties'); else if (e.key === 'Enter') ctxAction('Open'); else if (e.key === 'Delete') ctxAction('Delete');
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); st.sel = Math.max(0, Math.min(st.total - 1, st.sel + (e.key === 'ArrowDown' ? 1 : -1))); const l = $('#list'); if (st.sel * RH < l.scrollTop) l.scrollTop = st.sel * RH; else if ((st.sel + 1) * RH > l.scrollTop + l.clientHeight) l.scrollTop = (st.sel + 1) * RH - l.clientHeight; renderRows(true); drawStatus(); }
  } else if (e.key === 'ArrowDown' && document.activeElement === $('#q') && st.total) { st.sel = 0; $('#q').blur(); renderRows(true); }
});
const w = T.window.getCurrentWindow();
$('#wmin').onclick = () => w.minimize(); $('#wmax').onclick = () => w.toggleMaximize(); $('#wclose').onclick = () => w.close();
T.event.listen('open-screen', async ev => { st.screen = ev.payload; st.settings = await inv('get_settings'); st.drives = await inv('statuses'); drawOv(); });

(async () => {
  st.settings = await inv('get_settings');
  st.drives = await inv('statuses');
  await runSearch();
  setInterval(poll, 1000);
  $('#q').focus();
})();
