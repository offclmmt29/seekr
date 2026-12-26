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
  settings: { auto_include: true, bookmarks: [] }, drives: [], bmSel: 0, error: '', dismissed: {}, delRow: null,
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
      return `<div class="row ${st.sel === i ? 'sel' : ''}" data-i="${i}"><div class="nm"><span class="ic ${ext}">${ext === 'fol' ? '' : esc(ext)}</span><span>${mark(r.name)}</span></div><div class="pa">${esc(r.path)}</div><div>${chip(r)}</div><div class="num sz">${kb(r.size)}</div><div class="dt">${when(r.mtime)}</div></div>`;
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
  $('#stat').innerHTML = `<span>${st.total.toLocaleString()} objects</span>${sel ? `<span>1 selected: ${esc(sel.drive + ' ' + sel.path + '\\' + sel.name)}</span>` : ''}<span class="sp"></span>${live}`;
  const err = $('#err');
  err.hidden = !st.error;
  err.textContent = st.error;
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
    ov.innerHTML = `<div class="dlg" style="width:800px"><div class="dh">Options · Indexes<span data-go="main">&#10005;</span></div><div class="db">
 <div class="chk" id="auto"><i class="${s.auto_include ? '' : 'off'}">${s.auto_include ? '&#10003;' : ''}</i>Automatically include new drives (removable disks, HDDs and SSDs)</div>
 <table><tr><th></th><th>Drive</th><th>Label</th><th>Type</th><th>File system</th><th>Index method</th><th>Files</th><th>Status</th></tr>${rowsHtml}</table>
 <div class="hint">exFAT has no change journal. Seekr keeps a saved index, watches the drive while it is connected, and re-checks changed folders when it is reconnected.</div></div>
 <div class="df"><button class="btn" data-act="rebuild">Rebuild Index</button><span style="flex:1"></span><button class="btn pri" data-go="main">OK</button></div></div>`;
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
  if (name !== 'main') {
    st.settings = await call('get_settings');
    st.drives = await call('statuses');
  }
  drawOverlay();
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
  const go = t.closest('[data-go]');
  if (go) { await openScreen(go.dataset.go); return; }
  const sort = t.closest('[data-sort]');
  if (sort) { st.sortDir = st.sortKey === sort.dataset.sort ? -st.sortDir : 1; st.sortKey = sort.dataset.sort; runSearch(); return; }
  const dismiss = t.closest('[data-dismiss]');
  if (dismiss) { st.dismissed[dismiss.dataset.dismiss] = 1; drawStatus(); return; }
  const item = t.closest('[data-ctx]');
  if (item) { const a = item.dataset.ctx; st.ctx = null; drawContext(); doAction(a); return; }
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
  if (row) { st.sel = +row.dataset.i; st.ctx = null; drawRows(true); drawContext(); drawStatus(); return; }
  if (st.ctx && !t.closest('#ctx')) { st.ctx = null; drawContext(); }
});

$('#list').addEventListener('contextmenu', (e) => {
  const row = e.target.closest('.row');
  if (!row) return;
  e.preventDefault();
  st.sel = +row.dataset.i;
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
$('#q').addEventListener('input', () => { st.ctx = null; drawContext(); runSearch(); });
for (const id of ['#tcase', '#tpath', '#tre']) {
  $(id).addEventListener('click', (e) => { e.currentTarget.classList.toggle('on'); runSearch(); });
}

addEventListener('keydown', (e) => {
  const typing = document.activeElement === $('#q');
  if (e.ctrlKey && e.key === 'f') { e.preventDefault(); $('#q').focus(); $('#q').select(); }
  else if (e.key === 'Escape') { if (st.screen !== 'main') openScreen('main'); st.ctx = null; drawContext(); }
  else if (st.screen === 'main' && !typing && st.sel != null) {
    if (e.key === 'Enter' && e.altKey) doAction('Properties');
    else if (e.key === 'Enter') doAction('Open');
    else if (e.key === 'Delete') doAction('Delete');
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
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
  st.settings = await call('get_settings');
  st.drives = await call('statuses');
  await runSearch();
  setInterval(poll, 1000);
  $('#q').focus();
})();
