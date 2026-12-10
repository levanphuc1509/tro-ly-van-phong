// Giao diện Trợ Lý Văn Phòng – HTML/CSS/JS thuần, chữ rõ, tối ưu nhẹ RAM/CPU cho Intel Celeron G1840.
const { invoke } = window.__TAURI__.core;
const dialog = window.__TAURI__.dialog;

const $ = (sel) => document.querySelector(sel);
const TEXT_EXT = ['txt', 'md'];
const IMAGE_EXT = ['jpg', 'jpeg', 'png', 'webp', 'bmp'];
const OFFICE_LABEL = {
  docx: 'Văn bản Word', doc: 'Văn bản Word',
  xlsx: 'Bảng tính Excel', xls: 'Bảng tính Excel',
  pptx: 'Trình chiếu PowerPoint', ppt: 'Trình chiếu PowerPoint',
  pdf: 'Tài liệu PDF',
  jpg: 'Ảnh chụp tài liệu', jpeg: 'Ảnh chụp tài liệu', png: 'Ảnh chụp tài liệu', webp: 'Ảnh chụp tài liệu',
};
const ACTIONS = {
  summarize: 'Tóm tắt ý chính',
  compare: 'Đối chiếu văn bản',
  find_clause: 'Tìm điều khoản / số liệu',
  suggest_edit: 'Góp ý bản dự thảo',
  ask: 'Trả lời theo tài liệu',
  gov_search: 'Tra cứu Cổng thông tin Nhà nước',
};
const TARGET_FOLDERS = [
  { id: '01_VanBan_Luat', label: '01 · Văn bản & Luật' },
  { id: '02_TaiLieu_ThamKhao', label: '02 · Tài liệu tham khảo' },
  { id: '03_Ban_DuThao', label: '03 · Bản dự thảo / Tờ trình' },
  { id: '04_GhiChu_Va_DoiChieu', label: '04 · Ghi chú & Đối chiếu' },
  { id: '05_Ban_SaoLuu', label: '05 · Bản sao lưu' },
];

const state = {
  settings: null,
  roots: [],           // [{ label, path, isPrimary }]
  tabs: [],            // tab thường hoặc tab đặc biệt: '__triage__', '__converter__'
  active: null,
  selected: new Map(), // path -> tên file (nguồn cho AI)
  expanded: new Set(),
  answer: null,
  lastQuestion: '',
  busy: false,
  converterPreview: null,
};

/* ---------- Tiện ích DOM ---------- */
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
  toastTimer = setTimeout(() => (t.hidden = true), 5200);
}
const baseName = (p) => p.split(/[\\/]/).pop();
const extOf = (name) => (name.includes('.') ? name.split('.').pop().toLowerCase() : '');

function updateAiBadge() {
  const b = $('#ai-badge');
  if (!state.settings) return;
  if (state.settings.useMock || !state.settings.apiKey?.trim()) {
    b.textContent = '🧪 Chế độ dùng thử (chưa gắn khóa Gemini)';
    b.className = 'status-pill';
  } else {
    b.textContent = `✨ Gemini sẵn sàng (${state.settings.model || 'gemini-2.5-flash'})`;
    b.className = 'status-pill ready';
  }
}

/* ---------- Hộp thoại Modal ---------- */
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
  input.addEventListener('keydown', (e) => e.key === 'Enter' && e.target.closest('.modal').querySelector('.primary')?.click());
  return showModal(title, h('label', { class: 'field' }, h('span', {}, label), input), [
    { label: 'Huỷ', run: () => null },
    { label: 'Đồng ý', primary: true, run: () => input.value.trim() || undefined },
  ]);
}
const askConfirm = (title, msg) =>
  showModal(title, h('p', { style: 'line-height:1.6' }, msg), [
    { label: 'Huỷ', run: () => false },
    { label: 'Đồng ý', primary: true, run: () => true },
  ]);

/* ---------- Cột trái: Đa thư mục & Tìm kiếm toàn máy ---------- */
async function refreshTree() {
  state.roots = await invoke('list_roots');
  const tree = $('#tree');
  tree.replaceChildren();
  for (const r of state.roots) {
    if (r.isPrimary && !state.expanded.size) state.expanded.add(r.path);
    const kids = h('div');
    const isOpen = state.expanded.has(r.path);
    const arrow = h('span', {}, isOpen ? '▾' : '▸');
    const header = h('div', { class: 'root-header', title: r.path, onclick: async () => {
      if (state.expanded.has(r.path)) {
        state.expanded.delete(r.path);
        kids.replaceChildren();
        arrow.textContent = '▸';
      } else {
        state.expanded.add(r.path);
        arrow.textContent = '▾';
        await renderDir(kids, r.path, 0);
      }
    } }, arrow, h('span', {}, r.label));
    tree.append(header, kids);
    if (isOpen) await renderDir(kids, r.path, 0);
  }
}

function buildFileRow(n, padStyle, showFullHint = false) {
  const isSecret = Boolean(n.secretHint);
  const canSelectForAi = n.supported && !isSecret;
  const box = canSelectForAi
    ? h('input', {
        type: 'checkbox', 'data-path': n.path, checked: state.selected.has(n.path),
        title: 'Tick chọn để AI đọc tài liệu này',
        onclick: (e) => e.stopPropagation(),
        onchange: (e) => {
          e.target.checked ? state.selected.set(n.path, n.name) : state.selected.delete(n.path);
          renderSources();
        },
      })
    : h('span', { class: 'spacer-box', title: isSecret ? `Đã khoá gửi AI (${n.secretHint})` : '' }, isSecret ? '🔒' : '');

  const icon = IMAGE_EXT.includes(n.ext) ? '🖼 ' : n.ext === 'xlsx' || n.ext === 'xls' ? '📊 ' : '📄 ';
  return h('div', {
    class: 'row' + (n.supported || n.convertible ? '' : ' unsupported') + (isSecret ? ' secret' : ''),
    style: padStyle,
    title: showFullHint ? n.path : (n.secretHint ? `🔒 ${n.secretHint} — Không gửi lên AI` : n.path),
    onclick: () => openFile(n),
  },
    h('span', { class: 'twisty' }),
    box,
    h('span', { class: 'name' }, icon + n.name),
    isSecret ? h('span', { class: 'tag-secret' }, 'MẬT') : null
  );
}

async function renderDir(container, path, depth) {
  let nodes;
  try { nodes = await invoke('list_dir', { path }); } catch (e) { return toast(e); }
  container.replaceChildren();
  for (const n of nodes) {
    const pad = `padding-left:${10 + depth * 14}px`;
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
      container.append(buildFileRow(n, pad));
    }
  }
}

let searchTimer;
function setupSearch() {
  const input = $('#global-search');
  const box = $('#search-results');
  input.addEventListener('input', () => {
    clearTimeout(searchTimer);
    const q = input.value.trim();
    if (!q) { box.hidden = true; box.replaceChildren(); return; }
    searchTimer = setTimeout(async () => {
      try {
        const list = await invoke('search_files_global', { query: q });
        box.hidden = false;
        box.replaceChildren(
          h('div', { class: 'search-head' },
            h('span', {}, `Tìm thấy ${list.length} kết quả`),
            h('button', { class: 'x', style: 'border:0;background:none;cursor:pointer', onclick: () => { input.value = ''; box.hidden = true; } }, 'Đóng ✕')),
          ...(list.length
            ? list.map((n) => n.isDir
                ? h('div', { class: 'row', onclick: () => toast('Thư mục: ' + n.path) }, '📁 ' + n.name)
                : buildFileRow(n, 'padding-left:10px', true))
            : [h('div', { class: 'empty', style: 'padding:8px 12px' }, 'Không tìm thấy file nào khớp tên.')])
        );
      } catch (e) { toast(e); }
    }, 220);
  });
}

async function newItem(kind) {
  const name = await askText(
    kind === 'file' ? 'Tạo ghi chú mới' : 'Tạo thư mục mới',
    'Nhập tên (gõ tiếng Việt có dấu bình thường, lưu vào Hồ sơ công việc chính)'
  );
  if (!name) return;
  try {
    const path = await invoke(kind === 'file' ? 'create_file' : 'create_dir', {
      parent: state.settings.workspaceDir,
      name,
    });
    await refreshTree();
    if (kind === 'file') await openByPath(path);
  } catch (e) { toast(e); }
}

/* ---------- Vùng giữa: Quản lý Tab ---------- */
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
      tab.kind = 'office'; tab.label = OFFICE_LABEL[n.ext] || 'Tệp tài liệu'; tab.info = null;
    }
    state.tabs.push(tab);
  }
  state.active = n.path;
  renderTabs();
}

function openSpecialTab(id, title, kind) {
  if (!state.tabs.some((t) => t.path === id)) {
    state.tabs.push({ path: id, title, kind });
  }
  state.active = id;
  renderTabs();
}

async function closeTab(path) {
  const t = state.tabs.find((x) => x.path === path);
  if (t?.dirty && !(await askConfirm('Đóng tab', `“${t.title}” chưa lưu thay đổi. Bạn vẫn muốn đóng?`))) return;
  if (t?.info) invoke('office_close', { id: t.info.id }).catch(() => {});
  // Giải phóng ngay chuỗi ảnh preview Base64 khỏi RAM khi đóng tab Chuyển đổi
  if (path === '__converter__') state.converterPreview = null;
  const i = state.tabs.findIndex((x) => x.path === path);
  state.tabs.splice(i, 1);
  if (state.active === path) state.active = state.tabs[Math.max(0, i - 1)]?.path ?? null;
  renderTabs();
}

function renderTabBar() {
  $('#tabs').replaceChildren(...state.tabs.map((t) =>
    h('div', { class: 'tab' + (t.path === state.active ? ' active' : ''), title: t.path, onclick: () => { state.active = t.path; renderTabs(); } },
      h('span', {}, (t.dirty ? '● ' : '') + t.title),
      h('button', { class: 'tab-close', title: 'Đóng tab', onclick: (e) => { e.stopPropagation(); closeTab(t.path); } }, '×'))));
}
function renderTabs() { renderTabBar(); renderBody(); }

async function saveTab(t) {
  try { await invoke('write_text_file', { path: t.path, content: t.content }); t.dirty = false; renderTabBar(); toast('Đã lưu thành công'); }
  catch (e) { toast(e); }
}

function renderBody() {
  const body = $('#tab-body');
  const t = state.tabs.find((x) => x.path === state.active);
  if (!t) {
    body.replaceChildren(
      h('div', { class: 'card' },
        h('span', { class: 'badge' }, 'Bàn làm việc'),
        h('h3', {}, 'Chào mừng đến với Trợ Lý Văn Phòng'),
        h('p', { class: 'hint' },
          '• Gõ ô Tìm nhanh bên trái để định vị ngay tài liệu ở Zalo, Tải về, Màn hình chính.\n' +
          '• Tick ô vuông cạnh tên file để nhờ AI tóm tắt, đối chiếu (tài liệu đóng dấu MẬT được tự động khóa bảo vệ).'),
        h('div', { class: 'card-actions' },
          h('button', { class: 'btn primary', onclick: () => openTriageTab() }, '📥 Dọn & Phân loại file mới'),
          h('button', { class: 'btn accent-outline', onclick: () => openConverterTab() }, '🔄 Đổi Ảnh / PDF ↔ Word, Excel')
        )
      )
    );
    return;
  }
  if (t.kind === 'triage') { renderTriagePanel(body); return; }
  if (t.kind === 'converter') { renderConverterPanel(body); return; }
  if (t.kind === 'text') {
    const ta = h('textarea', { class: 'editor', spellcheck: 'false' });
    ta.value = t.content;
    ta.addEventListener('input', () => { t.content = ta.value; if (!t.dirty) { t.dirty = true; renderTabBar(); } });
    body.replaceChildren(
      h('div', { class: 'editor-bar' },
        h('button', { class: 'btn primary', onclick: () => saveTab(t) }, '💾 Lưu lại (Ctrl+S)'),
        h('span', { class: 'badge' }, t.ext.toUpperCase())),
      ta);
  } else {
    body.replaceChildren(officeCard(t));
  }
}

function officeCard(t) {
  const status = h('div', { class: 'status' }, t.info ? t.info.note : 'Nhấn nút bên dưới để mở hoặc chuyển đổi định dạng');
  const isWordOrExcel = ['doc', 'docx', 'xls', 'xlsx'].includes(t.ext);
  const isImgOrPdf = IMAGE_EXT.includes(t.ext) || t.ext === 'pdf';

  const openBtn = h('button', { class: 'btn primary', onclick: async () => {
    try { t.info = await invoke('office_open', { path: t.path }); status.textContent = t.info.note; }
    catch (e) { toast(e); }
  } }, '📂 Mở bằng phần mềm trên máy');

  const toPdfBtn = isWordOrExcel
    ? h('button', { class: 'btn accent-outline', onclick: async () => {
        status.textContent = '⏳ Đang gọi Microsoft Office xuất bản PDF chuẩn 100% phông chữ…';
        try {
          const out = await invoke('export_office_to_pdf', { path: t.path });
          status.textContent = '✅ Đã xuất PDF: ' + out;
          toast('Đã xuất PDF chuẩn vào thư mục 06_KetQua_ChuyenDoi');
          await refreshTree();
        } catch (e) { status.textContent = String(e); toast(e); }
      } }, '📄 Xuất sang PDF chuẩn (giữ 100% căn lề)')
    : null;

  const toOfficeBtn = isImgOrPdf
    ? h('button', { class: 'btn accent-outline', onclick: () => openConverterTab(t.path) },
        '🔄 Chuyển sang Word (.docx) / Excel (.xlsx)')
    : null;

  return h('div', { class: 'card' },
    h('span', { class: 'badge' }, t.label),
    h('h3', {}, t.title),
    h('p', { style: 'font-size:12.5px;color:var(--muted);word-break:break-all;margin:4px 0' }, t.path),
    status,
    h('div', { class: 'card-actions' }, openBtn, toPdfBtn, toOfficeBtn)
  );
}

/* ---------- Bàn 1: Hộp thư Phân loại & Cổng kiểm duyệt Văn bản Mật ---------- */
function openTriageTab() {
  openSpecialTab('__triage__', '📥 Phân loại & Kiểm duyệt Mật', 'triage');
}

async function renderTriagePanel(container) {
  container.replaceChildren(h('div', { class: 'work-panel' }, h('p', { class: 'empty' }, 'Đang quét Offline 100% các file mới nhận (Zalo, Tải về, Màn hình chính)…')));
  let items = [];
  let history = [];
  try {
    [items, history] = await Promise.all([invoke('scan_triage_inbox'), invoke('list_undo_history')]);
  } catch (e) {
    container.replaceChildren(h('div', { class: 'work-panel' }, h('div', { class: 'warn' }, String(e))));
    return;
  }

  const rowsState = items.map((it) => ({
    ...it,
    checked: !it.isSecret,
    folder: it.suggestedFolder,
    newName: it.suggestedName,
  }));

  const applySelected = async () => {
    const plans = rowsState
      .filter((r) => r.checked)
      .map((r) => ({ sourcePath: r.path, targetSubfolder: r.folder, newFileName: r.newName.trim() || r.fileName }));
    if (!plans.length) return toast('Hãy tick chọn ít nhất một file muốn sắp xếp.');
    try {
      const done = await invoke('apply_triage_moves', { plans });
      toast(`✅ Đã sắp xếp gọn ${done.length} file vào Hồ sơ công việc!`);
      await refreshTree();
      renderTriagePanel(container);
    } catch (e) { toast(e); }
  };

  const panel = h('div', { class: 'work-panel' },
    h('div', { class: 'work-head' },
      h('div', {},
        h('h2', {}, '📥 Hộp thư chờ duyệt & Chốt chặn Văn bản Mật (Quét Offline)'),
        h('p', {}, 'Ứng dụng tự kiểm tra trên máy trước. Những file nghi ngờ MẬT được khoá lại — chưa có bất kỳ dữ liệu nào gửi lên mạng.')
      ),
      h('div', { style: 'display:flex;gap:8px' },
        h('button', { class: 'btn', onclick: () => renderTriagePanel(container) }, '↻ Quét lại'),
        h('button', { class: 'btn primary', onclick: applySelected }, '✔ Đổi tên & Xếp vào thư mục đã chọn')
      )
    ),
    rowsState.length
      ? h('div', { class: 'triage-list' }, ...rowsState.map((r) => {
          const chk = h('input', { type: 'checkbox', checked: r.checked, onchange: (e) => (r.checked = e.target.checked) });
          const sel = h('select', { onchange: (e) => (r.folder = e.target.value) },
            ...TARGET_FOLDERS.map((f) => h('option', { value: f.id, selected: f.id === r.folder }, f.label)));
          const nameInput = h('input', { type: 'text', value: r.newName, oninput: (e) => (r.newName = e.target.value), title: 'Tên file mới gọn sạch dễ tìm' });

          return h('div', { class: 'triage-item' + (r.isSecret ? ' is-secret' : '') },
            h('div', { class: 'triage-top' },
              chk,
              h('span', { class: 'triage-name' }, r.fileName),
              r.isSecret
                ? h('span', { class: 'tag-secret' }, `🔒 NGHI NGỜ MẬT (${r.secretReason}) — KHÔNG GỬI AI`)
                : h('span', { class: 'badge' }, r.sourceLabel),
              h('span', { class: 'triage-meta' }, `${r.sizeKb} KB · ${r.modifiedStr}`),
              h('button', { class: 'btn', style: 'margin-left:auto;padding:3px 9px;font-size:13px', onclick: () => invoke('office_open', { path: r.path }).catch(toast) }, 'Xem file gốc')
            ),
            r.localPreview ? h('div', { class: 'preview-snippet' }, 'Xem nhanh trên máy: ' + r.localPreview) : null,
            h('div', { class: 'triage-controls' }, sel, nameInput)
          );
        }))
      : h('p', { class: 'empty' }, 'Không có file mới nào trong Tải về / Zalo / Màn hình chính.'),

    history.length
      ? h('div', { class: 'undo-box' },
          h('div', { class: 'sec-title' }, '↩ Lịch sử sắp xếp gần đây (Bấm Hoàn tác nếu chuyển nhầm)'),
          ...history.slice(0, 8).map((u) =>
            h('div', { class: 'undo-row' },
              h('span', {}, `${u.timestamp}: ${baseName(u.fromPath)} → ${baseName(u.toPath)}`),
              h('button', { class: 'btn', style: 'padding:3px 10px;font-size:13px', onclick: async () => {
                try {
                  await invoke('undo_triage_move', { id: u.id });
                  toast('↩ Đã hoàn tác, trả file về đúng vị trí cũ!');
                  await refreshTree();
                  renderTriagePanel(container);
                } catch (e) { toast(e); }
              } }, '↩ Hoàn tác')
            ))
        )
      : null
  );

  container.replaceChildren(panel);
}

/* ---------- Bàn 2: Chuyển đổi Ảnh / PDF <-> Word, Excel (Có nén ảnh & Đối chiếu 2 bên) ---------- */
async function openConverterTab(initialPath = null) {
  openSpecialTab('__converter__', '🔄 Đổi Ảnh / PDF ↔ Word, Excel', 'converter');
  if (initialPath) {
    await runPreviewConversion(initialPath);
  }
}

async function pickAndConvertFile() {
  const picked = await dialog.open({
    multiple: false,
    title: 'Chọn Ảnh chụp công văn, PDF hoặc Word/Excel',
    filters: [{ name: 'Tài liệu & Ảnh', extensions: ['jpg', 'jpeg', 'png', 'webp', 'pdf', 'docx', 'doc', 'xlsx', 'xls'] }],
  });
  if (!picked) return;
  const ext = extOf(picked);
  if (['doc', 'docx', 'xls', 'xlsx'].includes(ext)) {
    toast('⏳ Đang xuất sang PDF chuẩn qua Microsoft Office…');
    try {
      const out = await invoke('export_office_to_pdf', { path: picked });
      toast('✅ Đã lưu PDF tại: ' + out);
      await refreshTree();
      await openByPath(out);
    } catch (e) { toast(e); }
  } else {
    await runPreviewConversion(picked);
  }
}

async function runPreviewConversion(path) {
  state.converterPreview = { loading: true, path };
  renderBody();
  try {
    const res = await invoke('preview_convert_to_office', { path, allowOverrideSecret: false });
    state.converterPreview = res;
  } catch (e) {
    state.converterPreview = { error: String(e), path };
    toast(e);
  }
  renderBody();
}

function renderConverterPanel(container) {
  const p = state.converterPreview;

  const header = h('div', { class: 'work-head' },
    h('div', {},
      h('h2', {}, '🔄 Chuyển đổi Ảnh chụp Zalo / PDF ↔ Word (.docx) & Excel (.xlsx)'),
      h('p', {}, 'Ảnh chụp được tự động nén gọn nhẹ trên máy trước khi nhận diện. Kiểm tra đối chiếu 2 bên rồi bấm Lưu.')
    ),
    h('div', { style: 'display:flex;gap:8px' },
      h('button', { class: 'btn primary', onclick: pickAndConvertFile }, '📂 Chọn Ảnh / PDF / Word / Excel…')
    )
  );

  if (!p) {
    container.replaceChildren(h('div', { class: 'work-panel' }, header,
      h('div', { class: 'card' },
        h('h3', {}, 'Chọn tệp để bắt đầu chuyển đổi'),
        h('p', { class: 'hint' },
          '• Ảnh chụp giấy tờ / bảng số liệu (.jpg, .png) → Xuất ra Word căn lề chuẩn hoặc Excel giữ đúng con số tính tổng SUM.\n' +
          '• File Word / Excel → Xuất ra PDF giữ nguyên 100% phông chữ, quốc hiệu, bảng biểu.'),
        h('button', { class: 'btn primary', style: 'margin-top:10px', onclick: pickAndConvertFile }, '📂 Chọn tệp trên máy')
      )
    ));
    return;
  }

  if (p.loading) {
    container.replaceChildren(h('div', { class: 'work-panel' }, header,
      h('p', { class: 'empty' }, `⏳ Đang tối ưu dung lượng & nhận diện chữ/bảng biểu từ “${baseName(p.path)}”…`)));
    return;
  }

  if (p.error) {
    container.replaceChildren(h('div', { class: 'work-panel' }, header,
      h('div', { class: 'warn' }, p.error)));
    return;
  }

  const doc = p.structured;
  const stemDefault = p.sourceName.replace(/\.[^.]+$/, '');
  const nameInput = h('input', { type: 'text', value: stemDefault, style: 'padding:6px 10px;border:1px solid var(--line);border-radius:6px;min-width:240px' });

  const saveAs = async (fmt) => {
    try {
      const out = await invoke('save_structured_as_office', {
        structured: doc,
        targetFormat: fmt,
        desiredName: nameInput.value.trim() || stemDefault,
      });
      toast(`✅ Đã tạo file .${fmt.toUpperCase()} trong 06_KetQua_ChuyenDoi!`);
      await refreshTree();
      await invoke('office_open', { path: out }).catch(() => {});
    } catch (e) { toast(e); }
  };

  // Cho phép mẹ sửa trực tiếp nội dung đoạn văn hoặc ô bảng ngay trên màn hình đối chiếu trước khi xuất file!
  const titleInput = h('input', {
    type: 'text', value: doc.title || '',
    style: 'width:100%;font-weight:700;padding:6px 8px;border:1px solid var(--line);border-radius:6px',
    oninput: (e) => (doc.title = e.target.value),
  });
  const paraArea = h('textarea', {
    rows: 8,
    style: 'width:100%;padding:8px;border:1px solid var(--line);border-radius:6px;line-height:1.55',
    oninput: (e) => (doc.paragraphs = e.target.value.split('\n')),
  });
  paraArea.value = (doc.paragraphs || []).join('\n');

  const compareView = h('div', { class: 'split-compare' },
    // Cột trái: Ảnh / File gốc
    h('div', { class: 'compare-col' },
      h('h4', {}, `📄 Bản gốc: ${p.sourceName}`),
      doc.statsNote ? h('div', { class: 'preview-snippet' }, '⚡ ' + doc.statsNote) : null,
      p.previewDataUrl
        ? h('img', { class: 'compare-img', src: p.previewDataUrl, alt: p.sourceName })
        : h('div', { class: 'preview-snippet' },
            'Tệp PDF kỹ thuật số — đã trích xuất trực tiếp lớp chữ trên máy. ',
            h('button', { class: 'btn', onclick: () => invoke('office_open', { path: p.sourcePath }).catch(toast) }, 'Mở PDF gốc để đối chiếu'))
    ),
    // Cột phải: Kết quả bóc tách có tô vàng chỗ chưa chắc chắn + cho phép sửa nhanh
    h('div', { class: 'compare-col' },
      h('h4', {}, '✏ Kết quả nhận diện (có thể sửa trực tiếp trước khi lưu)'),
      doc.uncertainItems?.length
        ? h('div', { class: 'uncertain-box' },
            h('b', {}, '⚠ Chỗ chữ mờ / dấu đè cần kiểm tra lại:'),
            h('ul', { style: 'margin:6px 0 0;padding-left:18px' },
              ...doc.uncertainItems.map((u) => h('li', {}, u))))
        : null,
      h('label', { class: 'field' }, h('span', {}, 'Tiêu đề văn bản'), titleInput),
      h('label', { class: 'field' }, h('span', {}, 'Nội dung đoạn văn'), paraArea),
      ...(doc.tables || []).map((tbl, ti) =>
        h('div', {},
          h('div', { style: 'font-weight:700;margin-bottom:4px' }, `📊 ${tbl.title || 'Bảng số liệu ' + (ti + 1)}`),
          h('table', { class: 'preview-table' },
            ...(tbl.rows || []).map((row, ri) =>
              h('tr', {}, ...(row || []).map((cell, ci) =>
                h('td', {
                  contenteditable: 'true',
                  oninput: (e) => { tbl.rows[ri][ci] = e.target.textContent; },
                }, cell)
              ))
            )
          )
        )
      )
    )
  );

  const saveBar = h('div', { style: 'display:flex;align-items:center;gap:10px;flex-wrap:wrap;padding-top:6px;border-top:1px solid var(--line)' },
    h('span', { style: 'font-weight:600' }, 'Tên file lưu ra:'),
    nameInput,
    h('button', { class: 'btn primary', onclick: () => saveAs('docx') }, '📘 Lưu thành Word (.docx) & Mở'),
    h('button', { class: 'btn primary', style: 'background:#047857;border-color:#047857', onclick: () => saveAs('xlsx') }, '📗 Lưu thành Excel (.xlsx tính SUM được) & Mở')
  );

  container.replaceChildren(h('div', { class: 'work-panel' }, header, compareView, saveBar));
}

/* ---------- Cột phải: Hỏi đáp AI chống bịa đặt & Tra cứu Web Nhà nước ---------- */
function syncChecks() {
  document.querySelectorAll('input[type=checkbox][data-path]').forEach((c) => {
    c.checked = state.selected.has(c.getAttribute('data-path'));
  });
}
function renderSources() {
  $('#src-count').textContent = state.selected.size;
  const list = $('#source-list');
  if (!state.selected.size) {
    list.replaceChildren(h('li', { class: 'empty' }, 'Chưa tick chọn tài liệu nào ở cột trái'));
    return;
  }
  list.replaceChildren(...[...state.selected].map(([path, name]) =>
    h('li', {}, h('span', { title: path }, '📄 ' + name),
      h('button', { class: 'x', title: 'Bỏ chọn', onclick: () => { state.selected.delete(path); syncChecks(); renderSources(); } }, '✕'))));
}

async function ask(action) {
  if (state.busy) return;
  const sourcePaths = [...state.selected.keys()];
  const question = $('#question').value.trim();
  if (!sourcePaths.length) return toast('Hãy tick chọn ít nhất một tài liệu ở cột bên trái để AI đọc.');
  if ((action === 'ask' || action === 'find_clause') && !question) return toast('Hãy nhập câu hỏi vào ô bên dưới.');
  state.busy = true;
  state.lastQuestion = question;
  setAskButtonsDisabled(true);
  $('#answer').replaceChildren(h('p', { class: 'empty' }, '⏳ Đang đối chiếu từng trang tài liệu trên máy…'));
  try {
    state.answer = { ...(await invoke('ask_ai', { action, question, sourcePaths })), action };
    renderAnswer();
  } catch (e) { $('#answer').replaceChildren(); toast(e); }
  finally {
    state.busy = false;
    setAskButtonsDisabled(false);
  }
}

async function askGovWeb(customQuestion) {
  if (state.busy) return;
  const question = (customQuestion ?? $('#question').value).trim();
  if (!question) return toast('Hãy nhập nội dung văn bản/quy định cần tra cứu vào ô câu hỏi.');
  const ok = await askConfirm(
    'Xác nhận tra cứu Cổng thông tin Nhà nước',
    `Bạn cho phép gửi câu hỏi:\n“${question}”\nđể tra cứu trên các trang chính thống (chinhphu.vn, vbpl.vn, dichvucong.gov.vn, *.gov.vn)?\n\n(Lưu ý: Chỉ gửi câu hỏi này, KHÔNG gửi kèm file tài liệu trong máy của bạn ra ngoài).`
  );
  if (!ok) return;

  state.busy = true;
  setAskButtonsDisabled(true);
  $('#answer').replaceChildren(h('p', { class: 'empty' }, '🏛 Đang tra cứu trên các Cổng thông tin chính thống của Nhà nước…'));
  try {
    state.answer = { ...(await invoke('search_gov_web', { question })), action: 'gov_search' };
    renderAnswer();
  } catch (e) { $('#answer').replaceChildren(); toast(e); }
  finally {
    state.busy = false;
    setAskButtonsDisabled(false);
  }
}

function setAskButtonsDisabled(dis) {
  document.querySelectorAll('[data-action], #btn-ask, #btn-gov-direct').forEach((b) => (b.disabled = dis));
}

function renderAnswer() {
  const a = state.answer;
  const box = $('#answer');
  if (!a) return box.replaceChildren();
  box.replaceChildren(
    h('div', { class: 'sec-title' }, ACTIONS[a.action] || 'Kết quả'),
    h('div', { class: 'answer-text' }, a.text),

    // Cơ chế Tầng 2: Nếu tài liệu trên máy không có, lễ phép hỏi ý kiến trước khi tìm trên Web Nhà nước
    a.notFoundInLocal
      ? h('div', { class: 'gov-prompt-box' },
          h('p', {}, '🏛 Trong tài liệu trên máy không có thông tin này. Bạn có muốn tìm trên Cổng thông tin chính thức của Nhà nước không?'),
          h('button', { class: 'btn primary', onclick: () => askGovWeb(state.lastQuestion || $('#question').value) },
            '🔍 Đồng ý tìm trên chinhphu.vn / vbpl.vn / .gov.vn')
        )
      : null,

    a.citations?.length ? h('div', { class: 'sec-title', style: 'margin-top:12px' }, 'Nguồn trích dẫn đối chiếu') : null,
    h('ul', { class: 'cites' }, (a.citations || []).map((c, i) => {
      const entry = [...state.selected].find(([, name]) => name === c.file);
      const linkEl = c.url
        ? h('a', { onclick: () => invoke('open_external_url', { url: c.url }).catch(toast), title: c.url }, '🌐 ' + c.file)
        : entry
          ? h('a', { onclick: () => openByPath(entry[0]) }, c.file)
          : h('b', {}, c.file);
      return h('li', {},
        `[${i + 1}] `, linkEl, ` — ${c.locator}`,
        c.quote ? h('span', { class: 'q' }, `“${c.quote}”`) : null);
    })),
    ...(a.warnings || []).map((w) => h('div', { class: 'warn' }, w)),
    h('div', { class: 'answer-actions' },
      h('button', { class: 'btn', onclick: saveNote }, '💾 Lưu câu trả lời thành ghi chú'))
  );
}

async function saveNote() {
  const a = state.answer;
  if (!a) return;
  const firstSrc = [...state.selected.values()][0] || 'TraCuu';
  const title = await askText('Lưu thành ghi chú', 'Tên ghi chú (lưu vào “04_GhiChu_Va_DoiChieu”, không bao giờ ghi đè file gốc)',
    `${ACTIONS[a.action] || 'Hỏi đáp'} - ${firstSrc.replace(/\.[^.]+$/, '')}`);
  if (!title) return;
  const cites = (a.citations || []).map((c, i) =>
    `${i + 1}. **${c.file}** — ${c.locator}${c.url ? ` (${c.url})` : ''}${c.quote ? `: “${c.quote}”` : ''}`
  ).join('\n');
  const md = `# ${title}\n\n${a.text}\n\n## Nguồn trích dẫn\n${cites || '(không có)'}\n`;
  try {
    const path = await invoke('save_note', { title, content: md });
    toast('Đã lưu ghi chú: ' + baseName(path));
    await refreshTree();
    await openByPath(path);
  } catch (e) { toast(e); }
}

/* ---------- Cài đặt & Kết nối Gemini ---------- */
async function openSettings() {
  const s = state.settings;
  const extraDirs = [...(s.extraDirs || [])];

  const ws = h('input', { type: 'text', value: s.workspaceDir });
  const provider = h('select', {},
    h('option', { value: 'gemini', selected: (s.provider || 'gemini') === 'gemini' }, 'Google Gemini (Khuyên dùng - Miễn phí / Nhẹ máy)'),
    h('option', { value: 'openai', selected: s.provider === 'openai' }, 'Dịch vụ khác (Chuẩn OpenAI-compatible)')
  );
  const ep = h('input', { type: 'text', value: s.apiEndpoint });
  const key = h('input', { type: 'password', value: s.apiKey, placeholder: 'Dán mã Gemini API Key (AIza...)' });
  const model = h('input', { type: 'text', value: s.model || 'gemini-2.5-flash' });
  const mock = h('input', { type: 'checkbox', checked: s.useMock });
  const testStatus = h('div', { class: 'preview-snippet', hidden: true });

  // Khi người dùng gõ/dán API key thật, tự bỏ tick chế độ Dùng thử cho đỡ quên!
  key.addEventListener('input', () => { if (key.value.trim().length > 10) mock.checked = false; });
  provider.addEventListener('change', () => {
    if (provider.value === 'gemini') {
      ep.value = 'https://generativelanguage.googleapis.com/v1beta/openai';
      if (!model.value.startsWith('gemini')) model.value = 'gemini-2.5-flash';
    }
  });

  const extraBox = h('div', {});
  const renderExtraDirs = () => {
    extraBox.replaceChildren(
      ...extraDirs.map((d, idx) =>
        h('div', { class: 'extra-dir-item' },
          h('span', { title: d.path }, `${d.label}: ${d.path}`),
          h('button', { class: 'btn', style: 'padding:2px 8px;font-size:12px', onclick: () => { extraDirs.splice(idx, 1); renderExtraDirs(); } }, 'Gỡ')
        )
      ),
      h('button', { class: 'btn', style: 'margin-top:4px;font-size:13px', onclick: async () => {
        const dir = await dialog.open({ directory: true, multiple: false, title: 'Chọn thêm thư mục hay dùng (VD: Ổ D:\\CongViec)' });
        if (dir && !extraDirs.some((x) => x.path === dir)) {
          extraDirs.push({ label: '📁 ' + baseName(dir), path: dir });
          renderExtraDirs();
        }
      } }, '＋ Gắn thêm thư mục / ổ đĩa khác (VD: Ổ D:)')
    );
  };
  renderExtraDirs();

  const currentDraft = () => ({
    workspaceDir: ws.value.trim(),
    extraDirs,
    provider: provider.value,
    apiEndpoint: ep.value.trim(),
    apiKey: key.value.trim(),
    model: model.value.trim(),
    useMock: mock.checked,
  });

  const body = h('div', {},
    h('label', { class: 'field' }, h('span', {}, '1. Thư mục Hồ sơ công việc chính'),
      h('div', { class: 'inline' }, ws, h('button', { class: 'btn', onclick: async () => {
        const dir = await dialog.open({ directory: true, multiple: false, title: 'Chọn thư mục Hồ sơ chính' });
        if (dir) ws.value = dir;
      } }, 'Chọn…'))),
    h('div', { class: 'field' },
      h('span', {}, '2. Các thư mục gắn thêm để tìm kiếm & dọn file (Zalo, Tải về, Ổ D…)'),
      extraBox),
    h('label', { class: 'field' }, h('span', {}, '3. Bộ não AI sử dụng'), provider),
    h('label', { class: 'field' },
      h('span', {}, '4. Mã kết nối (API Key)'),
      h('div', { class: 'inline' },
        key,
        h('button', { class: 'btn', onclick: () => invoke('open_external_url', { url: 'https://aistudio.google.com/apikey' }).catch(toast) }, '🔑 Lấy mã Gemini miễn phí')
      ),
      h('span', { class: 'sub-hint' }, 'Dán mã lấy từ Google AI Studio một lần duy nhất là dùng được cả Hỏi đáp, Đọc ảnh bảng biểu & Tra cứu .gov.vn.')),
    h('label', { class: 'field' }, h('span', {}, 'Tên mô hình (khuyên dùng gemini-2.5-flash)'), model),
    h('label', { class: 'field' }, h('span', {}, 'Địa chỉ kết nối (để mặc định nếu dùng Gemini)'), ep),
    h('label', { class: 'field' }, h('div', {}, mock, ' Chạy chế độ Dùng thử Offline (không gọi mạng)')),
    h('div', { style: 'margin-top:8px' },
      h('button', { class: 'btn accent-outline', onclick: async () => {
        testStatus.hidden = false;
        testStatus.textContent = '⏳ Đang kiểm tra kết nối tới Gemini…';
        try {
          testStatus.textContent = await invoke('test_ai_connection', { settings: currentDraft() });
        } catch (e) {
          testStatus.textContent = '❌ ' + String(e);
        }
      } }, '🔌 Kiểm tra kết nối AI ngay'),
      testStatus
    )
  );

  const saved = await showModal('⚙ Cài đặt Thư mục & Kết nối Gemini', body, [
    { label: 'Đóng', run: () => null },
    { label: 'Lưu cài đặt', primary: true, run: async () => {
      try { return await invoke('save_settings', { settings: currentDraft() }); }
      catch (e) { toast(e); return undefined; }
    } },
  ]);
  if (!saved) return;
  state.settings = saved;
  updateAiBadge();
  await refreshTree();
  toast('Đã lưu cài đặt thành công');
}

/* ---------- Khởi động ---------- */
async function init() {
  state.settings = await invoke('get_settings');
  updateAiBadge();
  $('#btn-settings').onclick = openSettings;
  $('#btn-triage').onclick = openTriageTab;
  $('#btn-converter').onclick = () => openConverterTab();
  $('#btn-new-file').onclick = () => newItem('file');
  $('#btn-new-dir').onclick = () => newItem('dir');
  $('#btn-refresh').onclick = refreshTree;
  $('#btn-ask').onclick = () => ask('ask');
  $('#btn-gov-direct').onclick = () => askGovWeb();
  document.querySelectorAll('[data-action]').forEach((b) => (b.onclick = () => ask(b.dataset.action)));
  setupSearch();
  window.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      const t = state.tabs.find((x) => x.path === state.active);
      if (t?.kind === 'text') saveTab(t);
    }
  });
  renderTabs();
  renderSources();
  await refreshTree();
}
init().catch((e) => toast(e));
