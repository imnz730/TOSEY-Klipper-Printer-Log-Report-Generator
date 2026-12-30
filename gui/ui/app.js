'use strict';
const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];

/** 建立元素:h('div', {class:'x', onclick:fn}, child…) */
function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k === 'checked' || k === 'disabled') el[k] = !!v;
    else if (v != null) el.setAttribute(k, v);
  }
  for (const k of kids.flat()) el.append(k instanceof Node ? k : document.createTextNode(k ?? ''));
  return el;
}

function toast(msg, kind = '') {
  const t = h('div', { class: kind }, msg);
  $('#toast').append(t);
  setTimeout(() => t.remove(), kind === 'err' ? 9000 : 4500);
}

/** 呼叫後端;失敗時顯示錯誤並回傳 undefined。 */
async function call(cmd, args, { quiet = false } = {}) {
  try { return await invoke(cmd, args); }
  catch (e) { if (!quiet) toast(String(e), 'err'); return undefined; }
}

const debounce = (fn, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; };

const state = { devices: [], catalog: null, files: [] };

// ───────────────────────── 分頁 ─────────────────────────
$$('nav button').forEach(b => b.addEventListener('click', () => {
  $$('nav button').forEach(x => x.classList.toggle('active', x === b));
  $$('.tab').forEach(t => t.classList.toggle('active', t.id === 'tab-' + b.dataset.tab));
  if (b.dataset.tab === 'report') { refreshReportOptions(); schedulePreview(); }
  if (b.dataset.tab === 'sync' && !state.files.length) refreshPicker();
}));

// ───────────────────────── 設備 ─────────────────────────
let editingId = null;

async function loadDevices() {
  state.devices = (await call('list_devices')) ?? [];
  const tb = $('#dev-rows');
  tb.replaceChildren(...state.devices.map(d => h('tr', {},
    h('td', {}, h('strong', {}, d.name)),
    h('td', {}, d.host),
    h('td', {}, String(d.moonraker_port)),
    h('td', {}, `${d.ssh_user}@:${d.ssh_port}`),
    h('td', { class: 'muted' }, d.note ?? ''),
    h('td', { style: 'white-space:nowrap' },
      h('button', { class: 'b sm', onclick: () => editDevice(d) }, '編輯'), ' ',
      h('button', { class: 'b sm', onclick: e => pingDevice(d, e.target) }, '測試連線'), ' ',
      h('button', { class: 'b sm danger', onclick: () => removeDevice(d) }, '刪除')))));
  $('#dev-empty').hidden = state.devices.length > 0;
  renderDeviceChecks('#s-devices', 's-dev', true);
  renderDeviceChecks('#r-devices', 'r-dev', false);
  $('#s-nodev').hidden = state.devices.length > 0;
}

function editDevice(d) {
  editingId = d.id;
  $('#d-name').value = d.name; $('#d-host').value = d.host;
  $('#d-mport').value = d.moonraker_port; $('#d-sport').value = d.ssh_port;
  $('#d-suser').value = d.ssh_user; $('#d-note').value = d.note ?? '';
  $('#dev-form-title').textContent = `編輯設備 #${d.id}`;
  $('#d-save').textContent = '儲存變更';
}

function clearDeviceForm() {
  editingId = null;
  for (const id of ['#d-name', '#d-host', '#d-note']) $(id).value = '';
  $('#d-mport').value = 80; $('#d-sport').value = 22; $('#d-suser').value = 'pi';
  $('#dev-form-title').textContent = '新增設備';
  $('#d-save').textContent = '新增';
}

$('#d-clear').addEventListener('click', clearDeviceForm);
$('#d-save').addEventListener('click', async () => {
  const device = {
    name: $('#d-name').value, host: $('#d-host').value,
    moonraker_port: +$('#d-mport').value, ssh_port: +$('#d-sport').value,
    ssh_user: $('#d-suser').value, note: $('#d-note').value || null,
  };
  const r = editingId == null
    ? await call('add_device', { device })
    : await call('update_device', { id: editingId, device });
  if (r) { toast(editingId == null ? '已新增設備' : '已更新設備', 'ok'); clearDeviceForm(); loadDevices(); }
});

async function pingDevice(d, btn) {
  btn.disabled = true; btn.textContent = '連線中…';
  const r = await call('ping_device', { id: d.id });
  btn.disabled = false; btn.textContent = '測試連線';
  if (r) toast(`${d.name}:${r}`, 'ok');
}

async function removeDevice(d) {
  if (!confirm(`確定刪除設備「${d.name}」?\n(已有列印紀錄的設備無法刪除)`)) return;
  if ((await call('remove_device', { id: d.id })) !== undefined) { toast('已刪除', 'ok'); loadDevices(); }
}

function renderDeviceChecks(sel, name, checkedByDefault) {
  const box = $(sel);
  const prev = new Set($$('input:checked', box).map(i => +i.value));
  const first = !box.dataset.init;
  box.dataset.init = '1';
  box.replaceChildren(...state.devices.map(d => h('label', {},
    h('input', { type: 'checkbox', name, value: d.id,
      checked: first ? checkedByDefault && state.devices.length === 1 : prev.has(d.id),
      onchange: () => { if (name === 'r-dev') { refreshReportOptions(); schedulePreview(); } else refreshPicker(); } }),
    d.name)));
}

// ───────────────────────── 同步 ─────────────────────────
const syncDeviceIds = () => $$('input[name=s-dev]:checked').map(i => +i.value);
const pickSync = new Set();

function updateSyncUi() {
  $('#s-gcode-warn').hidden = !$('#s-gcode').checked;
  $('#s-thumbs').disabled = !$('#s-files').checked;
  $('#s-gcode').disabled = !$('#s-files').checked;
  $('#s-scope').style.display = $('#s-files').checked ? '' : 'none';
}
['#s-files', '#s-gcode'].forEach(s => $(s).addEventListener('change', updateSyncUi));

/** 設備上的 G-code 清單:選了「一台」設備就直接向設備取得 (唯讀,一次請求,不下載檔案)。 */
let listSeq = 0;
async function refreshPicker() {
  const ids = syncDeviceIds();
  const box = $('#s-list'), status = $('#s-list-status');
  const seq = ++listSeq;
  pickSync.clear();
  if (ids.length !== 1) {
    state.files = [];
    box.replaceChildren(h('div', { class: 'muted', style: 'padding:.5rem' }, ids.length ? '清單一次只顯示一台設備,請只勾選一台' : '請在上方選擇一台設備'));
    $('#s-list-count').textContent = '—'; status.textContent = ''; return;
  }
  status.textContent = '向設備取得清單中…';
  box.replaceChildren(h('div', { class: 'muted', style: 'padding:.5rem' }, '載入中…'));
  const files = await call('fetch_device_files', { id: ids[0] });
  if (seq !== listSeq) return;
  if (!files) { state.files = []; box.replaceChildren(h('div', { class: 'warn', style: 'padding:.5rem' }, '無法取得清單 (設備未連線?)')); status.textContent = ''; $('#s-list-count').textContent = '—'; return; }
  state.files = files;
  state.filesDevice = ids[0];
  for (const [k, v] of detailsCache) if (!v.thumb && !v.meta) detailsCache.delete(k);   // 失敗的在重新整理時重試
  allQ = []; loadAll = null; updateLoadAllUi();
  status.textContent = `更新於 ${new Date().toLocaleTimeString()}`;
  renderPicker();
}

const STATE_TAG = { new: ['新檔', 'new'], changed: ['已變動', 'changed'], synced: ['已同步', 'synced'] };
const STATUS_ZH = { completed: '完成', cancelled: '取消', error: '錯誤', in_progress: '進行中', interrupted: '中斷', klippy_shutdown: '異常關機', klippy_disconnect: '斷線' };

const fmtTime = t => new Date(t * 1000).toLocaleString();
const fmtDur = s => { s = Math.round(s); const hh = Math.floor(s / 3600), mm = Math.floor(s % 3600 / 60); return hh ? `${hh}h ${String(mm).padStart(2, '0')}m` : `${mm}m`; };
const trim = (v, d) => String(+Number(v).toFixed(d));
const meta = k => f => f.meta?.[k];

/** 清單欄位:get 取排序/顯示用的值 (null = 未知,排序時一律排最後);fmt 轉成顯示文字。 */
const PCOLS = [
  { k: 'path', t: '檔名', get: f => f.path, cls: 'name' },
  { k: 'size', t: '大小', get: f => f.size, fmt: v => `${(v / 1048576).toFixed(1)} MB`, num: 1 },
  { k: 'modified', t: '修改時間', get: f => f.modified || null, fmt: fmtTime, num: 1 },
  { k: 'state', t: '狀態', get: f => ({ new: 0, changed: 1, synced: 2 })[f.state], tag: 1 },
  { k: 'est', t: '預估時間', get: meta('estimated_time'), fmt: fmtDur, num: 1 },
  { k: 'ftype', t: '耗材種類', get: meta('filament_type') },
  { k: 'fname', t: '耗材名稱', get: meta('filament_name') },
  { k: 'flen', t: '耗材長度 (m)', get: meta('filament_length_m'), fmt: v => v.toFixed(1), num: 1 },
  { k: 'fwt', t: '耗材重量 (g)', get: meta('filament_weight_g'), fmt: v => v.toFixed(1), num: 1 },
  { k: 'lh', t: '層高', get: meta('layer_height'), fmt: v => trim(v, 3), num: 1 },
  { k: 'flh', t: '首層層高', get: meta('first_layer_height'), fmt: v => trim(v, 3), num: 1 },
  { k: 'nozzle', t: '噴嘴', get: meta('nozzle_diameter'), fmt: v => trim(v, 2), num: 1 },
  { k: 'layers', t: '層數', get: meta('layer_count'), num: 1 },
  { k: 'oh', t: '物件高 (mm)', get: meta('object_height'), fmt: v => trim(v, 1), num: 1 },
  { k: 'bed', t: '首層床溫', get: meta('bed_temp'), fmt: v => `${trim(v, 0)}°C`, num: 1 },
  { k: 'ext', t: '首層噴頭溫', get: meta('extruder_temp'), fmt: v => `${trim(v, 0)}°C`, num: 1 },
  { k: 'slicer', t: '切片軟體', get: meta('slicer') },
  { k: 'prints', t: '列印次數', get: f => f.prints, num: 1 },
  { k: 'done', t: '完成次數', get: f => f.completed, num: 1 },
  { k: 'lastp', t: '最近列印', get: f => f.last_print, fmt: fmtTime, num: 1 },
  { k: 'lasts', t: '最近結果', get: f => f.last_status, fmt: v => STATUS_ZH[v] ?? v },
  { k: 'gcode', t: 'G-code', get: f => (f.has_gcode ? 1 : 0), fmt: v => (v ? '已下載' : '—') },
];
const listSort = { k: 'path', dir: 1 };
const isBlank = v => v == null || v === '';

function sortedFiles() {
  const q = $('#s-list-filter').value.trim().toLowerCase();
  const col = PCOLS.find(c => c.k === listSort.k) ?? PCOLS[0];
  const coll = new Intl.Collator('zh-Hant', { numeric: true, sensitivity: 'base' });
  return state.files.filter(f => !q || f.path.toLowerCase().includes(q)).sort((a, b) => {
    const x = col.get(a), y = col.get(b), bx = isBlank(x), by = isBlank(y);
    if (bx !== by) return bx ? 1 : -1;                                   // 未知值永遠排最後
    const r = bx ? 0 : (typeof x === 'number' && typeof y === 'number' ? x - y : coll.compare(String(x), String(y)));
    return r * listSort.dir || coll.compare(a.path, b.path);
  });
}
const visibleFiles = () => rowEls.map(r => r.f);

/** 縮圖與中繼資料:只在列捲進可視範圍時才載入,一次一個請求 (已同步的讀本機,其餘向設備唯讀取得)。 */
const detailsCache = new Map();         // key → {thumb, meta};thumb '' = 沒有縮圖或取得失敗
let thumbObserver = null, visQ = [], allQ = [], detailBusy = false, loadAll = null;
let rowEls = [], rowByPath = new Map(), anchor = -1;
const detailKey = f => `${state.filesDevice}|${f.path}|${f.size}|${f.modified}`;
const thumbNode = url => (url ? h('img', { src: url, alt: '' }) : h('span', { class: 'ph' }, ''));

function applyCached(f) {
  const c = detailsCache.get(detailKey(f));
  if (c?.meta) f.meta = c.meta;
  return c;
}

function cellText(col, f) {
  const v = col.get(f);
  if (isBlank(v)) return '—';
  return col.fmt ? col.fmt(v) : String(v);
}

function fillRow(r) {
  const f = r.f, c = applyCached(f);
  for (const col of PCOLS) {
    const td = r.cells[col.k];
    if (col.tag) { const [txt, cls] = STATE_TAG[f.state]; td.replaceChildren(h('span', { class: `tag ${cls}` }, txt)); }
    else td.textContent = cellText(col, f);
  }
  if (c) r.thumb.replaceChildren(thumbNode(c.thumb));
}

async function pumpDetails() {
  if (detailBusy) return;
  detailBusy = true;
  while (visQ.length || allQ.length) {
    const fromAll = !visQ.length;
    const f = fromAll ? allQ.shift() : visQ.shift();
    const r = rowByPath.get(f.path);
    f._queued = false;
    if (f._seq !== listSeq) continue;                                  // 清單已換掉
    if (!fromAll && !r?.tr.isConnected) continue;                      // 捲走了就不載
    if (detailsCache.has(detailKey(f))) continue;
    const d = await call('file_details', { id: state.filesDevice, path: f.path, state: f.state }, { quiet: true });
    if (f._seq !== listSeq) continue;
    detailsCache.set(detailKey(f), { thumb: d?.thumb || '', meta: d?.meta ?? null });
    const cur = rowByPath.get(f.path);
    if (cur) fillRow(cur);                                             // 原地更新,不重排 (避免列在眼前跳動)
    if (loadAll) { loadAll.done += 1; updateLoadAllUi(); }
  }
  detailBusy = false;
  if (loadAll && loadAll.done >= loadAll.total) finishLoadAll();
}
function enqueue(f, all) {
  if (f._queued || detailsCache.has(detailKey(f))) return;
  f._queued = true; f._seq = listSeq;
  (all ? allQ : visQ).push(f);
  pumpDetails();
}

function updateLoadAllUi() {
  const b = $('#s-list-details');
  b.textContent = loadAll ? `停止載入 (${loadAll.done}/${loadAll.total})` : '載入全部詳細資料';
}
function finishLoadAll() { loadAll = null; updateLoadAllUi(); renderPicker(); }   // 全部補齊後重排,排序才準
$('#s-list-details').addEventListener('click', () => {
  if (loadAll) { allQ.forEach(f => { f._queued = false; }); allQ = []; loadAll = null; updateLoadAllUi(); renderPicker(); return; }
  const todo = state.files.filter(f => !detailsCache.has(detailKey(f)) && (f.state !== 'synced' || !f.meta));
  if (!todo.length) { toast('所有檔案的詳細資料都已載入', 'ok'); return; }
  loadAll = { total: todo.length, done: 0 };
  updateLoadAllUi();
  todo.forEach(f => enqueue(f, true));
});

/** 勾選:點整列切換;按住 Shift 連到上次點的那一列 (範圍選取);Ctrl+A 全選顯示中。 */
function setChecks() {
  let on = 0;
  rowEls.forEach(r => { const s = pickSync.has(r.f.path); on += s; r.cb.checked = s; r.tr.classList.toggle('sel', s); });
  const hc = $('#s-hcb');
  if (hc) { hc.checked = rowEls.length > 0 && on === rowEls.length; hc.indeterminate = on > 0 && on < rowEls.length; }
  renderPickCount();
}
function onPick(i, e) {
  if (e.shiftKey && anchor >= 0 && anchor < rowEls.length) {
    const target = pickSync.has(rowEls[anchor].f.path);
    const [a, b] = i < anchor ? [i, anchor] : [anchor, i];
    for (let j = a; j <= b; j++) target ? pickSync.add(rowEls[j].f.path) : pickSync.delete(rowEls[j].f.path);
  } else {
    const p = rowEls[i].f.path;
    pickSync.has(p) ? pickSync.delete(p) : pickSync.add(p);
    anchor = i;
  }
  setChecks();
}
const setAllVisible = on => { rowEls.forEach(r => on ? pickSync.add(r.f.path) : pickSync.delete(r.f.path)); setChecks(); };

function renderPicker() {
  thumbObserver?.disconnect();
  visQ.forEach(f => { f._queued = false; }); visQ = [];
  thumbObserver = new IntersectionObserver(es => es.forEach(e => {
    if (e.isIntersecting) { thumbObserver.unobserve(e.target); e.target._load?.(); }
  }), { root: $('#s-list'), rootMargin: '120px' });
  rowEls = []; rowByPath = new Map(); anchor = -1;
  const files = sortedFiles();
  const body = files.map((f, i) => {
    const r = { f, cells: {}, thumb: h('td', { class: 'pthumb' }) };
    r.cb = h('input', { type: 'checkbox' });
    r.tr = h('tr', { onclick: e => onPick(i, e), onmousedown: e => { if (e.shiftKey) e.preventDefault(); } },
      h('td', { style: 'width:1.6rem' }, r.cb), r.thumb,
      PCOLS.map(c => (r.cells[c.k] = h('td', { class: [c.num && 'num', c.cls].filter(Boolean).join(' ') || null }))));
    r.thumb._load = () => enqueue(f, false);
    fillRow(r);
    if (!detailsCache.has(detailKey(f))) thumbObserver.observe(r.thumb);
    rowEls.push(r); rowByPath.set(f.path, r);
    return r.tr;
  });
  const head = h('tr', {},
    h('th', {}, h('input', { type: 'checkbox', id: 's-hcb', title: '全選 / 全不選 (顯示中)', onchange: e => setAllVisible(e.target.checked) })),
    h('th', {}, '縮圖'),
    PCOLS.map(c => h('th', { class: `sortable${c.num ? ' num' : ''}`, title: '點擊排序',
      onclick: () => { listSort.dir = listSort.k === c.k ? -listSort.dir : 1; listSort.k = c.k; renderPicker(); } },
      c.t, h('span', { class: 'arrow' }, listSort.k === c.k ? (listSort.dir > 0 ? ' ▲' : ' ▼') : ''))));
  $('#s-list').replaceChildren(files.length
    ? h('table', {}, h('thead', {}, head), h('tbody', {}, body))
    : h('div', { class: 'muted', style: 'padding:.5rem' }, state.files.length ? '沒有符合篩選的檔案' : '設備上沒有 G-code 檔案'));
  setChecks();
}
function renderPickCount() {
  const n = state.files.length;
  $('#s-list-count').textContent = pickSync.size ? `共 ${n} 個,已勾選 ${pickSync.size}` : `共 ${n} 個`;
}
$('#s-list-filter').addEventListener('input', renderPicker);
$('#s-list-all').addEventListener('click', () => setAllVisible(true));
$('#s-list-none').addEventListener('click', () => { pickSync.clear(); setChecks(); });
$('#s-list').addEventListener('keydown', e => { if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') { e.preventDefault(); setAllVisible(true); } });
$('#s-list-refresh').addEventListener('click', refreshPicker);

function logLine(text, cls = '') {
  const log = $('#log');
  log.append(h('div', { class: cls }, text));
  log.scrollTop = log.scrollHeight;
}

function setSyncing(on) {
  $('#s-start').disabled = on;
  $('#s-cancel').disabled = !on;
  $('#s-status').textContent = on ? '同步中…' : '';
}

/** 列印中警告:回傳 true = 強制同步。強制按鈕倒數 3 秒後才啟用;中止 (按鈕 / Esc / 點背景) 隨時有效。 */
function busyDialog(names) {
  const modal = $('#busy-modal'), force = $('#busy-force'), abort = $('#busy-abort');
  $('#busy-list').replaceChildren(...names.map(n => h('li', {}, n)));
  modal.hidden = false; abort.focus();
  let left = 3;
  force.disabled = true; force.textContent = `強制同步 (${left})`;
  return new Promise(resolve => {
    const timer = setInterval(() => {
      left -= 1;
      if (left > 0) force.textContent = `強制同步 (${left})`;
      else { clearInterval(timer); force.disabled = false; force.textContent = '強制同步'; }
    }, 1000);
    const done = v => {
      clearInterval(timer); modal.hidden = true;
      force.onclick = abort.onclick = modal.onclick = null; document.removeEventListener('keydown', onKey);
      resolve(v);
    };
    const onKey = e => { if (e.key === 'Escape') done(false); };
    document.addEventListener('keydown', onKey);
    abort.onclick = () => done(false);
    force.onclick = () => { if (!force.disabled) done(true); };
    modal.onclick = e => { if (e.target === modal) done(false); };
  });
}

$('#s-start').addEventListener('click', async () => {
  const req = {
    device_ids: syncDeviceIds(),
    history: $('#s-history').checked,
    files: $('#s-files').checked,
    thumbnails: $('#s-thumbs').checked,
    gcode: $('#s-files').checked && $('#s-gcode').checked,
    file_paths: [...pickSync],
    contains: $('#s-contains').value.trim() || null,
    force: false,
    interval_ms: Math.max(0, +$('#s-interval').value || 0),
    max_kib_per_sec: Math.max(0, +$('#s-rate').value || 0),
  };
  if (req.gcode && !confirm('將連同 G-code 檔案本體一起下載,會增加設備負擔。\n確定要開始嗎?')) return;
  // 正在列印?先警告;「強制同步」按鈕倒數 3 秒後才可按,「中止」隨時可按。
  const busy = await call('check_busy', { ids: req.device_ids });
  if (busy === undefined) return;
  if (busy.length) {
    if (!(await busyDialog(busy.map(b => b.name)))) { toast('已中止同步', ''); return; }
    req.force = true;
  }
  $('#log').replaceChildren(); $('#s-bar').style.width = '0'; $('#s-now').textContent = '';
  setSyncing(true);
  if ((await call('start_sync', { req })) === undefined && (await call('is_syncing', {}, { quiet: true })) !== true) setSyncing(false);
});
$('#s-cancel').addEventListener('click', () => call('cancel_sync'));

T.event.listen('sync-event', ({ payload: p }) => {
  if (p.fraction != null) $('#s-bar').style.width = `${Math.round(p.fraction * 100)}%`;
  switch (p.kind) {
    case 'log': logLine(p.text, p.text.includes('✗') ? 'err' : ''); break;
    case 'progress': $('#s-now').textContent = p.text; break;
    case 'done': logLine('✔ ' + p.text); $('#s-now').textContent = ''; setSyncing(false); toast(p.text, 'ok'); loadAfterSync(); break;
    case 'error': logLine('✗ ' + p.text, 'err'); $('#s-now').textContent = ''; setSyncing(false); toast(p.text, 'err'); loadAfterSync(); break;
    case 'cancelled': logLine(p.text); $('#s-now').textContent = ''; setSyncing(false); loadAfterSync(); break;
  }
});
const loadAfterSync = () => { refreshPicker(); refreshReportOptions(); };

// ───────────────────────── 報告 ─────────────────────────
/** 可勾選、可用 ↑↓ 調整順序的清單。 */
function orderedList(sel, items, onChange) {
  const el = $(sel);
  function render() {
    el.replaceChildren(...items.map((it, i) => h('div', { class: 'orow' },
      h('label', {}, h('input', { type: 'checkbox', checked: it.checked, onchange: e => { it.checked = e.target.checked; onChange(); } }), it.label),
      h('span', { class: 'mv' },
        h('button', { title: '上移', onclick: () => move(i, -1) }, '↑'),
        h('button', { title: '下移', onclick: () => move(i, 1) }, '↓')))));
  }
  function move(i, d) {
    const j = i + d; if (j < 0 || j >= items.length) return;
    [items[i], items[j]] = [items[j], items[i]]; render(); onChange();
  }
  render();
  return {
    keys: () => items.filter(i => i.checked).map(i => i.key),
    setKeys(keys) {
      const set = new Set(keys);
      const chosen = keys.map(k => items.find(i => i.key === k)).filter(Boolean);
      const rest = items.filter(i => !set.has(i.key));
      items.splice(0, items.length, ...chosen, ...rest);
      items.forEach(i => (i.checked = set.has(i.key)));
      render();
    },
  };
}

let colList, secList;
const pickReport = new Set();
let reportFiles = [];

async function initReport() {
  state.catalog = await call('catalog');
  if (!state.catalog) return;
  const defCols = new Set(state.catalog.default_columns);
  colList = orderedList('#r-columns',
    [...state.catalog.default_columns.map(k => state.catalog.fields.find(f => f.key === k)),
     ...state.catalog.fields.filter(f => !defCols.has(f.key))]
      .map(f => ({ key: f.key, label: f.label, checked: defCols.has(f.key) })), schedulePreview);
  const defSec = new Set(['summary', 'status_breakdown', 'jobs_table']);
  secList = orderedList('#r-sections',
    state.catalog.sections.map(([key, label]) => ({ key, label, checked: defSec.has(key) })), schedulePreview);
}

const reportDeviceIds = () => $$('input[name=r-dev]:checked').map(i => +i.value);

async function refreshReportOptions() {
  const opts = await call('report_options', { ids: reportDeviceIds() }, { quiet: true });
  if (!opts) return;
  const prev = new Set($$('input[name=r-st]:checked').map(i => i.value));
  $('#r-statuses').replaceChildren(...opts.statuses.map(s => h('label', {},
    h('input', { type: 'checkbox', name: 'r-st', value: s, checked: prev.has(s), onchange: schedulePreview }), s)));
  reportFiles = opts.filenames;
  for (const p of [...pickReport]) if (!reportFiles.includes(p)) pickReport.delete(p);
  renderReportPicker();
}

function renderReportPicker() {
  const q = $('#r-pick-filter').value.trim().toLowerCase();
  const rows = reportFiles.filter(f => !q || f.toLowerCase().includes(q));
  $('#r-pick-list').replaceChildren(...(rows.length ? rows : [null]).map(f => f === null
    ? h('span', { class: 'muted' }, '沒有資料')
    : h('label', {}, h('input', { type: 'checkbox', checked: pickReport.has(f),
        onchange: e => { e.target.checked ? pickReport.add(f) : pickReport.delete(f); renderReportPickCount(); schedulePreview(); } }), f)));
  renderReportPickCount();
}
const renderReportPickCount = () => { $('#r-pick-count').textContent = pickReport.size ? `已指定 ${pickReport.size} 個` : '未指定'; };
$('#r-pick-filter').addEventListener('input', renderReportPicker);
$('#r-pick-all').addEventListener('click', () => {
  const q = $('#r-pick-filter').value.trim().toLowerCase();
  reportFiles.filter(f => !q || f.toLowerCase().includes(q)).forEach(f => pickReport.add(f));
  renderReportPicker(); schedulePreview();
});
$('#r-pick-none').addEventListener('click', () => { pickReport.clear(); renderReportPicker(); schedulePreview(); });

/** 日期欄位 (本地日期) → Unix 秒;`plusDays` 讓「迄日(含)」變成隔天 0 點 (不含上界)。 */
function dateToTs(s, plusDays = 0) {
  if (!s) return null;
  const [y, m, d] = s.split('-').map(Number);
  return new Date(y, m - 1, d + plusDays).getTime() / 1000;
}
function tsToDate(ts) {
  if (ts == null) return '';
  const d = new Date(ts * 1000), p = n => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

function buildSpec() {
  return {
    title: $('#r-title').value || '列印報告',
    notes: $('#r-notes').value,
    device_ids: reportDeviceIds(),
    from: dateToTs($('#r-from').value),
    to: dateToTs($('#r-to').value, 1),
    statuses: $$('input[name=r-st]:checked').map(i => i.value),
    filenames: [...pickReport],
    filename_contains: $('#r-contains').value.trim() || null,
    columns: colList ? colList.keys() : [],
    sections: secList ? secList.keys() : [],
    utc_offset_minutes: -new Date().getTimezoneOffset(),
  };
}

function applySpec(s) {
  $('#r-title').value = s.title ?? ''; $('#r-notes').value = s.notes ?? '';
  const ids = new Set(s.device_ids ?? []);
  $$('input[name=r-dev]').forEach(i => (i.checked = ids.has(+i.value)));
  $('#r-from').value = tsToDate(s.from);
  $('#r-to').value = s.to != null ? tsToDate(s.to - 86400) : '';
  $('#r-contains').value = s.filename_contains ?? '';
  pickReport.clear(); (s.filenames ?? []).forEach(f => pickReport.add(f));
  colList.setKeys(s.columns ?? []); secList.setKeys(s.sections ?? []);
  refreshReportOptions().then(() => {
    const st = new Set(s.statuses ?? []);
    $$('input[name=r-st]').forEach(i => (i.checked = st.has(i.value)));
    schedulePreview();
  });
}

let previewSeq = 0;
async function preview() {
  const seq = ++previewSeq;
  const spec = buildSpec();
  if (!spec.columns.length && spec.sections.includes('jobs_table')) {
    $('#r-info').textContent = '明細表至少需要一個欄位'; return;
  }
  const r = await call('preview_report', { spec });
  if (seq !== previewSeq || !r) return;
  $('#r-frame').srcdoc = r.html;
  $('#r-info').textContent = `${r.jobs} 筆工作 · 資料來源:${r.devices.join('、') || '無'}`;
}
const schedulePreview = debounce(preview, 350);

['#r-title', '#r-notes', '#r-from', '#r-to', '#r-contains'].forEach(s => $(s).addEventListener('input', schedulePreview));

$$('[data-range]').forEach(b => b.addEventListener('click', () => {
  const now = new Date(), fmt = tsToDate;
  const t = d => d.getTime() / 1000;
  const r = b.dataset.range;
  if (r === 'all') { $('#r-from').value = ''; $('#r-to').value = ''; }
  if (r === 'month') { $('#r-from').value = fmt(t(new Date(now.getFullYear(), now.getMonth(), 1))); $('#r-to').value = fmt(t(now)); }
  if (r === 'lastmonth') {
    $('#r-from').value = fmt(t(new Date(now.getFullYear(), now.getMonth() - 1, 1)));
    $('#r-to').value = fmt(t(new Date(now.getFullYear(), now.getMonth(), 0)));
  }
  if (r === '30') { $('#r-from').value = fmt(t(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 29))); $('#r-to').value = fmt(t(now)); }
  schedulePreview();
}));

const FILTERS = {
  html: { name: 'HTML 報告', extensions: ['html'] },
  xlsx: { name: 'Excel (LibreOffice / Excel)', extensions: ['xlsx'] },
  pdf: { name: 'PDF', extensions: ['pdf'] },
};
$$('[data-export]').forEach(b => b.addEventListener('click', async () => {
  const fmt = b.dataset.export, spec = buildSpec();
  const safe = (spec.title || '報告').replace(/[\\/:*?"<>|]/g, '_');
  const path = await T.dialog.save({ defaultPath: `${safe}.${fmt}`, filters: [FILTERS[fmt]] });
  if (!path) return;
  const label = b.textContent;
  $$('[data-export]').forEach(x => (x.disabled = true)); b.textContent = '輸出中…';
  const msg = await call('export_report', { spec, path });
  $$('[data-export]').forEach(x => (x.disabled = false)); b.textContent = label;
  if (msg) toast(msg, 'ok');
}));

$('#r-save').addEventListener('click', async () => {
  const path = await T.dialog.save({ defaultPath: '報告設定.json', filters: [{ name: '報告設定', extensions: ['json'] }] });
  if (path && (await call('save_spec', { spec: buildSpec(), path })) !== undefined) toast('已儲存報告設定', 'ok');
});
$('#r-load').addEventListener('click', async () => {
  const path = await T.dialog.open({ multiple: false, filters: [{ name: '報告設定', extensions: ['json'] }] });
  if (!path) return;
  const spec = await call('load_spec', { path });
  if (spec) { applySpec(spec); toast('已載入報告設定', 'ok'); }
});

// ───────────────────────── 啟動 ─────────────────────────
(async function main() {
  const info = await call('get_info');
  if (info) {
    $('#datadir').textContent = `資料目錄:${info.data_dir}`;
    if (!info.browser) toast('找不到 Edge/Chrome:無法輸出 PDF (HTML 與 Excel 不受影響)', 'err');
  }
  await initReport();
  await loadDevices();
  updateSyncUi();
  refreshPicker();
  if (await call('is_syncing', {}, { quiet: true })) setSyncing(true);
})();
