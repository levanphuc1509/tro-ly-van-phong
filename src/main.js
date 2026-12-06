// Giao diện 3 vùng – JavaScript thuần, không cần bước build.
const { invoke } = window.__TAURI__.core;
const dialog = window.__TAURI__.dialog;

const $ = (sel) => document.querySelector(sel);
const TEXT_EXT = ['txt', 'md'];
const OFFICE_LABEL = { docx: 'Word', doc: 'Word', xlsx: 'Excel', xls: 'Excel', pptx: 'PowerPoint', ppt: 'PowerPoint', pdf: 'PDF' };
const ACTIONS = { summarize: 'Tóm tắt', compare: 'Đối chiếu', find_clause: 'Tìm điều khoản', suggest_edit: 'Gợi ý sửa nháp', ask: 'Hỏi đáp' };

const state = {
  settings: null,
  root: '',
  tabs: [],            // { path, title, ext, kind: 'text'|'office', content?, dirty?, info? }
  active: null,
  selected: new Map(), // path -> tên file (nguồn cho AI)
  expanded: new Set(),
  answer: null,
  busy: false,
};

/* ---------- tiện ích DOM ---------- */
function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k === 'value' || k === 'checked') el[k] = v;
    else el.setAttribute(k, v === true ? '' : v);
  }
  el.append(...kids.flat().filter((x) => x != null && x !== false));
  return el;
}
let toastTimer;
function toast(msg) {
  const t = $('#toast');
  t.textContent = String(msg);
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 4500);
}
const baseName = (p) => p.split(/[\\/]/).pop();
const extOf = (name) => (name.includes('.') ? name.split('.').pop().toLowerCase() : '');

/* Modal tự dựng (alert/confirm/prompt gốc không đáng tin trong WebView) */
function showModal(title, body, buttons) {
  return new Promise((resolve) => {
    const close = (v) => { back.remove(); resolve(v); };
    const actions = h('div', { class: 'modal-actions' },
      buttons.map((b) => h('button', { class: 'btn' + (b.primary ? ' primary' : ''), onclick: async () => {
        const v = b.run ? await b.run() : null;
        if (v !== undefined) close(v);
      } }, b.label)));
    const back = h('div', { class: 'modal-back', onmousedown: (e) => e.target === back && close(null) },
      h('div', { class: 'modal' }, h('h2', {}, title), body, actions));
    $('#modal-root').append(back);
    back.querySelector('input,textarea')?.focus();
  });
}
function askText(title, label, def = '') {
  const input = h('input', { type: 'text', value: def });
  input.addEventListener('keydown', (e) => e.key === 'Enter' && e.target.closest('.modal').querySelector('.primary').click());
  return showModal(title, h('label', { class: 'field' }, h('span', {}, label), input), [
    { label: 'Huỷ', run: () => null },
    { label: 'Đồng ý', primary: true, run: () => input.value.trim() || undefined },
  ]);
}
const askConfirm = (title, msg) =>
  showModal(title, h('p', {}, msg), [
    { label: 'Huỷ', run: () => false },
    { label: 'Đồng ý', primary: true, run: () => true },
  ]);

/* ---------- Cột trái: Explorer ---------- */
async function refreshTree() {
  $('#ws-path').textContent = state.root;
  await renderDir($('#tree'), state.root, 0);
}

async function renderDir(container, path, depth) {
  let nodes;
  try { nodes = await invoke('list_dir', { path }); } catch (e) { return toast(e); }
  container.replaceChildren();
  for (const n of nodes) {
    const pad = `padding-left:${8 + depth * 14}px`;
    if (n.isDir) {
      const kids = h('div');
      const twisty = h('span', { class: 'twisty' }, state.expanded.has(n.path) ? '▾' : '▸');
      const row = h('div', { class: 'row', style: pad, onclick: async () => {
        if (state.expanded.has(n.path)) { state.expanded.delete(n.path); kids.replaceChildren(); twisty.textContent = '▸'; }
        else { state.expanded.add(n.path); twisty.textContent = '▾'; await renderDir(kids, n.path, depth + 1); }
      } }, twisty, h('span', { class: 'name' }, '📁 ' + n.name));
      container.append(row, kids);
      if (state.expanded.has(n.path)) await renderDir(kids, n.path, depth + 1);
    } else {
      const box = n.supported
        ? h('input', { type: 'checkbox', 'data-path': n.path, checked: state.selected.has(n.path), title: 'Dùng làm nguồn cho AI',
            onclick: (e) => e.stopPropagation(),
            onchange: (e) => { e.target.checked ? state.selected.set(n.path, n.name) : state.selected.delete(n.path); renderSources(); } })
        : h('span', { class: 'spacer-box' });
      container.append(h('div', { class: 'row' + (n.supported ? '' : ' unsupported'), style: pad, onclick: () => openFile(n) },
        h('span', { class: 'twisty' }), box, h('span', { class: 'name' }, '📄 ' + n.name)));
    }
  }
}

function currentFolder() {
  // Thư mục đích khi tạo mới: thư mục gốc (bản khung đơn giản; sau này theo mục đang chọn).
  return state.root;
}
async function newItem(kind) {
  const name = await askText(kind === 'file' ? 'Tạo file mới' : 'Tạo thư mục mới', 'Tên (có thể gõ tiếng Việt có dấu)');
  if (!name) return;
  try {
    const path = await invoke(kind === 'file' ? 'create_file' : 'create_dir', { parent: currentFolder(), name });
    await refreshTree();
    if (kind === 'file') await openByPath(path);
  } catch (e) { toast(e); }
}

/* ---------- Vùng giữa: Tabs ---------- */
async function openByPath(path) {
  const name = baseName(path);
  return openFile({ path, name, ext: extOf(name) });
}
async function openFile(n) {
  if (!state.tabs.some((t) => t.path === n.path)) {
    const tab = { path: n.path, title: n.name, ext: n.ext };
    if (TEXT_EXT.includes(n.ext)) {
      try { tab.content = await invoke('read_text_file', { path: n.path }); } catch (e) { return toast(e); }
      tab.kind = 'text'; tab.dirty = false;
    } else {
      tab.kind = 'office'; tab.label = OFFICE_LABEL[n.ext] || 'Tệp'; tab.info = null;
    }
    state.tabs.push(tab);
  }
  state.active = n.path;
  renderTabs();
}
async function closeTab(path) {
  const t = state.tabs.find((x) => x.path === path);
  if (t?.dirty && !(await askConfirm('Đóng tab', `“${t.title}” chưa được lưu. Đóng và bỏ thay đổi?`))) return;
  if (t?.info) invoke('office_close', { id: t.info.id }).catch(() => {});
  const i = state.tabs.findIndex((x) => x.path === path);
  state.tabs.splice(i, 1);
  if (state.active === path) state.active = state.tabs[Math.max(0, i - 1)]?.path ?? null;
  renderTabs();
}
function renderTabBar() {
  $('#tabs').replaceChildren(...state.tabs.map((t) =>
    h('div', { class: 'tab' + (t.path === state.active ? ' active' : ''), title: t.path, onclick: () => { state.active = t.path; renderTabs(); } },
      h('span', {}, (t.dirty ? '● ' : '') + t.title),
      h('button', { class: 'tab-close', title: 'Đóng', onclick: (e) => { e.stopPropagation(); closeTab(t.path); } }, '×'))));
}
function renderTabs() { renderTabBar(); renderBody(); }

async function saveTab(t) {
  try { await invoke('write_text_file', { path: t.path, content: t.content }); t.dirty = false; renderTabBar(); toast('Đã lưu'); }
  catch (e) { toast(e); }
}

function renderBody() {
  const body = $('#tab-body');
  const t = state.tabs.find((x) => x.path === state.active);
  if (!t) {
    body.replaceChildren(h('div', { class: 'card' }, h('h3', {}, 'Chưa có tab nào'),
      h('p', { class: 'hint' }, 'Chọn một file ở cột trái để xem/soạn. Tick ô vuông để dùng file đó làm nguồn cho AI.')));
    return;
  }
  if (t.kind === 'text') {
    const ta = h('textarea', { class: 'editor', spellcheck: 'false' });
    ta.value = t.content;
    ta.addEventListener('input', () => { t.content = ta.value; if (!t.dirty) { t.dirty = true; renderTabBar(); } });
    body.replaceChildren(
      h('div', { class: 'editor-bar' }, h('button', { class: 'btn', onclick: () => saveTab(t) }, '💾 Lưu (Ctrl+S)'),
        h('span', { class: 'badge' }, t.ext.toUpperCase())),
      ta);
  } else {
    body.replaceChildren(officeCard(t));
  }
}

// Khung OfficeTabManager phía giao diện: hiện trạng thái + nút mở. Về sau thay phần này bằng vùng docking.
function officeCard(t) {
  const status = h('div', { class: 'status' }, t.info ? t.info.note : 'Chưa mở');
  const btn = h('button', { class: 'btn primary', onclick: async () => {
    try { t.info = await invoke('office_open', { path: t.path }); status.textContent = t.info.note; }
    catch (e) { toast(e); }
  } }, 'Mở bằng ứng dụng mặc định');
  return h('div', { class: 'card' },
    h('span', { class: 'badge' }, t.label), h('h3', {}, t.title), status, btn,
    h('p', { class: 'hint' }, 'Bản khung: file Office mở bên ngoài. Bước sau sẽ gắn cửa sổ Office vào ngay trong tab này (win32_office).'));
}

/* ---------- Cột phải: AI Notebook ---------- */
function syncChecks() {
  document.querySelectorAll('.tree input[type=checkbox]').forEach((c) => (c.checked = state.selected.has(c.getAttribute('data-path'))));
}
function renderSources() {
  $('#src-count').textContent = state.selected.size;
  const list = $('#source-list');
  if (!state.selected.size) { list.replaceChildren(h('li', { class: 'empty' }, 'Chưa chọn file nào')); return; }
  list.replaceChildren(...[...state.selected].map(([path, name]) =>
    h('li', {}, h('span', { title: path }, name),
      h('button', { class: 'x', title: 'Bỏ chọn', onclick: () => { state.selected.delete(path); syncChecks(); renderSources(); } }, '✕'))));
}

async function ask(action) {
  if (state.busy) return;
  const sourcePaths = [...state.selected.keys()];
  const question = $('#question').value.trim();
  if (!sourcePaths.length) return toast('Hãy tick chọn ít nhất một file ở cột trái.');
  if ((action === 'ask' || action === 'find_clause') && !question) return toast('Hãy nhập nội dung vào ô câu hỏi.');
  state.busy = true;
  document.querySelectorAll('[data-action], #btn-ask').forEach((b) => (b.disabled = true));
  $('#answer').replaceChildren(h('p', { class: 'empty' }, 'Đang đọc nguồn và xử lý…'));
  try {
    state.answer = { ...(await invoke('ask_ai', { action, question, sourcePaths })), action };
    renderAnswer();
  } catch (e) { $('#answer').replaceChildren(); toast(e); }
  finally {
    state.busy = false;
    document.querySelectorAll('[data-action], #btn-ask').forEach((b) => (b.disabled = false));
  }
}

function renderAnswer() {
  const a = state.answer;
  const box = $('#answer');
  if (!a) return box.replaceChildren();
  box.replaceChildren(
    h('div', { class: 'sec-title' }, ACTIONS[a.action] || 'Câu trả lời'),
    h('div', { class: 'answer-text' }, a.text),
    a.citations.length ? h('div', { class: 'sec-title', style: 'margin-top:12px' }, 'Trích dẫn') : null,
    h('ul', { class: 'cites' }, a.citations.map((c, i) => {
      const entry = [...state.selected].find(([, name]) => name === c.file);
      return h('li', {},
        `[${i + 1}] `,
        entry ? h('a', { onclick: () => openByPath(entry[0]) }, c.file) : h('b', {}, c.file),
        ` — ${c.locator}`,
        c.quote ? h('span', { class: 'q' }, `“${c.quote}”`) : null);
    })),
    ...(a.warnings || []).map((w) => h('div', { class: 'warn' }, '⚠ ' + w)),
    h('button', { class: 'btn', onclick: saveNote }, '💾 Lưu thành ghi chú'));
}

async function saveNote() {
  const a = state.answer;
  if (!a) return;
  const firstSrc = [...state.selected.values()][0] || '';
  const title = await askText('Lưu thành ghi chú', 'Tên ghi chú (lưu vào “04_GhiChu_Va_DoiChieu”, không ghi đè file gốc)',
    `${ACTIONS[a.action] || 'Hỏi đáp'} - ${firstSrc.replace(/\.[^.]+$/, '')}`);
  if (!title) return;
  const cites = a.citations.map((c, i) => `${i + 1}. **${c.file}** — ${c.locator}${c.quote ? `: “${c.quote}”` : ''}`).join('\n');
  const md = `# ${title}\n\n${a.text}\n\n## Nguồn trích dẫn\n${cites || '(không có)'}\n`;
  try {
    const path = await invoke('save_note', { title, content: md });
    toast('Đã lưu: ' + baseName(path));
    await refreshTree();
    await openByPath(path);
  } catch (e) { toast(e); }
}

/* ---------- Cài đặt nhanh ---------- */
async function openSettings() {
  const s = state.settings;
  const ws = h('input', { type: 'text', value: s.workspaceDir });
  const ep = h('input', { type: 'text', value: s.apiEndpoint });
  const key = h('input', { type: 'password', value: s.apiKey, placeholder: 'sk-…' });
  const model = h('input', { type: 'text', value: s.model });
  const mock = h('input', { type: 'checkbox', checked: s.useMock });
  const body = h('div', {},
    h('label', { class: 'field' }, h('span', {}, 'Thư mục làm việc'),
      h('div', { class: 'inline' }, ws, h('button', { class: 'btn', onclick: async () => {
        const dir = await dialog.open({ directory: true, multiple: false, title: 'Chọn thư mục làm việc' });
        if (dir) ws.value = dir;
      } }, 'Chọn…'))),
    h('label', { class: 'field' }, h('span', {}, 'API endpoint (chuẩn OpenAI-compatible)'), ep),
    h('label', { class: 'field' }, h('span', {}, 'API key'), key),
    h('label', { class: 'field' }, h('span', {}, 'Tên mô hình'), model),
    h('label', { class: 'field' }, h('span', {}, 'Chế độ thử nghiệm'), h('div', {}, mock, ' Dùng AI mô phỏng (không gọi mạng)')));
  const saved = await showModal('Cài đặt nhanh', body, [
    { label: 'Huỷ', run: () => null },
    { label: 'Lưu', primary: true, run: async () => {
      try {
        return await invoke('save_settings', { settings: {
          workspaceDir: ws.value.trim(), apiEndpoint: ep.value.trim(), apiKey: key.value,
          model: model.value.trim(), useMock: mock.checked } });
      } catch (e) { toast(e); return undefined; }
    } },
  ]);
  if (!saved) return;
  const changed = saved.workspaceDir !== state.root;
  state.settings = saved;
  if (changed) {
    state.root = saved.workspaceDir;
    state.tabs = []; state.active = null; state.selected.clear(); state.expanded.clear(); state.answer = null;
    renderTabs(); renderSources(); renderAnswer();
  }
  await refreshTree();
  toast('Đã lưu cài đặt');
}

/* ---------- Khởi động ---------- */
async function init() {
  state.settings = await invoke('get_settings');
  state.root = state.settings.workspaceDir;
  $('#btn-settings').onclick = openSettings;
  $('#btn-new-file').onclick = () => newItem('file');
  $('#btn-new-dir').onclick = () => newItem('dir');
  $('#btn-refresh').onclick = refreshTree;
  $('#btn-ask').onclick = () => ask('ask');
  document.querySelectorAll('[data-action]').forEach((b) => (b.onclick = () => ask(b.dataset.action)));
  window.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      const t = state.tabs.find((x) => x.path === state.active);
      if (t?.kind === 'text') saveTab(t);
    }
  });
  renderTabs(); renderSources();
  await refreshTree();
}
init().catch((e) => toast(e));
