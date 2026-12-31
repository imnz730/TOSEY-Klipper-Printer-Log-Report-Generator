'use strict';
const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];
const NS = 'http://www.w3.org/2000/svg';
const PROPS = new Set(['checked', 'disabled', 'selected', 'hidden', 'open', 'value', 'indeterminate', 'draggable', 'tabIndex', 'readOnly', 'type']);

/** 建立元素:h('div', {class:'x', onclick:fn}, child…);子節點可為字串 / Node / 陣列,null 與 false 會被略過。 */
function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs ?? {})) {
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k === 'class') el.className = v || '';
    else if (k === 'style' && v && typeof v === 'object') Object.assign(el.style, v);
    else if (PROPS.has(k)) el[k] = v;
    else if (v != null && v !== false) el.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat(Infinity)) if (k != null && k !== false) el.append(k instanceof Node ? k : document.createTextNode(k));
  return el;
}
/** 圖示 (index.html 裡的 SVG sprite) */
function ic(name, cls = '') {
  const s = document.createElementNS(NS, 'svg');
  s.setAttribute('class', `i ${cls}`.trim());
  const u = document.createElementNS(NS, 'use');
  u.setAttribute('href', `#i-${name}`);
  s.append(u);
  return s;
}

const debounce = (fn, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; };
const store = {
  get(k, d) { try { const v = localStorage.getItem('ke.' + k); return v == null ? d : JSON.parse(v); } catch { return d; } },
  set(k, v) { try { localStorage.setItem('ke.' + k, JSON.stringify(v)); } catch { /* 無痕或停用時略過 */ } },
};

/** 呼叫後端;失敗時顯示錯誤並回傳 undefined。 */
async function call(cmd, args, { quiet = false } = {}) {
  try { return await invoke(cmd, args); }
  catch (e) { if (!quiet) toast(String(e), 'err'); return undefined; }
}

function toast(msg, kind = 'info') {
  if (kind === '') kind = 'info';
  const icon = kind === 'ok' ? 'check-circle' : kind === 'err' ? 'x-circle' : 'info';
  const t = h('div', { class: `toast ${kind}`, role: kind === 'err' ? 'alert' : 'status' },
    ic(icon), h('div', { style: { flex: 1 } }, msg),
    h('button', { class: 'x', title: '關閉', onclick: () => t.remove() }, ic('x', 'sm')));
  $('#toasts').append(t);
  setTimeout(() => t.remove(), kind === 'err' ? 9000 : 4500);
}

// ───────────────────────── 格式 ─────────────────────────
const dtf = new Intl.DateTimeFormat('zh-TW', { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false });
const fmtTime = t => dtf.format(new Date(t * 1000)).replace(/\//g, '-');
const fmtDur = s => { s = Math.round(s); const hh = Math.floor(s / 3600), mm = Math.floor(s % 3600 / 60); return hh ? `${hh}h ${String(mm).padStart(2, '0')}m` : `${mm}m`; };
const trim = (v, d) => String(+Number(v).toFixed(d));
const sqlUtc = s => Date.parse(s.replace(' ', 'T') + 'Z') / 1000;
function ago(ts) {
  const s = Date.now() / 1000 - ts;
  if (s < 45) return '剛剛';
  if (s < 3600) return `${Math.round(s / 60)} 分鐘前`;
  if (s < 86400) return `${Math.round(s / 3600)} 小時前`;
  if (s < 86400 * 30) return `${Math.round(s / 86400)} 天前`;
  return fmtTime(ts).slice(0, 10);
}
const STATUS_ZH = { completed: '完成', cancelled: '取消', error: '錯誤', in_progress: '進行中', interrupted: '中斷', klippy_shutdown: '異常關機', klippy_disconnect: '斷線' };
const PRINT_ZH = { standby: '待機', printing: '列印中', paused: '暫停中', complete: '已完成', cancelled: '已取消', error: '錯誤' };

// ───────────────────────── 對話框 / 抽屜 ─────────────────────────
const layers = [];   // 開啟中的對話框/抽屜 (最上層優先吃 Esc)
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && layers.length) { e.stopPropagation(); layers[layers.length - 1].dismiss(); }
}, true);

function openLayer({ node, scrim = true, dismissible = true, onClose }) {
  const prev = document.activeElement;
  const layer = { dismiss() { if (dismissible) layer.close(undefined); }, close(v) {
    const i = layers.indexOf(layer); if (i >= 0) layers.splice(i, 1);
    node.remove(); scrimEl?.remove(); prev?.focus?.(); onClose?.(v);
  } };
  const scrimEl = scrim ? h('div', { class: 'scrim', onclick: () => layer.dismiss() }) : null;
  if (scrimEl) $('#layer').append(scrimEl);
  $('#layer').append(node);
  layers.push(layer);
  return layer;
}

/** 通用對話框。回傳 {result: Promise, close, el, buttons};result 為被按下按鈕的 value,關閉 (Esc / 點背景) 為 undefined。 */
function openDialog({ title, tone, icon = 'info', body, actions = [], wide = false, dismissible = true }) {
  let resolve; const result = new Promise(r => (resolve = r));
  const buttons = actions.map(a => h('button', { class: `btn ${a.kind || ''}`, disabled: !!a.disabled, onclick: () => layer.close(a.value) }, a.label));
  const dlg = h('div', { class: `dialog${wide ? ' wide' : ''}`, role: 'dialog', 'aria-modal': 'true', 'aria-label': title },
    h('header', {}, tone ? h('div', { class: `tone ${tone}` }, ic(icon)) : null, h('h2', {}, title),
      dismissible ? h('button', { class: 'btn ghost icon sm', title: '關閉', onclick: () => layer.close(undefined) }, ic('x', 'sm')) : null),
    h('div', { class: 'body' }, body),
    actions.length ? h('footer', {}, buttons) : null);
  const wrap = h('div', { class: 'dialog-wrap' }, dlg);
  const layer = openLayer({ node: wrap, scrim: true, dismissible, onClose: resolve });
  wrap.addEventListener('mousedown', e => { if (e.target === wrap) layer.dismiss(); });
  (buttons.find((b, i) => actions[i].autofocus) ?? buttons.find(b => !b.disabled))?.focus();
  return { result, close: layer.close, el: dlg, buttons };
}

async function confirmDialog({ title, body, ok = '確定', cancel = '取消', tone = 'warn', danger = false, icon }) {
  const d = openDialog({
    title, tone, icon: icon ?? (tone === 'bad' ? 'trash' : 'alert'), body: typeof body === 'string' ? h('p', {}, body) : body,
    actions: [{ label: cancel, value: false, autofocus: true }, { label: ok, value: true, kind: danger ? 'danger solid' : 'primary' }],
  });
  return (await d.result) === true;
}

function openDrawer({ title, body, footer }) {
  const drawer = h('aside', { class: 'drawer', role: 'dialog', 'aria-modal': 'true', 'aria-label': title },
    h('header', {}, h('h2', {}, title), h('button', { class: 'btn ghost icon sm', title: '關閉', onclick: () => layer.close() }, ic('x', 'sm'))),
    h('div', { class: 'body' }, body), footer ? h('footer', {}, footer) : null);
  const layer = openLayer({ node: drawer });
  return { close: layer.close, el: drawer };
}

// ───────────────────────── 全域狀態 / 導覽 ─────────────────────────
const S = { devices: [], overview: new Map(), status: new Map(), syncing: false, info: null };

function goto(page, ctx = {}) {
  $$('#nav button').forEach(b => b.classList.toggle('active', b.dataset.page === page));
  $$('.page').forEach(p => p.classList.toggle('active', p.id === `page-${page}`));
  if (page === 'home') renderHomeProgress();
  if (page === 'sync') syncShow(ctx);
  if (page === 'report') reportShow(ctx);
}
$$('#nav button').forEach(b => b.addEventListener('click', () => goto(b.dataset.page)));

// ═════════════════════════ 首頁 / 教學 ═════════════════════════
document.addEventListener('click', e => {
  const g = e.target.closest('[data-goto]'); if (g) { goto(g.dataset.goto); return; }
  const s = e.target.closest('[data-scroll]'); if (!s) return;
  const t = document.getElementById(s.dataset.scroll), body = $('#home-body');
  if (t && body) body.scrollTo({ top: t.offsetTop - body.offsetTop - 8, behavior: 'smooth' });
});
function updateToc() {
  const body = $('#home-body'); if (!body) return;
  const ids = $$('#toc a').map(a => a.dataset.scroll), top = body.getBoundingClientRect().top + 40;
  let cur = ids[0];
  for (const id of ids) { const el = document.getElementById(id); if (el && el.getBoundingClientRect().top <= top) cur = id; }
  if (body.scrollTop + body.clientHeight >= body.scrollHeight - 4) cur = ids[ids.length - 1];
  $$('#toc a').forEach(a => a.classList.toggle('on', a.dataset.scroll === cur));
}
$('#home-body').addEventListener('scroll', updateToc, { passive: true });
function renderHomeProgress() {
  const box = $('#home-progress'); if (!box) return;
  const nDev = S.devices.length;
  const jobs = [...S.overview.values()].reduce((a, o) => a + (o.jobs || 0), 0);
  const items = [
    { done: nDev > 0, t: '新增設備', d: nDev ? `已新增 ${nDev} 台設備` : '先新增一台要擷取資料的機台', go: 'devices', btn: nDev ? '管理設備' : '新增設備' },
    { done: jobs > 0, t: '同步資料', d: jobs ? `本機已有 ${jobs.toLocaleString()} 筆列印紀錄` : '把機台上的列印紀錄抓回本機', go: 'sync', btn: jobs ? '再次同步' : '前往同步', off: !nDev },
    { done: false, t: '產出報告', d: jobs ? '資料已就緒,可以設定並匯出報告' : '同步完成後即可產出', go: 'report', btn: '前往報告', off: !jobs },
  ];
  const next = items.findIndex(i => !i.done);
  box.replaceChildren(
    h('h3', {}, ic(next < 0 ? 'check-circle' : 'play', 'sm'), next < 0 ? '都準備好了' : `你的進度 · 下一步:${items[next].t}`),
    h('div', { class: 'prog-items' }, items.map((it, i) => h('div', { class: `prog-item${it.done ? ' done' : ''}${i === next ? ' next' : ''}` },
      h('span', { class: 'pi-ic' }, it.done ? ic('check', 'sm') : String(i + 1)),
      h('div', {}, h('b', {}, it.t), h('small', {}, it.d),
        h('button', { class: `btn sm${i === next ? ' primary' : ''}`, disabled: !!it.off, onclick: () => goto(it.go) }, it.btn))))));
}


// ═════════════════════════ 設備 ═════════════════════════
function statusBadge(id) {
  const s = S.status.get(id);
  if (!s) return h('span', { class: 'badge' }, '尚未檢查');
  if (s.loading) return h('span', { class: 'badge pulse' }, h('i', { class: 'dot' }), '檢查中');
  if (!s.online) return h('span', { class: 'badge bad', title: s.error || '' }, h('i', { class: 'dot' }), '離線');
  const tip = `Moonraker ${s.version ?? '?'} · Klippy ${s.klippy ?? '?'}`;
  if (s.print_state === 'printing' || s.print_state === 'paused') return h('span', { class: 'badge warn pulse', title: tip }, h('i', { class: 'dot' }), PRINT_ZH[s.print_state]);
  if (s.klippy && s.klippy !== 'ready') return h('span', { class: 'badge warn', title: tip }, h('i', { class: 'dot' }), `Klippy ${s.klippy}`);
  return h('span', { class: 'badge ok', title: tip }, h('i', { class: 'dot' }), s.print_state ? `在線 · ${PRINT_ZH[s.print_state] ?? s.print_state}` : '在線');
}
const isPrinting = id => ['printing', 'paused'].includes(S.status.get(id)?.print_state);

function paintBadges(id) {
  $$(`[data-badge="${id}"]`).forEach(el => el.replaceChildren(statusBadge(id)));
  if (id === sy.deviceId) { syncPaintStatus(); }
}
async function checkStatus(id) {
  if (S.syncing) return;   // 同步中不再對設備多發請求
  S.status.set(id, { loading: true }); paintBadges(id);
  const r = await call('device_status', { id }, { quiet: true });
  S.status.set(id, r ?? { online: false, error: '無法取得狀態' });
  paintBadges(id);
}
let statusRun = 0;
async function checkAllStatuses() {
  const run = ++statusRun;
  for (const d of S.devices) { if (run !== statusRun) return; await checkStatus(d.id); }   // 一台一台查,不同時打擾多台設備
}

const addr = d => `${d.host}${d.moonraker_port !== 80 ? ':' + d.moonraker_port : ''}`;

function deviceCard(d) {
  const ov = S.overview.get(d.id) ?? { jobs: 0, files: 0, last_synced_at: null };
  const synced = ov.last_synced_at ? ago(sqlUtc(ov.last_synced_at)) : '尚未同步';
  const stat = (v, l) => h('div', {}, h('b', {}, v), h('small', {}, l));
  return h('article', { class: 'card dev' },
    h('div', { class: 'dev-top' },
      h('div', { class: 'dev-ico' }, ic('printer')),
      h('div', { style: { flex: 1, minWidth: 0 } }, h('div', { class: 'dev-name' }, d.name), h('div', { class: 'dev-addr' }, addr(d))),
      h('span', { 'data-badge': d.id }, statusBadge(d.id))),
    h('div', { class: 'dev-stats' }, stat(ov.jobs.toLocaleString(), '列印紀錄'), stat(ov.files.toLocaleString(), 'G-code 檔案'), stat(synced, '最近同步')),
    d.note ? h('div', { class: 'dev-note' }, d.note) : null,
    h('div', { class: 'dev-foot' },
      h('button', { class: 'btn sm primary', onclick: () => goto('sync', { device: d.id }) }, ic('sync', 'sm'), '同步'),
      h('button', { class: 'btn sm', onclick: () => goto('report', { device: d.id }) }, ic('report', 'sm'), '報告'),
      h('span', { class: 'sp' }),
      h('button', { class: 'btn sm ghost icon', title: '重新檢查狀態', onclick: () => checkStatus(d.id) }, ic('refresh', 'sm')),
      h('button', { class: 'btn sm ghost icon', title: '編輯', onclick: () => deviceForm(d) }, ic('edit', 'sm')),
      h('button', { class: 'btn sm ghost icon danger', title: '刪除', onclick: () => removeDevice(d) }, ic('trash', 'sm'))));
}

function renderDevices() {
  const grid = $('#dev-grid');
  if (!S.devices.length) {
    grid.replaceChildren(h('div', { class: 'card empty', style: { gridColumn: '1 / -1' } },
      h('div', { class: 'art' }, ic('printer')), h('h3', {}, '還沒有任何設備'),
      h('p', {}, '新增客戶的 V-Core 機台後,就能同步它的列印紀錄、G-code 與縮圖。只需要 IP 或網址,可以直接貼上瀏覽器網址列的內容。'),
      h('button', { class: 'btn primary', onclick: () => deviceForm() }, ic('plus'), '新增第一台設備')));
  } else grid.replaceChildren(...S.devices.map(deviceCard));
  $('#dev-sync-all').disabled = !S.devices.length || S.syncing;
  renderSyncDeviceSelect(); renderReportDevices();
}

async function loadDevices() {
  S.devices = (await call('list_devices')) ?? [];
  const ov = (await call('device_overview', {}, { quiet: true })) ?? [];
  S.overview = new Map(ov.map(o => [o.device_id, o]));
  renderDevices();
  renderHomeProgress();
}

function deviceForm(d = null) {
  const f = {
    name: h('input', { class: 'input', value: d?.name ?? '', placeholder: '例如:客戶A-1號機', autocomplete: 'off' }),
    host: h('input', { class: 'input', value: d?.host ?? '', placeholder: '192.168.1.50 或 http://vc4-300-enc-01.local/', autocomplete: 'off', spellcheck: false }),
    mport: h('input', { class: 'input', type: 'number', value: d?.moonraker_port ?? 80, min: 1, max: 65535 }),
    sport: h('input', { class: 'input', type: 'number', value: d?.ssh_port ?? 22, min: 1, max: 65535 }),
    suser: h('input', { class: 'input', value: d?.ssh_user ?? 'pi', spellcheck: false }),
    note: h('textarea', { class: 'input', placeholder: '選填,例如機台位置、聯絡人' }, d?.note ?? ''),
  };
  const err = h('div', { class: 'callout bad', hidden: true }, ic('alert', 'sm'), h('span', {}));
  const showErr = m => { err.hidden = !m; $('span', err).textContent = m ?? ''; };
  const field = (label, el, hint) => h('label', { class: 'field' }, h('span', { class: 'lbl' }, label), el, hint ? h('span', { class: 'hint' }, hint) : null);
  const save = h('button', { class: 'btn primary' }, d ? '儲存變更' : '新增設備');
  const drawer = openDrawer({
    title: d ? `編輯設備` : '新增設備',
    body: h('div', { class: 'stack' },
      field('顯示名稱', f.name, '報告會用這個名字標示資料來源'),
      field('IP、主機名稱或網址', f.host, '可直接貼上瀏覽器網址,例如 http://md01.local/mainsail/;網址中的埠號會自動套用'),
      h('details', { class: 'acc', style: { boxShadow: 'none' } },
        h('summary', {}, ic('chev', 'chev'), '進階連線設定', h('span', { class: 'sum' }, 'Moonraker / SSH')),
        h('div', { class: 'acc-body' }, h('div', { class: 'grid3' }, field('Moonraker 埠', f.mport), field('SSH 埠', f.sport), field('SSH 使用者', f.suser)))),
      field('備註', f.note), err,
      d ? h('p', { class: 'small muted' }, '改名或更換 IP 不會影響歷史資料;已有列印紀錄的設備不能刪除。') : null),
    footer: [h('button', { class: 'btn', onclick: () => drawer.close() }, '取消'), save],
  });
  const submit = async () => {
    showErr(null);
    if (!f.name.value.trim()) { f.name.classList.add('invalid'); f.name.focus(); return showErr('請輸入顯示名稱'); }
    if (!f.host.value.trim()) { f.host.classList.add('invalid'); f.host.focus(); return showErr('請輸入 IP、主機名稱或網址'); }
    const device = {
      name: f.name.value, host: f.host.value, moonraker_port: +f.mport.value || 80, ssh_port: +f.sport.value || 22,
      ssh_user: f.suser.value || 'pi', note: f.note.value.trim() || null,
    };
    save.classList.add('busy'); save.disabled = true;
    let r;
    try { r = await invoke(d ? 'update_device' : 'add_device', d ? { id: d.id, device } : { device }); }
    catch (e) { save.classList.remove('busy'); save.disabled = false; return showErr(String(e)); }   // 錯誤顯示在表單內
    drawer.close(); toast(d ? '已更新設備' : '已新增設備', 'ok');
    await loadDevices();
    checkStatus(r.id);
  };
  [f.name, f.host, f.mport, f.sport, f.suser].forEach(el => {
    el.addEventListener('keydown', e => { if (e.key === 'Enter') submit(); });
    el.addEventListener('input', () => el.classList.remove('invalid'));
  });
  save.addEventListener('click', submit);
  f.name.focus();
}

async function removeDevice(d) {
  const ok = await confirmDialog({
    title: `刪除「${d.name}」?`, tone: 'bad', danger: true, ok: '刪除',
    body: h('div', {}, h('p', {}, '只會從清單移除這台設備,不會動到設備本身。'), h('p', { class: 'muted small' }, '已有列印紀錄或檔案資料的設備無法刪除,以免遺失歷史。')),
  });
  if (!ok) return;
  if ((await call('remove_device', { id: d.id })) !== undefined) { toast('已刪除設備', 'ok'); loadDevices(); }
}

$('#dev-add').addEventListener('click', () => deviceForm());
$('#dev-recheck').addEventListener('click', checkAllStatuses);
$('#dev-sync-all').addEventListener('click', async () => {
  const ok = await confirmDialog({
    title: `同步全部 ${S.devices.length} 台設備?`, tone: 'info', icon: 'sync', ok: '開始同步',
    body: h('div', {}, h('p', {}, '依序同步每台設備的列印歷史、G-code 清單與中繼資料、縮圖。'), h('p', { class: 'muted small' }, '不會下載 G-code 檔案本體;全程唯讀,一次一台、一個請求一個請求。')),
  });
  if (!ok) return;
  await launchSync({ device_ids: S.devices.map(d => d.id), history: true, files: true, thumbnails: true, gcode: false, file_paths: [], contains: null,
    interval_ms: Math.max(0, +$('#o-interval').value || 0), max_kib_per_sec: Math.max(0, +$('#o-rate').value || 0) }, { title: '同步全部設備' });
});

// ═════════════════════════ 同步 ═════════════════════════
const sy = { deviceId: null, files: [], pick: new Set(), q: '', stateFilter: 'all', seq: 0, loading: false, error: null, filesDevice: null };
const OPTS_KEY = 'sync.opts';

function readOpts() {
  return { history: $('#o-history').checked, files: $('#o-files').checked, thumbs: $('#o-thumbs').checked && $('#o-files').checked,
    gcode: $('#o-gcode').checked && $('#o-files').checked, interval: Math.max(0, +$('#o-interval').value || 0), rate: Math.max(0, +$('#o-rate').value || 0) };
}
function restoreOpts() {
  const o = store.get(OPTS_KEY, null); if (!o) return;
  $('#o-history').checked = o.history ?? true; $('#o-files').checked = o.files ?? true;
  $('#o-thumbs').checked = o.thumbs ?? true; $('#o-gcode').checked = o.gcode ?? false;
  $('#o-interval').value = o.interval ?? 250; $('#o-rate').value = o.rate ?? 2048;
}
function onOptsChange() {
  const files = $('#o-files').checked;
  $('#o-thumbs').disabled = !files; $('#o-gcode').disabled = !files;
  $('#o-gcode-warn').hidden = !(files && $('#o-gcode').checked);
  store.set(OPTS_KEY, { history: $('#o-history').checked, files, thumbs: $('#o-thumbs').checked, gcode: $('#o-gcode').checked, interval: +$('#o-interval').value, rate: +$('#o-rate').value });
  $('#speed-sum').textContent = `${+$('#o-interval').value || 0} ms · ${+$('#o-rate').value ? (+$('#o-rate').value) + ' KiB/s' : '不限速'}`;
  updateInspector();
}
$$('#inspector input').forEach(i => i.addEventListener('change', onOptsChange));

function renderSyncDeviceSelect() {
  const sel = $('#s-device');
  sel.replaceChildren(...(S.devices.length ? S.devices.map(d => h('option', { value: d.id, selected: d.id === sy.deviceId }, d.name)) : [h('option', { value: '' }, '尚無設備')]));
  sel.disabled = !S.devices.length || S.syncing;
}
function syncPaintStatus() {
  const box = $('#s-dev-status');
  box.replaceChildren(sy.deviceId != null ? statusBadge(sy.deviceId) : '');
  $('#s-busy-banner').hidden = !(sy.deviceId != null && isPrinting(sy.deviceId));
}

function syncShow(ctx) {
  if (ctx.device != null) sy.deviceId = ctx.device;
  if (sy.deviceId == null || !S.devices.some(d => d.id === sy.deviceId)) sy.deviceId = store.get('sync.device', null);
  if (sy.deviceId == null || !S.devices.some(d => d.id === sy.deviceId)) sy.deviceId = S.devices[0]?.id ?? null;
  renderSyncDeviceSelect(); syncPaintStatus();
  if (S.syncing) { updateInspector(); return; }
  if (sy.deviceId != null && (sy.filesDevice !== sy.deviceId || ctx.device != null || !sy.files.length)) { selectSyncDevice(sy.deviceId, false); }
  else updateInspector();
}
async function selectSyncDevice(id, reselect = true) {
  sy.deviceId = id; store.set('sync.device', id);
  if (reselect) renderSyncDeviceSelect();
  syncPaintStatus();
  refreshList();
  checkStatus(id);
}
$('#s-device').addEventListener('change', e => { if (e.target.value) selectSyncDevice(+e.target.value, false); });

/** 設備上的 G-code 清單:向設備取一次 (唯讀,不下載檔案) 並與本機同步狀態比對。 */
async function refreshList() {
  const seq = ++sy.seq;
  sy.pick.clear(); allQ = []; loadAll = null; updateLoadAllUi();
  if (sy.deviceId == null) { sy.files = []; renderList(); return; }
  sy.loading = true; sy.error = null; renderList();
  $('#s-status').textContent = '';
  const files = await call('fetch_device_files', { id: sy.deviceId }, { quiet: true });
  if (seq !== sy.seq) return;
  sy.loading = false;
  if (!files) { sy.files = []; sy.error = '無法取得清單,請確認設備已開機且網路連得到'; }
  else {
    sy.files = files; sy.filesDevice = sy.deviceId; sy.error = null;
    for (const [k, v] of detailsCache) if (!v.thumb && !v.meta) detailsCache.delete(k);   // 失敗的在重新整理時重試
    $('#s-status').textContent = `· 更新於 ${new Date().toLocaleTimeString('zh-TW', { hour12: false })}`;
  }
  renderList();
}
$('#s-refresh').addEventListener('click', refreshList);

// ── 清單欄位 ──
const STATE_TAG = { new: ['新檔', 'accent'], changed: ['已變動', 'warn'], synced: ['已同步', 'ok'] };
const meta = k => f => f.meta?.[k];
const baseName = p => p.slice(p.lastIndexOf('/') + 1);
/** get:排序/顯示用的值 (null = 未知,排序時一律排最後);fmt:顯示文字;node:自訂節點 */
const PCOLS = [
  { k: 'path', t: '檔名', get: f => f.path, cls: 'name', node: f => { const i = f.path.lastIndexOf('/'); return [h('span', { class: 'fname' }, f.path.slice(i + 1)), i >= 0 ? h('span', { class: 'fdir' }, f.path.slice(0, i)) : null]; } },
  { k: 'size', t: '大小', get: f => f.size, fmt: v => `${(v / 1048576).toFixed(1)} MB`, num: 1 },
  { k: 'modified', t: '修改時間', get: f => f.modified || null, fmt: fmtTime, num: 1 },
  { k: 'state', t: '狀態', get: f => ({ new: 0, changed: 1, synced: 2 })[f.state], node: f => [h('span', { class: `badge ${STATE_TAG[f.state][1]}` }, STATE_TAG[f.state][0])] },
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
// 欄位顯示:檔名固定顯示,其餘可勾選;設定記在本機 (預設全部顯示)
const BASIC_COLS = ['path', 'size', 'modified', 'state', 'est', 'ftype', 'flen', 'fwt'];
const hiddenCols = new Set(store.get('sync.cols.hidden', []));
const visCols = () => PCOLS.filter(c => c.k === 'path' || !hiddenCols.has(c.k));
function setHiddenCols(keys) {
  hiddenCols.clear(); keys.forEach(k => hiddenCols.add(k));
  store.set('sync.cols.hidden', [...hiddenCols]);
  const box = $('#s-list'), t = box.scrollTop, l = box.scrollLeft;
  renderList(); box.scrollTop = t; box.scrollLeft = l;
  paintColsBtn();
}
function paintColsBtn() { const n = visCols().length; $('#s-cols span').textContent = `欄位 ${n}/${PCOLS.length}`; }
paintColsBtn();
let colsPop = null;
function closeColsPop() { colsPop?.remove(); colsPop = null; document.removeEventListener('mousedown', onPopOutside, true); document.removeEventListener('keydown', onPopKey, true); }
const onPopOutside = e => { if (colsPop && !colsPop.contains(e.target) && !e.target.closest('#s-cols')) closeColsPop(); };
const onPopKey = e => { if (e.key === 'Escape') { e.stopPropagation(); closeColsPop(); } };
$('#s-cols').addEventListener('click', () => {
  if (colsPop) return closeColsPop();
  const items = PCOLS.map(c => {
    const cb = h('input', { type: 'checkbox', class: 'cb', checked: c.k === 'path' || !hiddenCols.has(c.k), disabled: c.k === 'path',
      onchange: () => setHiddenCols(PCOLS.filter(x => x.k !== c.k ? hiddenCols.has(x.k) : !cb.checked).map(x => x.k)) });
    return h('label', { class: 'popitem' }, cb, h('span', {}, c.t), c.k === 'path' ? h('span', { class: 'muted small' }, '固定') : null);
  });
  const btn = $('#s-cols').getBoundingClientRect();
  colsPop = h('div', { class: 'popover', role: 'dialog', 'aria-label': '選擇顯示欄位', style: { top: `${btn.bottom + 6}px`, left: `${Math.max(8, Math.min(btn.right - 290, innerWidth - 298))}px` } },
    h('div', { class: 'pophead' }, h('b', {}, '顯示欄位'),
      h('span', { class: 'grow' }),
      h('button', { class: 'btn ghost sm', onclick: () => { setHiddenCols([]); closeColsPop(); } }, '全部顯示'),
      h('button', { class: 'btn ghost sm', onclick: () => { setHiddenCols(PCOLS.filter(c => !BASIC_COLS.includes(c.k)).map(c => c.k)); closeColsPop(); } }, '僅基本')),
    h('div', { class: 'poplist' }, items));
  document.body.append(colsPop);
  document.addEventListener('mousedown', onPopOutside, true); document.addEventListener('keydown', onPopKey, true);
});
const isBlank = v => v == null || v === '';
const filterActive = () => sy.q.trim() !== '' || sy.stateFilter !== 'all';

function sortedFiles() {
  const q = sy.q.trim().toLowerCase();
  const col = PCOLS.find(c => c.k === listSort.k) ?? PCOLS[0];
  const coll = new Intl.Collator('zh-Hant', { numeric: true, sensitivity: 'base' });
  return sy.files.filter(f => (sy.stateFilter === 'all' || f.state === sy.stateFilter) && (!q || f.path.toLowerCase().includes(q))).sort((a, b) => {
    const x = col.get(a), y = col.get(b), bx = isBlank(x), by = isBlank(y);
    if (bx !== by) return bx ? 1 : -1;                                   // 未知值永遠排最後
    const r = bx ? 0 : (typeof x === 'number' && typeof y === 'number' ? x - y : coll.compare(String(x), String(y)));
    return r * listSort.dir || coll.compare(a.path, b.path);
  });
}

// ── 縮圖與中繼資料:捲到才載、一次一個請求 ──
const detailsCache = new Map();         // key → {thumb, meta};thumb '' = 沒有縮圖或取得失敗
let thumbObserver = null, visQ = [], allQ = [], detailBusy = false, loadAll = null;
let rowEls = [], rowByPath = new Map(), anchor = -1;
const detailKey = f => `${sy.filesDevice}|${f.path}|${f.size}|${f.modified}`;
const thumbNode = url => (url ? h('img', { src: url, alt: '' }) : h('span', { class: 'ph' }));

function cellText(col, f) { const v = col.get(f); return isBlank(v) ? '—' : (col.fmt ? col.fmt(v) : String(v)); }
function fillRow(r) {
  const f = r.f, c = detailsCache.get(detailKey(f));
  if (c?.meta) f.meta = c.meta;
  for (const col of PCOLS) {
    const td = r.cells[col.k];
    if (!td) continue;                                                 // 此欄已隱藏
    if (col.node) td.replaceChildren(...col.node(f).filter(Boolean)); else td.textContent = cellText(col, f);
  }
  r.thumb.replaceChildren(c ? thumbNode(c.thumb) : h('span', { class: 'ph load' }));
}

async function pumpDetails() {
  if (detailBusy) return;
  detailBusy = true;
  while (visQ.length || allQ.length) {
    const fromAll = !visQ.length;
    const f = fromAll ? allQ.shift() : visQ.shift();
    const r = rowByPath.get(f.path);
    f._queued = false;
    if (f._seq !== sy.seq) continue;                                   // 清單已換掉
    if (!fromAll && !r?.tr.isConnected) continue;                      // 捲走了就不載
    if (detailsCache.has(detailKey(f))) { if (loadAll) { loadAll.done += 1; updateLoadAllUi(); } continue; }
    const d = await call('file_details', { id: sy.filesDevice, path: f.path, state: f.state }, { quiet: true });
    if (f._seq !== sy.seq) continue;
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
  f._queued = true; f._seq = sy.seq;
  (all ? allQ : visQ).push(f);
  pumpDetails();
}
function updateLoadAllUi() {
  const b = $('#s-details');
  b.replaceChildren(ic(loadAll ? 'stop' : 'list', 'sm'), h('span', {}, loadAll ? `停止載入 (${loadAll.done}/${loadAll.total})` : '載入詳細資料'));
}
function finishLoadAll() { loadAll = null; updateLoadAllUi(); renderList(); toast('已載入全部詳細資料,可以依任何欄位排序了', 'ok'); }
$('#s-details').addEventListener('click', () => {
  if (loadAll) { allQ.forEach(f => { f._queued = false; }); allQ = []; loadAll = null; updateLoadAllUi(); renderList(); return; }
  const todo = sy.files.filter(f => !detailsCache.has(detailKey(f)) && (f.state !== 'synced' || !f.meta));
  if (!todo.length) { toast('所有檔案的詳細資料都已載入', 'ok'); return; }
  loadAll = { total: todo.length, done: 0 };
  updateLoadAllUi();
  todo.forEach(f => enqueue(f, true));
});

// ── 勾選:點整列切換;Shift 連選;Ctrl+A 全選 ──
function setChecks() {
  let on = 0;
  rowEls.forEach(r => { const s = sy.pick.has(r.f.path); on += s; r.cb.checked = s; r.tr.classList.toggle('sel', s); });
  const hc = $('#s-hcb');
  if (hc) { hc.checked = rowEls.length > 0 && on === rowEls.length; hc.indeterminate = on > 0 && on < rowEls.length; }
  const bar = $('#s-selbar');
  if (sy.pick.size) {
    const hidden = sy.pick.size - on;
    bar.hidden = false;
    bar.replaceChildren(...[h('b', {}, `已選取 ${sy.pick.size} 個檔案`), hidden > 0 ? h('span', {}, `(其中 ${hidden} 個不在目前的篩選結果中)`) : null,
      h('span', { class: 'grow' }), h('button', { onclick: () => { sy.pick.clear(); setChecks(); } }, '清除選取')].filter(Boolean));
  } else bar.hidden = true;
  updateInspector();
}
function onPick(i, e) {
  if (e.shiftKey && anchor >= 0 && anchor < rowEls.length) {
    const target = sy.pick.has(rowEls[anchor].f.path);               // 範圍跟隨起點目前的勾選狀態
    const [a, b] = i < anchor ? [i, anchor] : [anchor, i];
    for (let j = a; j <= b; j++) target ? sy.pick.add(rowEls[j].f.path) : sy.pick.delete(rowEls[j].f.path);
  } else {
    const p = rowEls[i].f.path;
    sy.pick.has(p) ? sy.pick.delete(p) : sy.pick.add(p);
    anchor = i;
  }
  setChecks();
}
const setAllVisible = on => { rowEls.forEach(r => (on ? sy.pick.add(r.f.path) : sy.pick.delete(r.f.path))); setChecks(); };

function renderStateSeg() {
  const count = s => (s === 'all' ? sy.files.length : sy.files.filter(f => f.state === s).length);
  const defs = [['all', '全部'], ['new', '新檔'], ['changed', '已變動'], ['synced', '已同步']];
  $('#s-states').replaceChildren(...defs.map(([k, label]) => h('button', {
    class: sy.stateFilter === k ? 'on' : '', onclick: () => { sy.stateFilter = k; renderList(); } }, label, h('span', { class: 'n' }, count(k)))));
}

function renderList() {
  thumbObserver?.disconnect();
  visQ.forEach(f => { f._queued = false; }); visQ = [];
  rowEls = []; rowByPath = new Map(); anchor = -1;
  const box = $('#s-list');
  renderStateSeg();
  if (!S.devices.length) {
    box.replaceChildren(h('div', { class: 'empty' }, h('div', { class: 'art' }, ic('printer')), h('h3', {}, '尚未新增設備'), h('p', {}, '請先新增一台設備,才能列出它的 G-code 清單。'),
      h('button', { class: 'btn primary', onclick: () => goto('devices') }, '前往設備頁')));
    $('#s-count').textContent = ''; return updateInspector();
  }
  if (sy.loading) {
    box.replaceChildren(h('div', { style: { padding: '14px' } }, ...Array.from({ length: 7 }, () => h('div', { class: 'ph load', style: { height: '46px', borderRadius: '8px', marginBottom: '8px', background: 'linear-gradient(90deg,var(--surface-2) 25%,var(--line) 37%,var(--surface-2) 63%)', backgroundSize: '200% 100%', animation: 'shimmer 1.4s infinite linear' } }))));
    $('#s-count').textContent = '向設備取得清單中…'; return updateInspector();
  }
  if (sy.error) {
    box.replaceChildren(h('div', { class: 'empty' }, h('div', { class: 'art', style: { background: 'var(--bad-soft)', color: 'var(--bad)' } }, ic('x-circle')), h('h3', {}, '連不上設備'), h('p', {}, sy.error),
      h('button', { class: 'btn', onclick: refreshList }, ic('refresh', 'sm'), '重試')));
    $('#s-count').textContent = ''; return updateInspector();
  }
  thumbObserver = new IntersectionObserver(es => es.forEach(e => {
    if (e.isIntersecting) { thumbObserver.unobserve(e.target); e.target._load?.(); }
  }), { root: box, rootMargin: '160px' });
  const files = sortedFiles();
  const body = files.map((f, i) => {
    const r = { f, cells: {}, thumb: h('td', { class: 'pthumb' }) };
    r.cb = h('input', { type: 'checkbox', class: 'cb', tabIndex: -1 });
    r.tr = h('tr', { onclick: e => onPick(i, e), onmousedown: e => { if (e.shiftKey) e.preventDefault(); } },
      h('td', { class: 'chk' }, r.cb), r.thumb,
      visCols().map(c => (r.cells[c.k] = h('td', { class: [c.num && 'num', c.cls].filter(Boolean).join(' ') }))));
    r.thumb._load = () => enqueue(f, false);
    fillRow(r);
    if (!detailsCache.has(detailKey(f))) thumbObserver.observe(r.thumb);
    rowEls.push(r); rowByPath.set(f.path, r);
    return r.tr;
  });
  const head = h('tr', {},
    h('th', { class: 'chk' }, h('input', { type: 'checkbox', class: 'cb', id: 's-hcb', title: '全選 / 全不選 (目前顯示的)', onchange: e => setAllVisible(e.target.checked) })),
    h('th', {}, ''),
    visCols().map(c => h('th', { class: `sortable${c.num ? ' num' : ''}`, title: '點擊排序',
      onclick: () => { listSort.dir = listSort.k === c.k ? -listSort.dir : 1; listSort.k = c.k; renderList(); } },
      c.t, h('span', { class: 'arrow' }, listSort.k === c.k ? (listSort.dir > 0 ? '▲' : '▼') : ''))));
  box.replaceChildren(files.length
    ? h('table', { class: 't' }, h('thead', {}, head), h('tbody', {}, body))
    : h('div', { class: 'empty' }, h('div', { class: 'art' }, ic(sy.files.length ? 'search' : 'file')),
      h('h3', {}, sy.files.length ? '沒有符合條件的檔案' : '設備上沒有 G-code 檔案'),
      h('p', {}, sy.files.length ? '試試清除搜尋文字或切換上方的狀態篩選。' : '設備的 gcodes 目錄目前是空的。'),
      sy.files.length ? h('button', { class: 'btn', onclick: () => { sy.q = ''; $('#s-search').value = ''; sy.stateFilter = 'all'; renderList(); } }, '清除篩選') : null));
  $('#s-count').textContent = filterActive() ? `顯示 ${files.length} / 共 ${sy.files.length} 個檔案` : `共 ${sy.files.length} 個檔案`;
  setChecks();
}
$('#s-search').addEventListener('input', debounce(e => { sy.q = e.target.value; renderList(); }, 120));
$('#s-list').addEventListener('keydown', e => { if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') { e.preventDefault(); setAllVisible(true); } });

// ── 右側面板:範圍摘要與開始按鈕 ──
function computeScope() {
  if (sy.pick.size) return { mode: 'selected', n: sy.pick.size, paths: [...sy.pick] };
  if (filterActive()) { const v = sortedFiles(); return { mode: 'filtered', n: v.length, paths: v.map(f => f.path) }; }
  return { mode: 'all', n: sy.files.length, paths: [] };      // 空陣列 = 處理清單中全部
}
function updateInspector() {
  const o = readOpts(), sc = computeScope();
  $('#sc-big').textContent = o.files ? sc.n : '—';
  $('#sc-of').textContent = o.files ? `個檔案 / 共 ${sy.files.length} 個` : '';
  const note = $('#sc-note');
  note.classList.toggle('dim', !o.files);
  note.textContent = !o.files ? '未開啟「G-code 清單與中繼資料」,這次不處理任何檔案。'
    : sc.mode === 'selected' ? '只處理你在清單中勾選的檔案。'
    : sc.mode === 'filtered' ? '尚未勾選檔案,處理目前搜尋 / 篩選的結果。'
    : '尚未勾選也沒有篩選,處理清單中的全部檔案。';
  const parts = [o.history && '歷史紀錄', o.files && '清單與中繼資料', o.thumbs && '縮圖', o.gcode && 'G-code 本體'].filter(Boolean);
  const none = !parts.length;
  const empty = o.files && !o.history && sc.n === 0;
  const start = $('#s-start');
  start.disabled = S.syncing || sy.deviceId == null || none || empty || sy.loading;
  $('#s-start-hint').textContent = sy.deviceId == null ? '請先新增並選擇設備' : none ? '請至少開啟一項同步內容' : empty ? '沒有符合範圍的檔案' : `將同步:${parts.join(' · ')}`;
}

// ── 同步執行 ──
function logLine(text, cls = '') { const log = $('#log'); log.append(h('div', { class: cls }, text)); log.scrollTop = log.scrollHeight; }

function setRunning(on, title) {
  S.syncing = on;
  $('#run-idle').hidden = on; $('#run-active').hidden = !on;
  $('#nav-dot').hidden = !on;
  if (on) { $('#run-title').textContent = title || '同步中…'; $('#run-result').hidden = true; $('#log-box').hidden = false; }
  $('#s-device').disabled = on || !S.devices.length;
  $('#dev-sync-all').disabled = on || !S.devices.length;
  updateInspector();
}

/** 列印中警告:回傳 true = 強制同步。強制按鈕倒數 3 秒後才啟用;中止 (按鈕 / Esc / 點背景) 隨時有效。 */
function busyDialog(names) {
  let left = 3;
  const d = openDialog({
    title: '偵測到機器正在列印', tone: 'warn', icon: 'alert',
    body: h('div', { class: 'stack', style: { gap: '8px' } },
      h('p', {}, '下列設備目前', h('b', {}, '正在列印或暫停中'), ':'), h('ul', {}, names.map(n => h('li', {}, h('b', {}, n)))),
      h('p', { class: 'muted small' }, '同步會對設備發送查詢請求,Pi 4B 效能有限,可能造成列印卡頓。建議等列印結束後再同步。')),
    actions: [{ label: '中止 (建議)', value: false, kind: 'primary', autofocus: true }, { label: `強制同步 (${left})`, value: true, kind: 'danger', disabled: true }],
  });
  const force = d.buttons[1];
  const timer = setInterval(() => {
    left -= 1;
    if (left > 0) force.textContent = `強制同步 (${left})`;
    else { clearInterval(timer); force.disabled = false; force.textContent = '強制同步'; }
  }, 1000);
  return d.result.then(v => { clearInterval(timer); return v === true; });
}

/** 共用的開始流程:G-code 確認 → 檢查列印中 → 啟動。`req` 不含 force。 */
async function launchSync(req, { title } = {}) {
  if (S.syncing) return;
  if (req.gcode) {
    const ok = await confirmDialog({ title: '連同 G-code 檔案本體下載?', tone: 'warn', ok: '確定下載',
      body: h('p', {}, '檔案本體通常有數 MB 到數十 MB,會增加設備負擔。確定要開始嗎?') });
    if (!ok) return;
  }
  const busy = await call('check_busy', { ids: req.device_ids });
  if (busy === undefined) return;
  req.force = false;
  if (busy.length) {
    if (!(await busyDialog(busy.map(b => b.name)))) { toast('已中止同步'); return; }
    req.force = true;
  }
  runSummary = [];
  $('#log').replaceChildren(); $('#s-bar').style.width = '0'; $('#run-pct').textContent = ''; $('#s-now').textContent = '';
  $('#run-progress').classList.add('indet');
  setRunning(true, title);
  if (!$('#page-sync').classList.contains('active')) goto('sync', {});
  if ((await call('start_sync', { req })) === undefined && (await call('is_syncing', {}, { quiet: true })) !== true) setRunning(false);
}

$('#s-start').addEventListener('click', () => {
  const o = readOpts(), sc = computeScope();
  launchSync({
    device_ids: [sy.deviceId], history: o.history, files: o.files, thumbnails: o.thumbs, gcode: o.gcode,
    file_paths: o.files ? sc.paths : [], contains: null, interval_ms: o.interval, max_kib_per_sec: o.rate,
  }, { title: `同步 ${S.devices.find(d => d.id === sy.deviceId)?.name ?? ''}` });
});
$('#s-cancel').addEventListener('click', () => { $('#s-cancel').disabled = true; $('#run-title').textContent = '正在取消…'; call('cancel_sync'); });

let runSummary = [];
function showResult(kind, text) {
  const box = $('#run-result'), ok = kind === 'ok', cancel = kind === 'cancel';
  box.hidden = false;
  box.replaceChildren(h('div', { class: `result ${ok ? 'ok' : cancel ? 'warn' : 'bad'}` }, h('div', { class: 'tone' }, ic(ok ? 'check-circle' : cancel ? 'info' : 'x-circle')),
    h('div', {}, h('div', { class: 't' }, ok ? '同步完成' : cancel ? '已取消' : '同步失敗'), h('div', { class: 'd', style: { whiteSpace: 'pre-line' } }, text))));
}
function finishRun() {
  setRunning(false); $('#s-cancel').disabled = false; $('#s-now').textContent = ''; $('#run-progress').classList.remove('indet');
  loadDevices(); refreshList(); refreshReportOptions();
}

T.event.listen('sync-event', ({ payload: p }) => {
  if (p.fraction != null) {
    $('#run-progress').classList.remove('indet');
    const pct = Math.round(p.fraction * 100); $('#s-bar').style.width = `${pct}%`; $('#run-pct').textContent = `${pct}%`;
  }
  switch (p.kind) {
    case 'log': logLine(p.text, p.text.includes('✗') ? 'err' : ''); if (/完成[:：]/.test(p.text)) runSummary.push(p.text.trim()); break;
    case 'progress': $('#s-now').textContent = p.text; break;
    case 'done': logLine('✔ ' + p.text, 'okl'); showResult('ok', runSummary.join('\n') || p.text); toast(p.text, 'ok'); finishRun(); break;
    case 'error': logLine('✗ ' + p.text, 'err'); showResult('bad', p.text); toast(p.text, 'err'); finishRun(); break;
    case 'cancelled': logLine(p.text); showResult('cancel', p.text); finishRun(); break;
  }
});

// ═════════════════════════ 報告 ═════════════════════════
const rp = { devices: new Set(), statuses: new Set(), allStatuses: [], picks: new Set(), files: [], presetNow: 'all' };
let colList, secList;

/** 可勾選、可拖曳或用 ↑↓ 調整順序的清單。 */
function orderedList(sel, items, onChange) {
  const el = $(sel);
  let dragIdx = null;
  function render() {
    el.replaceChildren(...items.map((it, i) => {
      const row = h('div', { class: `oitem${it.checked ? '' : ' off'}`, draggable: true },
        h('span', { class: 'grip', title: '拖曳排序' }, ic('grip', 'sm')),
        h('label', {}, h('input', { type: 'checkbox', class: 'cb', checked: it.checked, onchange: e => { it.checked = e.target.checked; row.classList.toggle('off', !it.checked); onChange(); } }), it.label),
        h('span', { class: 'mv' }, h('button', { title: '上移', onclick: () => move(i, -1) }, ic('up', 'sm')), h('button', { title: '下移', onclick: () => move(i, 1) }, ic('down', 'sm'))));
      row.addEventListener('dragstart', e => { dragIdx = i; row.classList.add('dragging'); e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', String(i)); });
      row.addEventListener('dragend', () => { row.classList.remove('dragging'); $$('.oitem.over', el).forEach(x => x.classList.remove('over')); });
      row.addEventListener('dragover', e => { e.preventDefault(); e.dataTransfer.dropEffect = 'move'; row.classList.add('over'); });
      row.addEventListener('dragleave', () => row.classList.remove('over'));
      row.addEventListener('drop', e => {
        e.preventDefault(); row.classList.remove('over');
        if (dragIdx == null || dragIdx === i) return;
        const [m] = items.splice(dragIdx, 1); items.splice(i, 0, m); dragIdx = null; render(); onChange();
      });
      return row;
    }));
  }
  function move(i, d) { const j = i + d; if (j < 0 || j >= items.length) return; [items[i], items[j]] = [items[j], items[i]]; render(); onChange(); }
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

async function initReport() {
  const catalog = await call('catalog');
  if (!catalog) return;
  const defCols = new Set(catalog.default_columns);
  colList = orderedList('#r-columns',
    [...catalog.default_columns.map(k => catalog.fields.find(f => f.key === k)), ...catalog.fields.filter(f => !defCols.has(f.key))]
      .map(f => ({ key: f.key, label: f.label, checked: defCols.has(f.key) })), onReportChange);
  const defSec = new Set(['summary', 'status_breakdown', 'materials', 'jobs_table']);
  secList = orderedList('#r-sections', catalog.sections.map(([key, label]) => ({ key, label, checked: defSec.has(key) })), onReportChange);
  updateSummaries();
}

function chip(label, on, onclick, extra = {}) {
  return h('button', { class: `chip${on ? ' on' : ''}`, type: 'button', 'aria-pressed': on ? 'true' : 'false', onclick, ...extra }, on ? ic('check') : null, label);
}
function renderReportDevices() {
  rp.devices = new Set([...rp.devices].filter(id => S.devices.some(d => d.id === id)));
  $('#r-devices').replaceChildren(...(S.devices.length ? S.devices.map(d => chip(d.name, rp.devices.has(d.id), () => {
    rp.devices.has(d.id) ? rp.devices.delete(d.id) : rp.devices.add(d.id);
    renderReportDevices(); refreshReportOptions(); onReportChange();
  })) : [h('span', { class: 'muted small' }, '尚無設備')]));
  $('#hint-dev').textContent = rp.devices.size ? `已選 ${rp.devices.size} 台` : '未選 = 全部設備';
  updateSummaries();
}
function renderReportStatuses() {
  const list = rp.allStatuses;
  $('#r-statuses').replaceChildren(...(list.length ? list.map(s => chip(STATUS_ZH[s] ?? s, rp.statuses.has(s), () => {
    rp.statuses.has(s) ? rp.statuses.delete(s) : rp.statuses.add(s);
    renderReportStatuses(); onReportChange();
  }, { title: s })) : [h('span', { class: 'muted small' }, '尚無資料')]));
}
async function refreshReportOptions() {
  const opts = await call('report_options', { ids: [...rp.devices] }, { quiet: true });
  if (!opts) return;
  rp.allStatuses = opts.statuses;
  rp.statuses = new Set([...rp.statuses].filter(s => opts.statuses.includes(s)));
  renderReportStatuses();
  rp.files = opts.filenames;
  for (const p of [...rp.picks]) if (!rp.files.includes(p)) rp.picks.delete(p);
  updatePickLabel();
}
const updatePickLabel = () => { $('#r-pick-label').textContent = rp.picks.size ? `逐檔指定 (${rp.picks.size})` : '逐檔指定'; $('#r-pick-btn').classList.toggle('primary', rp.picks.size > 0); };

/** 逐檔指定:對話框內可搜尋、Shift 連選。 */
function openFilePicker() {
  const tmp = new Set(rp.picks);
  let q = '', rows = [], anch = -1;
  const list = h('div', { class: 'pickrows' });
  const count = h('span', { class: 'muted small grow' });
  const draw = () => {
    rows = rp.files.filter(f => !q || f.toLowerCase().includes(q));
    list.replaceChildren(...(rows.length ? rows.map((f, i) => h('div', { class: `pickrow${tmp.has(f) ? ' on' : ''}`,
      onmousedown: e => { if (e.shiftKey) e.preventDefault(); },
      onclick: e => {
        if (e.shiftKey && anch >= 0) { const t = tmp.has(rows[anch]); const [a, b] = i < anch ? [i, anch] : [anch, i]; for (let j = a; j <= b; j++) t ? tmp.add(rows[j]) : tmp.delete(rows[j]); }
        else { tmp.has(f) ? tmp.delete(f) : tmp.add(f); anch = i; }
        draw();
      } }, h('input', { type: 'checkbox', class: 'cb', checked: tmp.has(f), tabIndex: -1 }), f)) : [h('div', { class: 'empty', style: { padding: '30px' } }, '沒有符合的檔案')]));
    count.textContent = `已選 ${tmp.size} 個 · 顯示 ${rows.length} / ${rp.files.length}`;
  };
  const search = h('input', { class: 'input', placeholder: '搜尋檔名…', oninput: e => { q = e.target.value.trim().toLowerCase(); draw(); } });
  const d = openDialog({
    title: '逐檔指定要納入報告的檔案', wide: true, icon: 'list', tone: 'info',
    body: h('div', { class: 'stack', style: { gap: '10px' } },
      h('div', { class: 'row' }, h('div', { class: 'search grow' }, ic('search', 'sm'), search),
        h('button', { class: 'btn sm', onclick: () => { rows.forEach(f => tmp.add(f)); draw(); } }, '全選顯示中'), h('button', { class: 'btn sm', onclick: () => { tmp.clear(); draw(); } }, '全不選')),
      list, h('div', { class: 'row' }, count, h('span', { class: 'small muted' }, h('span', { class: 'kbd' }, 'Shift'), ' + 點選可連續多選')),
      h('p', { class: 'small muted' }, '不指定任何檔案 = 不限制 (依上方「檔名包含」或全部)。')),
    actions: [{ label: '取消', value: false }, { label: '套用', value: true, kind: 'primary' }],
  });
  draw(); search.focus();
  d.result.then(v => { if (v) { rp.picks = tmp; updatePickLabel(); onReportChange(); } });
}
$('#r-pick-btn').addEventListener('click', openFilePicker);

// ── 日期 ──
function dateToTs(s, plusDays = 0) { if (!s) return null; const [y, m, d] = s.split('-').map(Number); return new Date(y, m - 1, d + plusDays).getTime() / 1000; }
function tsToDate(ts) { if (ts == null) return ''; const d = new Date(ts * 1000), p = n => String(n).padStart(2, '0'); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`; }
const ymd = d => tsToDate(d.getTime() / 1000);
function presetRange(k) {
  const n = new Date(), y = n.getFullYear(), m = n.getMonth();
  switch (k) {
    case 'month': return [ymd(new Date(y, m, 1)), ymd(n)];
    case 'lastmonth': return [ymd(new Date(y, m - 1, 1)), ymd(new Date(y, m, 0))];
    case '30': return [ymd(new Date(y, m, n.getDate() - 29)), ymd(n)];
    case 'year': return [ymd(new Date(y, 0, 1)), ymd(n)];
    default: return ['', ''];
  }
}
function paintPresets() {
  const cur = [$('#r-from').value, $('#r-to').value].join('|');
  let hit = null;
  for (const b of $$('#r-presets button')) { const on = presetRange(b.dataset.preset).join('|') === cur; b.classList.toggle('on', on); if (on) hit = b.dataset.preset; }
  rp.presetNow = hit;
}
$$('#r-presets button').forEach(b => b.addEventListener('click', () => {
  [$('#r-from').value, $('#r-to').value] = presetRange(b.dataset.preset); paintPresets(); onReportChange();
}));
['#r-from', '#r-to'].forEach(s => $(s).addEventListener('input', () => { paintPresets(); onReportChange(); }));
['#r-title', '#r-notes', '#r-contains'].forEach(s => $(s).addEventListener('input', onReportChange));
$('#r-rnd').addEventListener('change', onReportChange);

function updateSummaries() {
  const dev = rp.devices.size ? `${rp.devices.size} 台` : '全部設備';
  const label = { month: '本月', lastmonth: '上月', 30: '近 30 天', year: '今年', all: '全部時間' };
  const time = rp.presetNow && label[rp.presetNow] ? label[rp.presetNow] : ($('#r-from').value || $('#r-to').value ? '自訂區間' : '全部時間');
  $('#sum-scope').textContent = `${dev} · ${time}${$('#r-rnd').checked ? ' · 未完成=測試研發' : ''}`;
  $('#sum-cols').textContent = colList ? `${colList.keys().length} 個欄位` : '';
  $('#sum-secs').textContent = secList ? `${secList.keys().length} 個章節` : '';
  $('#sum-text').textContent = $('#r-title').value;
}

function buildSpec() {
  return {
    title: $('#r-title').value || '列印報告', notes: $('#r-notes').value,
    device_ids: [...rp.devices], from: dateToTs($('#r-from').value), to: dateToTs($('#r-to').value, 1),
    statuses: [...rp.statuses], unfinished_as_rnd: $('#r-rnd').checked, filenames: [...rp.picks], filename_contains: $('#r-contains').value.trim() || null,
    columns: colList ? colList.keys() : [], sections: secList ? secList.keys() : [],
    utc_offset_minutes: -new Date().getTimezoneOffset(),
  };
}
function applySpec(s) {
  $('#r-title').value = s.title ?? ''; $('#r-notes').value = s.notes ?? '';
  rp.devices = new Set(s.device_ids ?? []); renderReportDevices();
  $('#r-from').value = tsToDate(s.from); $('#r-to').value = s.to != null ? tsToDate(s.to - 86400) : ''; paintPresets();
  $('#r-contains').value = s.filename_contains ?? '';
  $('#r-rnd').checked = !!s.unfinished_as_rnd;
  rp.picks = new Set(s.filenames ?? []); updatePickLabel();
  colList.setKeys(s.columns ?? []); secList.setKeys(s.sections ?? []);
  rp.statuses = new Set(s.statuses ?? []);
  refreshReportOptions().then(() => { rp.statuses = new Set(s.statuses ?? []); renderReportStatuses(); onReportChange(); });
}

let previewSeq = 0;
async function preview() {
  const seq = ++previewSeq;
  const spec = buildSpec();
  if (!spec.columns.length && spec.sections.includes('jobs_table')) { $('#r-info').textContent = '明細表至少需要一個欄位'; return; }
  $('#r-over').hidden = false;
  const r = await call('preview_report', { spec });
  if (seq !== previewSeq) return;
  $('#r-over').hidden = true;
  if (!r) return;
  $('#r-frame').srcdoc = r.html;
  $('#r-info').replaceChildren(h('b', {}, `${r.jobs} 筆工作`), ` · 資料來源:${r.devices.join('、') || '無'}`);
}
const schedulePreview = debounce(preview, 350);
function onReportChange() { updateSummaries(); schedulePreview(); }

function reportShow(ctx) {
  if (ctx.device != null) { rp.devices = new Set([ctx.device]); renderReportDevices(); }
  paintPresets();
  refreshReportOptions(); schedulePreview();
}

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
  $$('[data-export]').forEach(x => (x.disabled = true)); b.classList.add('busy');
  const msg = await call('export_report', { spec, path });
  $$('[data-export]').forEach(x => (x.disabled = false)); b.classList.remove('busy');
  if (msg) toast(msg, 'ok');
}));
$('#r-save').addEventListener('click', async () => {
  const path = await T.dialog.save({ defaultPath: '報告範本.json', filters: [{ name: '報告範本', extensions: ['json'] }] });
  if (path && (await call('save_spec', { spec: buildSpec(), path })) !== undefined) toast('已儲存報告範本', 'ok');
});
$('#r-load').addEventListener('click', async () => {
  const path = await T.dialog.open({ multiple: false, filters: [{ name: '報告範本', extensions: ['json'] }] });
  if (!path) return;
  const spec = await call('load_spec', { path });
  if (spec) { applySpec(spec); toast('已載入報告範本', 'ok'); }
});

// ═════════════════════════ 啟動 ═════════════════════════
(async function main() {
  const info = await call('get_info');
  if (info) {
    S.info = info;
    $('#datadir').textContent = info.data_dir; $('#datadir').title = `資料目錄:${info.data_dir}`;
    $('#ver').textContent = `v${info.version}`;
    if (!info.browser) toast('找不到 Edge / Chrome:無法輸出 PDF (HTML 與 Excel 不受影響)', 'err');
  }
  restoreOpts(); onOptsChange();
  await initReport();
  await loadDevices();
  paintPresets(); renderReportStatuses();
  if (await call('is_syncing', {}, { quiet: true })) setRunning(true, '同步中…');
  checkAllStatuses();
})();
