import { invoke, listen } from './api.js';

const state = {
  appVersion: '1.0.0',
  installRoot: '',
  dataRoot: '',
  versionsRoot: '',
  versionsInAppDir: true,
  config: { theme: 'light', registry: 'https://registry.npmjs.org/', nodePath: '', versionsDir: '' },
  registryPresets: [],
  registryInfo: null,
  instances: [],
  versions: [],
  nodes: [],
  selectedInstanceName: null,
  selectedVersion: null,
  selectedNodePath: null,
  currentPage: 'instances',
  logCollapsed: false,
  logHeight: 175,
  installing: false,
  migrating: false,
  latestUpdate: null,
  pendingRestartVersion: null,
  defaultCwd: '',
};

const $ = (id) => document.getElementById(id);

function esc(str) {
  return String(str ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function errMsg(e) {
  if (!e) return '未知错误';
  if (typeof e === 'string') return e;
  return e.message || String(e);
}

// ==================== Toast ====================
function showToast(text, tone = 'info', ms = 3200) {
  const stack = $('toastStack');
  const el = document.createElement('div');
  el.className = `toast ${tone}`;
  el.innerHTML = `<span class="toast-dot"></span><span>${esc(text)}</span>`;
  stack.appendChild(el);
  setTimeout(() => {
    el.style.opacity = '0';
    el.style.transform = 'translateY(6px)';
    el.style.transition = 'opacity 180ms ease, transform 180ms ease';
    setTimeout(() => el.remove(), 200);
  }, ms);
}

// ==================== Modal Framework ====================
let modalCleanup = null;

function closeModal() {
  $('modalOverlay').classList.add('hidden');
  if (modalCleanup) {
    const fn = modalCleanup;
    modalCleanup = null;
    fn();
  }
}

function openModal({
  title,
  subtitle = '',
  glyph = 'i',
  tone = 'accent',
  width = 500,
  bodyEl,
  buttons = [],
  onClose = null,
}) {
  closeContextMenu();
  const overlay = $('modalOverlay');
  const card = $('modalCard');
  card.style.width = `${width}px`;

  const glyphEl = $('modalGlyph');
  glyphEl.textContent = glyph;
  glyphEl.className = `modal-glyph tone-${tone}`;

  $('modalTitle').textContent = title;
  const subEl = $('modalSubtitle');
  subEl.textContent = subtitle;
  subEl.classList.toggle('hidden', !subtitle);

  const body = $('modalBody');
  body.innerHTML = '';
  if (typeof bodyEl === 'string') {
    const div = document.createElement('div');
    div.className = 'modal-message';
    div.textContent = bodyEl;
    body.appendChild(div);
  } else if (bodyEl) {
    body.appendChild(bodyEl);
  }

  const footer = $('modalFooter');
  footer.innerHTML = '';
  let defaultBtn = null;
  for (const b of buttons) {
    const btn = document.createElement('button');
    btn.className = `btn ${b.cls || 'btn-secondary'}`;
    btn.textContent = b.text;
    btn.onclick = () => b.onClick?.();
    footer.appendChild(btn);
    if (b.isDefault) defaultBtn = btn;
  }

  overlay.classList.remove('hidden');

  const keyHandler = (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      closeModal();
    } else if (e.key === 'Enter' && defaultBtn && e.target.tagName !== 'TEXTAREA') {
      if (e.target.tagName === 'BUTTON') return;
      e.preventDefault();
      defaultBtn.click();
    }
  };
  document.addEventListener('keydown', keyHandler);

  modalCleanup = () => {
    document.removeEventListener('keydown', keyHandler);
    onClose?.();
  };
}

function showMessageDialog(message, title = '提示', {
  tone = 'accent',
  glyph,
  buttons = [{ id: 'ok', text: '确定', cls: 'btn-primary', isDefault: true }],
  subtitle = '',
  width = 450,
} = {}) {
  const defaultGlyph = {
    accent: 'i',
    success: '✓',
    warning: '!',
    danger: '!',
  }[tone] || 'i';

  return new Promise((resolve) => {
    let settled = false;
    const finish = (val) => {
      if (settled) return;
      settled = true;
      closeModal();
      resolve(val);
    };
    openModal({
      title,
      subtitle,
      glyph: glyph || defaultGlyph,
      tone,
      width,
      bodyEl: message,
      buttons: buttons.map((b) => ({
        text: b.text,
        cls: b.cls,
        isDefault: b.isDefault,
        onClick: () => finish(b.id),
      })),
      onClose: () => {
        if (!settled) {
          settled = true;
          resolve('cancel');
        }
      },
    });
  });
}

function showConfirmDialog(message, title, {
  tone = 'accent',
  yesText = '确定',
  noText = '取消',
  yesCls = 'btn-primary',
  subtitle = '',
} = {}) {
  return showMessageDialog(message, title, {
    tone,
    subtitle,
    glyph: tone === 'danger' ? '!' : '?',
    buttons: [
      { id: 'no', text: noText, cls: 'btn-secondary' },
      { id: 'yes', text: yesText, cls: yesCls, isDefault: true },
    ],
  }).then((ans) => ans === 'yes');
}

function showInputDialog({ title, subtitle = '', label, defaultValue = '', okText = '确定' }) {
  return new Promise((resolve) => {
    let settled = false;
    const wrap = document.createElement('div');
    const lbl = document.createElement('div');
    lbl.className = 'muted';
    lbl.style.marginBottom = '10px';
    lbl.textContent = label;
    const inp = document.createElement('input');
    inp.className = 'input';
    inp.value = defaultValue;
    wrap.appendChild(lbl);
    wrap.appendChild(inp);

    const finish = (val) => {
      if (settled) return;
      settled = true;
      closeModal();
      resolve(val);
    };

    openModal({
      title,
      subtitle,
      glyph: '✎',
      tone: 'accent',
      width: 420,
      bodyEl: wrap,
      buttons: [
        { text: '取消', cls: 'btn-secondary', onClick: () => finish(null) },
        { text: okText, cls: 'btn-primary', isDefault: true, onClick: () => finish(inp.value.trim()) },
      ],
      onClose: () => {
        if (!settled) {
          settled = true;
          resolve(null);
        }
      },
    });

    setTimeout(() => {
      inp.focus();
      inp.select();
    }, 30);
  });
}

// ==================== Theme & Navigation ====================
function applyTheme(theme) {
  const t = theme === 'dark' ? 'dark' : 'light';
  state.config.theme = t;
  document.documentElement.setAttribute('data-theme', t);
  $('btnTheme').textContent = t === 'dark' ? '☀ 浅色' : '☾ 深色';
  $('btnThemeSettings').textContent = t === 'dark' ? '切换到浅色主题' : '切换到深色主题';
}

async function toggleTheme() {
  const next = state.config.theme === 'dark' ? 'light' : 'dark';
  applyTheme(next);
  try {
    await invoke('set_theme', { theme: next });
  } catch (e) {
    showToast(`保存主题失败: ${errMsg(e)}`, 'error');
  }
}

function updateNavSlider() {
  const active = document.querySelector('.nav-tab.active');
  const slider = $('navSlider');
  if (!active || !slider) return;
  slider.style.width = `${active.offsetWidth}px`;
  slider.style.transform = `translateX(${active.offsetLeft - 4}px)`;
}

function switchPage(page) {
  state.currentPage = page;
  document.querySelectorAll('.nav-tab').forEach((tab) => {
    tab.classList.toggle('active', tab.dataset.page === page);
  });
  $('pageInstances').classList.toggle('active', page === 'instances');
  $('pageVersions').classList.toggle('active', page === 'versions');
  $('pageSettings').classList.toggle('active', page === 'settings');
  requestAnimationFrame(updateNavSlider);
  if (page === 'versions') refreshVersions();
  if (page === 'settings') renderNodes();
}

// ==================== Log Panel ====================
function appendLog(text, logPath = null) {
  if (logPath) {
    $('txtLogPath').textContent = logPath;
    $('txtLogPath').title = logPath;
  }
  if (!text) return;
  const el = $('txtLog');
  el.textContent += text;
  if (el.textContent.length > 200000) {
    el.textContent = el.textContent.slice(-160000);
  }
  el.scrollTop = el.scrollHeight;
}

function clearLog(logPath = null) {
  $('txtLog').textContent = '';
  if (logPath !== null) {
    $('txtLogPath').textContent = logPath;
    $('txtLogPath').title = logPath;
  }
}

function setupLogResizer() {
  const resizer = $('logResizer');
  const body = $('logBody');
  let dragging = false;
  let startY = 0;
  let startH = 175;

  resizer.addEventListener('mousedown', (e) => {
    if (state.logCollapsed) return;
    dragging = true;
    startY = e.clientY;
    startH = body.getBoundingClientRect().height;
    resizer.classList.add('dragging');
    body.style.transition = 'none';
    document.body.style.cursor = 'ns-resize';
  });

  window.addEventListener('mousemove', (e) => {
    if (!dragging) return;
    const delta = startY - e.clientY;
    const nextH = Math.max(80, Math.min(460, startH + delta));
    state.logHeight = nextH;
    body.style.height = `${nextH}px`;
  });

  window.addEventListener('mouseup', () => {
    if (!dragging) return;
    dragging = false;
    resizer.classList.remove('dragging');
    body.style.transition = '';
    document.body.style.cursor = '';
  });
}

function toggleLogDrawer() {
  const body = $('logBody');
  const resizer = $('logResizer');
  state.logCollapsed = !state.logCollapsed;
  if (state.logCollapsed) {
    body.classList.add('collapsed');
    resizer.style.opacity = '0.2';
    resizer.style.pointerEvents = 'none';
    $('btnToggleLog').textContent = '展开';
  } else {
    body.classList.remove('collapsed');
    body.style.height = `${state.logHeight}px`;
    resizer.style.opacity = '';
    resizer.style.pointerEvents = '';
    $('btnToggleLog').textContent = '收起';
  }
}

// ==================== Registry Helpers ====================
function getRegistryLabel(url) {
  const found = state.registryPresets.find((p) => p.url.toLowerCase() === (url || '').toLowerCase());
  return found ? found.name : (url || '-');
}

function updatePathsUI() {
  $('txtInstallRootPath').textContent = state.installRoot || '-';
  $('txtDataRootPath').textContent = state.dataRoot || '-';
  $('txtVersionsRootPath').textContent = state.versionsRoot || '-';
  $('badgeVersionsInApp').classList.toggle('hidden', !state.versionsInAppDir);
  const foot = $('txtVersionsDirFoot');
  if (foot) {
    const tag = state.versionsInAppDir ? '（程序目录内 · 省 C 盘）' : '';
    foot.textContent = `当前版本目录：${state.versionsRoot}${tag}`;
    foot.title = state.versionsRoot;
  }
}

async function handleSetVersionsDir(dir) {
  try {
    const res = await invoke('set_versions_dir', { dir });
    state.versionsRoot = res.versionsRoot;
    state.versionsInAppDir = !!res.versionsInAppDir;
    updatePathsUI();
    showToast(`dsh 版本存放目录已切换为 ${res.versionsRoot}`, 'success', 3800);
  } catch (e) {
    await showMessageDialog(errMsg(e), '切换版本目录失败', { tone: 'warning' });
  }
}
function updateRegistryUI() {
  const url = state.config.registry || 'https://registry.npmjs.org/';
  const label = getRegistryLabel(url);
  $('txtQuickRegistry').textContent = `下载源：${label}`;
  $('txtVersionRegistry').textContent = `当前下载源：${label}`;
  $('txtRegistryHint').textContent = label === url ? `当前：${url}` : `当前：${label}  ${url}`;

  const cmb = $('cmbRegistry');
  const customRow = $('customRegistryRow');
  const customInput = $('inpCustomRegistry');
  const matched = state.registryPresets.find((p) => p.url.toLowerCase() === url.toLowerCase());
  if (matched) {
    cmb.value = matched.url;
    customRow.classList.add('hidden');
  } else {
    cmb.value = '__custom__';
    customInput.value = url;
    customRow.classList.remove('hidden');
  }
}

// ==================== Renderers ====================
function getSelectedInstance() {
  return state.instances.find((i) => i.name === state.selectedInstanceName) || null;
}

function renderInstances() {
  const tbody = $('tbodyInstances');
  const empty = $('emptyInstances');
  if (state.instances.length > 0 && !getSelectedInstance()) {
    state.selectedInstanceName = state.instances[0].name;
  }
  if (state.instances.length === 0) {
    state.selectedInstanceName = null;
  }

  $('navInstances').textContent = `实例管理 (${state.instances.length})`;
  requestAnimationFrame(updateNavSlider);

  if (state.instances.length === 0) {
    tbody.innerHTML = '';
    empty.classList.remove('hidden');
    return;
  }
  empty.classList.add('hidden');

  tbody.innerHTML = state.instances
    .map((inst) => {
      const sel = inst.name === state.selectedInstanceName ? 'selected' : '';
      const tip = [
        `实例：${inst.name}`,
        `版本：${inst.versionLabel}`,
        `Node：${inst.nodeLabel}`,
        `配置模式：${inst.modeLabel}`,
        `DSH_HOME：${inst.home}`,
        inst.cwd ? `工作目录：${inst.cwd}` : '',
      ].filter(Boolean).join('\n');

      return `
        <tr data-name="${esc(inst.name)}" class="${sel}" title="${esc(tip)}">
          <td class="cell-strong">${esc(inst.name)}</td>
          <td>${esc(inst.versionLabel)}</td>
          <td>${esc(inst.modeLabel)}</td>
          <td>${esc(inst.nodeLabel)}</td>
          <td class="cell-mono">${esc(inst.port)}</td>
          <td>
            <span class="status-badge status-${esc(inst.status)}">
              <span class="status-dot"></span>
              <span>${esc(inst.statusLabel)}</span>
            </span>
          </td>
          <td class="cell-mono">${esc(inst.home)}</td>
        </tr>`;
    })
    .join('');

  tbody.querySelectorAll('tr').forEach((tr) => {
    const name = tr.dataset.name;
    tr.addEventListener('click', () => {
      state.selectedInstanceName = name;
      renderInstances();
    });
    tr.addEventListener('dblclick', () => {
      state.selectedInstanceName = name;
      renderInstances();
      const inst = getSelectedInstance();
      if (!inst) return;
      if (inst.status === 'running') {
        handleOpenInstanceWeb(inst.name);
      } else if (inst.status === 'stopped' || inst.status === 'exited') {
        handleStartInstance(inst.name);
      }
    });
    tr.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      state.selectedInstanceName = name;
      renderInstances();
      openInstanceContextMenu(e.clientX, e.clientY);
    });
  });
}

function renderVersions() {
  const tbody = $('tbodyVersions');
  const empty = $('emptyVersions');
  if (state.versions.length > 0 && !state.versions.some((v) => v.version === state.selectedVersion)) {
    state.selectedVersion = state.versions[0].version;
  }
  if (state.versions.length === 0) state.selectedVersion = null;

  $('txtVersionCount').textContent = `（${state.versions.length} 个）`;
  $('navVersions').textContent = `版本管理 (${state.versions.length})`;
  requestAnimationFrame(updateNavSlider);

  if (state.versions.length === 0) {
    tbody.innerHTML = '';
    empty.classList.remove('hidden');
  } else {
    empty.classList.add('hidden');
    tbody.innerHTML = state.versions
      .map((v) => {
        const sel = v.version === state.selectedVersion ? 'selected' : '';
        const pillCls = v.ok ? 'pill-success' : 'pill-warning';
        return `
          <tr data-ver="${esc(v.version)}" class="${sel}">
            <td class="cell-strong">${esc(v.display)}</td>
            <td><span class="pill ${pillCls}">${esc(v.stateLabel)}</span></td>
            <td>${esc(v.usageLabel)}</td>
            <td class="cell-mono">${esc(v.source)}</td>
          </tr>`;
      })
      .join('');
    tbody.querySelectorAll('tr').forEach((tr) => {
      tr.addEventListener('click', () => {
        state.selectedVersion = tr.dataset.ver;
        renderVersions();
      });
    });
  }

  // Update available combo & tags
  const installedSet = new Set(state.versions.map((v) => v.version));
  const cmb = $('cmbAvailable');
  const reg = state.registryInfo;
  if (reg) {
    $('lblLatest').textContent = `dsh 最新：${reg.latest || '-'}`;
    $('txtTagLatest').textContent = reg.latest || '-';
    $('txtTagNext').textContent = reg.next || '-';
    $('txtTagAlpha').textContent = reg.alpha || '-';

    const options = [];
    for (const v of reg.versions || []) {
      if (installedSet.has(v)) continue;
      let tag = '';
      if (v === reg.latest) tag = '  (latest)';
      else if (v === reg.next) tag = '  (next)';
      else if (v === reg.alpha) tag = '  (alpha)';
      options.push({ value: v, label: `${v}${tag}` });
    }
    cmb.innerHTML = options.length
      ? options.map((o) => `<option value="${esc(o.value)}">${esc(o.label)}</option>`).join('')
      : `<option value="">所有版本均已安装</option>`;
  }
}

function renderNodes() {
  const nodes = state.nodes;
  $('txtNodeCount').textContent = `（${nodes.length} 个）`;

  const cmb = $('cmbNode');
  if (nodes.length === 0) {
    cmb.innerHTML = `<option value="">未检测到 Node.js</option>`;
  } else {
    cmb.innerHTML = nodes
      .map((n) => `<option value="${esc(n.path)}" ${n.isActive ? 'selected' : ''}>${esc(n.display)}</option>`)
      .join('');
  }

  const activeNode = nodes.find((n) => n.isActive) || nodes[0] || null;
  if (activeNode) {
    $('txtNodeHint').textContent = activeNode.path;
    $('txtNodeHint').title = `${activeNode.version} (${activeNode.source})\n${activeNode.path}`;
  } else {
    $('txtNodeHint').textContent = '未检测到 Node.js，请点击「重新扫描」或「浏览」';
    $('txtNodeHint').title = '';
  }

  if (nodes.length > 0 && !nodes.some((n) => n.path === state.selectedNodePath)) {
    state.selectedNodePath = activeNode ? activeNode.path : nodes[0].path;
  }

  const tbody = $('tbodyNodes');
  tbody.innerHTML = nodes
    .map((n) => {
      const sel = n.path === state.selectedNodePath ? 'selected' : '';
      const activePill = n.isActive
        ? `<span class="pill pill-accent">${esc(n.activeLabel)}</span>`
        : `<span class="muted">${esc(n.activeLabel)}</span>`;
      return `
        <tr data-path="${esc(n.path)}" class="${sel}" title="${esc(n.path)}">
          <td class="cell-strong">${esc(n.version)}</td>
          <td>${esc(n.sourceLabel)}</td>
          <td>${activePill}</td>
          <td class="cell-mono">${esc(n.path)}</td>
        </tr>`;
    })
    .join('');

  tbody.querySelectorAll('tr').forEach((tr) => {
    const p = tr.dataset.path;
    tr.addEventListener('click', () => {
      state.selectedNodePath = p;
      renderNodes();
    });
    tr.addEventListener('dblclick', () => {
      handleSetDefaultNode(p);
    });
  });
}

function updateAppUpdateButton() {
  const btn = $('btnAppUpdate');
  $('txtAppVersion').textContent = `v${state.appVersion}`;
  if (state.pendingRestartVersion) {
    btn.textContent = `⟳ 重启到 v${state.pendingRestartVersion}`;
    btn.className = 'btn btn-primary';
    return;
  }
  if (state.latestUpdate?.hasUpdate) {
    btn.textContent = `↑ 升级到 v${state.latestUpdate.latestVersion}`;
    btn.className = 'btn btn-primary';
  } else {
    btn.textContent = '↑ 检查 APP 更新';
    btn.className = 'btn btn-secondary';
  }
}

// ==================== Context Menu ====================
function closeContextMenu() {
  const menu = $('contextMenu');
  menu.classList.add('hidden');
  menu.innerHTML = '';
}

function openInstanceContextMenu(x, y) {
  const inst = getSelectedInstance();
  if (!inst) return;
  const menu = $('contextMenu');
  const isRunning = inst.status === 'running' || inst.status === 'starting';
  const isReady = inst.status === 'running';

  const activeDefault = state.nodes.find((n) => n.isActive) || state.nodes[0];
  const defNodeLabel = activeDefault ? `跟随全局默认 (${activeDefault.version})` : '跟随全局默认';
  const curInstNode = (inst.nodePath || '').toLowerCase();

  const nodeSubItems = [
    {
      label: defNodeLabel,
      checked: !curInstNode,
      onClick: () => handleSetInstanceNode(inst.name, ''),
    },
    ...(state.nodes.length ? [{ sep: true }] : []),
    ...state.nodes.map((n) => ({
      label: n.display,
      title: n.path,
      checked: !!curInstNode && n.path.toLowerCase() === curInstNode,
      onClick: () => handleSetInstanceNode(inst.name, n.path),
    })),
    { sep: true },
    {
      glyph: '◫',
      label: '浏览选择 node.exe…',
      onClick: async () => {
        try {
          const picked = await invoke('browse_node_exe');
          if (picked) {
            await handleSetInstanceNode(inst.name, picked);
            await handleScanNodes(false);
          }
        } catch (e) {
          await showMessageDialog(errMsg(e), '选择 Node', { tone: 'warning' });
        }
      },
    },
    {
      glyph: '⟳',
      label: '重新扫描本机 Node',
      onClick: () => handleScanNodes(true),
    },
  ];

  const modeSubItems = [
    { mode: 'hybrid', label: '桌面模型与工作区（插件独立·推荐）' },
    { mode: 'own', label: '独立配置' },
    { mode: 'workspaces', label: '共享工作区（配置各自独立）' },
    { mode: 'desktop', label: '完整桌面端配置（含插件共用 ~/.dsh）' },
  ].map((m) => ({
    label: m.label,
    checked: inst.homeMode === m.mode,
    onClick: () => handleSetHomeMode(inst, m.mode),
  }));

  const items = [
    {
      glyph: isRunning ? '■' : '▶',
      label: isRunning ? '停止实例' : '启动实例',
      onClick: () => (isRunning ? handleStopInstance(inst.name) : handleStartInstance(inst.name)),
    },
    {
      glyph: '↗',
      label: '打开网页',
      disabled: !isReady,
      onClick: () => handleOpenInstanceWeb(inst.name),
    },
    { sep: true },
    {
      glyph: '✎',
      label: '修改端口…',
      onClick: () => handleEditPort(inst),
    },
    {
      glyph: '◈',
      label: 'Node 版本',
      children: nodeSubItems,
    },
    {
      glyph: '⇄',
      label: '迁移插件到其他实例…',
      onClick: () => openMigratePluginsDialog(inst.name),
    },
    {
      glyph: '⟳',
      label: '从桌面端同步模型配置…',
      onClick: () => handleSyncDesktopModels(inst),
    },
    {
      glyph: '⚙',
      label: '配置来源',
      children: modeSubItems,
    },
    { sep: true },
    {
      glyph: '◫',
      label: '打开实例目录',
      onClick: () => invoke('open_instance_folder', { name: inst.name }).catch((e) => showToast(errMsg(e), 'error')),
    },
  ];

  function buildItemList(list, parentEl, flipSub) {
    for (const it of list) {
      if (it.sep) {
        const sep = document.createElement('div');
        sep.className = 'ctx-sep';
        parentEl.appendChild(sep);
        continue;
      }
      const row = document.createElement('div');
      row.className = 'ctx-item';
      if (it.disabled) row.classList.add('disabled');
      if (it.checked) row.classList.add('checked');
      if (it.children) row.classList.add('has-sub');
      if (it.title) row.title = it.title;

      const glyph = it.checked ? '✓' : (it.glyph || '');
      row.innerHTML = `
        <span class="ctx-glyph">${esc(glyph)}</span>
        <span class="ctx-label">${esc(it.label)}</span>
        ${it.children ? '<span class="ctx-chevron">›</span>' : ''}
      `;

      if (it.children) {
        const sub = document.createElement('div');
        sub.className = `ctx-submenu ${flipSub ? 'flip-left' : ''}`;
        buildItemList(it.children, sub, flipSub);
        row.appendChild(sub);
      } else if (!it.disabled && it.onClick) {
        row.addEventListener('click', (ev) => {
          ev.stopPropagation();
          closeContextMenu();
          it.onClick();
        });
      }
      parentEl.appendChild(row);
    }
  }

  menu.innerHTML = '';
  const flipSub = x > window.innerWidth - 520;
  buildItemList(items, menu, flipSub);

  menu.classList.remove('hidden');
  const rect = menu.getBoundingClientRect();
  const left = Math.min(x, window.innerWidth - rect.width - 10);
  const top = Math.min(y, window.innerHeight - rect.height - 10);
  menu.style.left = `${Math.max(8, left)}px`;
  menu.style.top = `${Math.max(8, top)}px`;
}

// ==================== Core Business Actions ====================
async function promptRestartIfRunning(instName, what) {
  const ans = await showConfirmDialog(
    `实例「${instName}」当前正在运行，新的${what}需要重启实例才能生效。\n\n现在立即重启该实例吗？`,
    '重启实例',
    { tone: 'accent', yesText: '立即重启', noText: '稍后' }
  );
  if (!ans) {
    appendLog(`提示：实例 ${instName} 的新${what}将在下次重启后生效。\n`);
    return;
  }
  try {
    await invoke('stop_instance', { name: instName });
    await new Promise((r) => setTimeout(r, 400));
    await invoke('start_instance', { name: instName });
  } catch (e) {
    await showMessageDialog(errMsg(e), '重启失败', { tone: 'danger' });
  }
}

async function handleStartInstance(name) {
  try {
    const conflict = await invoke('check_start_conflict', { name });
    if (conflict.conflictingInstances.length > 0) {
      const ok = await showConfirmDialog(
        `实例「${conflict.conflictingInstances.join('、')}」正在使用同一份配置目录：\n${conflict.homePath}\n\n两个 dsh 进程同时写同一份存储可能互相覆盖，出现「无法保存」之类的错误。\n\n仍然启动吗？`,
        '共享配置冲突',
        { tone: 'warning', yesText: '仍然启动', noText: '取消' }
      );
      if (!ok) return;
    }
    await invoke('start_instance', { name });
  } catch (e) {
    await showMessageDialog(errMsg(e), '启动失败', { tone: 'danger' });
  }
}

async function handleStopInstance(name) {
  try {
    await invoke('stop_instance', { name });
  } catch (e) {
    await showMessageDialog(errMsg(e), '停止失败', { tone: 'danger' });
  }
}

async function handleOpenInstanceWeb(name) {
  try {
    await invoke('open_instance_web', { name });
  } catch (e) {
    await showMessageDialog(errMsg(e), '提示', { tone: 'accent' });
  }
}

async function handleEditPort(inst) {
  const entered = await showInputDialog({
    title: '修改端口',
    subtitle: `实例：${inst.name}`,
    label: '给这个实例换一个监听端口（1-65535）：',
    defaultValue: String(inst.port),
  });
  if (!entered) return;

  const port = Number(entered);
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    await showMessageDialog('端口无效，请输入 1-65535 之间的数字。', '修改端口', { tone: 'warning' });
    return;
  }

  try {
    if (port !== inst.port) {
      const check = await invoke('check_port', { name: inst.name, port });
      if (check.conflictInstance) {
        await showMessageDialog(`端口 ${port} 已被实例「${check.conflictInstance}」占用。`, '修改端口', { tone: 'warning' });
        return;
      }
      if (!check.portFree) {
        const ok = await showConfirmDialog(
          `端口 ${port} 现在被别的进程占用着。\n\n仍然保存这个端口吗？`,
          '修改端口',
          { tone: 'warning', yesText: '仍然保存', noText: '取消' }
        );
        if (!ok) return;
      }
    }
    const running = await invoke('edit_instance_port', { name: inst.name, port });
    showToast(`端口已修改为 ${port}`, 'success');
    if (running) await promptRestartIfRunning(inst.name, '端口');
  } catch (e) {
    await showMessageDialog(errMsg(e), '修改端口', { tone: 'danger' });
  }
}

async function handleSetInstanceNode(name, nodePath) {
  try {
    const running = await invoke('set_instance_node', { name, nodePath });
    state.nodes = await invoke('scan_nodes', { logResult: false });
    renderNodes();
    showToast('已更新实例 Node 版本', 'success');
    if (running) await promptRestartIfRunning(name, 'Node 版本');
  } catch (e) {
    await showMessageDialog(errMsg(e), '修改 Node 版本', { tone: 'danger' });
  }
}

async function handleSetHomeMode(inst, mode) {
  if (inst.homeMode === mode) return;
  const labelMap = {
    hybrid: '桌面模型与工作区（首次导入桌面端模型与凭证、实时互通桌面端工作区和会话；后续实例内自由修改模型，插件完全独立）',
    desktop: '完整桌面端（直接共用 ~/.dsh，含插件）',
    workspaces: '共享工作区（多实例共用启动器内工作区，与桌面端隔离）',
    own: '独立配置（工作区、模型、插件全部独立）',
  };
  const targetHint = mode === 'desktop' ? '~/.dsh' : `${inst.dir}\\home`;
  const ok = await showConfirmDialog(
    `把「${inst.name}」的配置来源改成 ${labelMap[mode] || mode}？\n\nDSH_HOME：\n${targetHint}\n\n原来的目录和桌面端数据都不会被删除。`,
    '切换配置来源',
    { tone: 'accent', yesText: '确认切换', noText: '取消' }
  );
  if (!ok) return;
  try {
    const running = await invoke('set_instance_home_mode', { name: inst.name, mode });
    showToast('已切换配置来源', 'success');
    if (running) await promptRestartIfRunning(inst.name, '配置来源');
  } catch (e) {
    await showMessageDialog(errMsg(e), '切换配置来源', { tone: 'danger' });
  }
}

async function handleSyncDesktopModels(inst) {
  if (inst.homeMode === 'desktop') {
    await showMessageDialog('该实例已直接使用完整桌面端配置（~/.dsh），无需手动同步。', '同步模型配置', { tone: 'accent' });
    return;
  }
  const ok = await showConfirmDialog(
    `从桌面端（~/.dsh）重新同步模型配置与凭证到实例「${inst.name}」？\n\n这会用桌面端最新的模型供应商配置覆盖该实例的模型设置，但会保留该实例已安装的插件和其他配置。`,
    '同步模型配置',
    { tone: 'accent', yesText: '立即同步', noText: '取消' }
  );
  if (!ok) return;
  try {
    const running = await invoke('sync_desktop_models', { name: inst.name });
    showToast(`已从桌面端同步模型配置到 ${inst.name}`, 'success');
    if (running) await promptRestartIfRunning(inst.name, '模型配置');
  } catch (e) {
    await showMessageDialog(errMsg(e), '同步模型配置', { tone: 'warning' });
  }
}

async function handleRemoveInstance(inst) {
  const ok = await showConfirmDialog(
    `删除实例「${inst.name}」？\n\n会连同它的配置目录一起删除（不会影响共享的桌面端 ~/.dsh 数据）：\n${inst.home}`,
    '删除实例',
    { tone: 'danger', yesText: '确认删除', noText: '取消', yesCls: 'btn-danger' }
  );
  if (!ok) return;
  try {
    await invoke('remove_instance', { name: inst.name });
    showToast(`已移除实例 ${inst.name}`, 'success');
  } catch (e) {
    await showMessageDialog(errMsg(e), '删除实例失败', { tone: 'danger' });
  }
}

// ==================== Dialog: Add Instance ====================
async function openAddInstanceDialog(preselectVersion = '') {
  if (state.versions.length === 0) {
    const go = await showConfirmDialog(
      '尚未安装任何 dsh 版本。\n\n是否前往「版本管理」下载并安装一个版本？',
      '新增实例',
      { tone: 'accent', yesText: '前往版本管理', noText: '取消' }
    );
    if (go) switchPage('versions');
    return;
  }

  const freePort = await invoke('get_free_port_cmd');
  let defaultName = `instance-${state.instances.length}`;
  if (preselectVersion) {
    let cand = preselectVersion;
    let n = 1;
    while (state.instances.some((i) => i.name.toLowerCase() === cand.toLowerCase())) {
      n += 1;
      cand = `${preselectVersion}-${n}`;
    }
    defaultName = cand;
  }

  const activeNode = state.nodes.find((n) => n.isActive) || state.nodes[0];
  const defNodeLabel = activeNode ? `跟随全局默认 (${activeNode.version})` : '跟随全局默认';

  const modeDescriptions = {
    hybrid: '首次启动自动导入桌面端模型与凭证，后续可在实例内自由增删改模型；实时互通桌面端工作区与会话，但插件完全独立不冲突。',
    own: '工作区、模型配置、凭证与插件全部保存在实例自身目录，与桌面端和其他实例完全隔离。',
    workspaces: '启动器内多个实例共用工作区与会话，模型与插件各自独立，与桌面端 ~/.dsh 隔离。',
    desktop: '直接使用本机桌面端 ~/.dsh 全部配置与插件（注意：不同版本间可能存在插件/pnpm 存储差异）。',
  };

  const form = document.createElement('div');
  form.className = 'form-grid';
  form.innerHTML = `
    <span class="form-grid-label">名称</span>
    <input id="dlgAddName" class="input" value="${esc(defaultName)}" />

    <span class="form-grid-label">dsh 版本</span>
    <select id="dlgAddVer" class="select">
      ${state.versions.map((v) => `<option value="${esc(v.version)}" ${v.version === preselectVersion ? 'selected' : ''}>${esc(v.display)}</option>`).join('')}
    </select>

    <span class="form-grid-label">端口</span>
    <input id="dlgAddPort" class="input" type="number" min="1" max="65535" value="${freePort}" />

    <span class="form-grid-label">工作目录</span>
    <div class="input-with-btn">
      <input id="dlgAddCwd" class="input" value="${esc(state.defaultCwd)}" placeholder="默认用户根目录 ~" />
      <button id="dlgBrowseCwd" type="button" class="btn btn-secondary btn-sm">浏览…</button>
    </div>

    <span class="form-grid-label">Node 版本</span>
    <select id="dlgAddNode" class="select">
      <option value="">${esc(defNodeLabel)}</option>
      ${state.nodes.map((n) => `<option value="${esc(n.path)}">${esc(n.display)}</option>`).join('')}
    </select>

    <span class="form-grid-label">配置来源</span>
    <select id="dlgAddMode" class="select">
      <option value="hybrid" selected>桌面模型与工作区（插件独立·推荐）</option>
      <option value="own">独立配置</option>
      <option value="workspaces">共享工作区</option>
      <option value="desktop">完整桌面端配置</option>
    </select>

    <div id="dlgAddModeDesc" class="mode-desc-box">${esc(modeDescriptions.hybrid)}</div>
  `;

  form.querySelector('#dlgAddMode').addEventListener('change', (e) => {
    form.querySelector('#dlgAddModeDesc').textContent = modeDescriptions[e.target.value] || '';
  });
  form.querySelector('#dlgBrowseCwd').addEventListener('click', async () => {
    const dir = await invoke('browse_directory', { title: '选择实例默认工作目录' });
    if (dir) form.querySelector('#dlgAddCwd').value = dir;
  });

  openModal({
    title: '新增实例',
    subtitle: '配置 dsh 版本、监听端口、Node 运行环境与配置模式',
    glyph: '＋',
    tone: 'accent',
    width: 540,
    bodyEl: form,
    buttons: [
      { text: '取消', cls: 'btn-secondary', onClick: closeModal },
      {
        text: '创建实例',
        cls: 'btn-primary',
        isDefault: true,
        onClick: async () => {
          const name = form.querySelector('#dlgAddName').value.trim();
          const dshVersion = form.querySelector('#dlgAddVer').value;
          const port = Number(form.querySelector('#dlgAddPort').value);
          const cwd = form.querySelector('#dlgAddCwd').value.trim();
          const nodePath = form.querySelector('#dlgAddNode').value;
          const homeMode = form.querySelector('#dlgAddMode').value;

          if (!name) {
            showToast('名称不能为空', 'warning');
            return;
          }
          if (!Number.isInteger(port) || port < 1 || port > 65535) {
            showToast('请输入 1-65535 之间的有效端口', 'warning');
            return;
          }

          try {
            const created = await invoke('create_instance', {
              req: { name, dshVersion, port, cwd, nodePath, homeMode },
            });
            closeModal();
            state.selectedInstanceName = created.name;
            showToast(`已创建实例 ${created.name}`, 'success');
            if (state.currentPage !== 'instances') switchPage('instances');
          } catch (e) {
            showToast(errMsg(e), 'error', 4200);
          }
        },
      },
    ],
  });

  setTimeout(() => {
    const inp = form.querySelector('#dlgAddName');
    inp.focus();
    inp.select();
  }, 30);
}

// ==================== Dialog: Migrate Plugins (External + Official Built-in) ====================
async function openMigratePluginsDialog(preselectSourceName = '') {
  let ctx;
  try {
    ctx = await invoke('get_plugin_migration_context');
  } catch (e) {
    await showMessageDialog(errMsg(e), '迁移插件', { tone: 'danger' });
    return;
  }

  if (ctx.targets.length === 0 || ctx.sources.length < 2) {
    await showMessageDialog(
      '至少需要 2 个实例（或桌面端已有插件且至少有 1 个目标实例）才能执行插件迁移。',
      '迁移插件',
      { tone: 'accent' }
    );
    return;
  }

  let defaultSrcIdx = 0;
  if (preselectSourceName) {
    const idx = ctx.sources.findIndex((s) => s.key === preselectSourceName);
    if (idx >= 0) defaultSrcIdx = idx;
  } else {
    const idx = ctx.sources.findIndex((s) => s.plugins.length > 0);
    if (idx >= 0) defaultSrcIdx = idx;
  }
  let defaultDstIdx = ctx.targets.findIndex((t) => t.key !== ctx.sources[defaultSrcIdx].key);
  if (defaultDstIdx < 0) defaultDstIdx = 0;

  const wrap = document.createElement('div');
  wrap.innerHTML = `
    <div class="form-grid">
      <span class="form-grid-label">源实例</span>
      <select id="dlgMigSrc" class="select">
        ${ctx.sources.map((s, i) => `<option value="${esc(s.key)}" ${i === defaultSrcIdx ? 'selected' : ''}>${esc(s.label)}</option>`).join('')}
      </select>

      <span class="form-grid-label">目标实例</span>
      <select id="dlgMigDst" class="select">
        ${ctx.targets.map((t, i) => `<option value="${esc(t.key)}" ${i === defaultDstIdx ? 'selected' : ''}>${esc(t.label)}</option>`).join('')}
      </select>

      <span class="form-grid-label">版本策略</span>
      <select id="dlgMigStrategy" class="select">
        <option value="match" selected>外部插件自动匹配目标 dsh 版本（找不到时回退源版本·推荐）</option>
        <option value="exact">外部插件严格按源实例原版本号安装</option>
      </select>
    </div>

    <div class="plugin-list-header">
      <span class="cell-strong">选择要迁移的插件（含外部插件与已开启的官方内置插件）</span>
      <button id="dlgMigToggleAll" type="button" class="btn btn-link btn-sm">全选 / 反选</button>
    </div>

    <div id="dlgMigList" class="plugin-list-box"></div>

    <label class="chk-row" style="margin-top:12px">
      <input id="dlgMigSyncPatch" type="checkbox" checked />
      <span>同时迁移自定义插件配置条目（cordis.patch.yml 中的非模型插件配置，不影响目标模型与工作区）</span>
    </label>

    <div class="muted" style="margin-top:6px;line-height:1.5">
      外部插件会在后台调用目标版本的 dsh plugin add 安装；官方内置插件直接同步开启状态（目标版本不支持的项会自动跳过），仅同步官方插件时秒级完成。
    </div>
  `;

  const selSrc = wrap.querySelector('#dlgMigSrc');
  const selDst = wrap.querySelector('#dlgMigDst');
  const listBox = wrap.querySelector('#dlgMigList');
  let renderedEntries = [];

  function renderChecklist() {
    const src = ctx.sources.find((s) => s.key === selSrc.value);
    const dst = ctx.targets.find((t) => t.key === selDst.value);
    renderedEntries = [];

    if (!src || src.plugins.length === 0) {
      listBox.innerHTML = `<div class="muted" style="padding:6px 2px">该源实例尚未安装外部插件，也未开启额外的 DSH 官方内置插件。</div>`;
      return;
    }

    const dstExtSet = new Set((dst?.plugins || []).filter((p) => p.kind === 'External').map((p) => p.name.toLowerCase()));
    const dstBiSet = new Set((dst?.plugins || []).filter((p) => p.kind === 'Builtin').map((p) => p.name.toLowerCase()));
    const supportedSet = dst?.supportedBuiltins ? new Set(dst.supportedBuiltins.map((s) => s.toLowerCase())) : null;

    const extItems = src.plugins.filter((p) => p.kind === 'External');
    const biItems = src.plugins.filter((p) => p.kind === 'Builtin');

    listBox.innerHTML = '';

    if (extItems.length > 0) {
      const gh = document.createElement('div');
      gh.className = 'plugin-group-title';
      gh.textContent = `外部插件（${extItems.length} 个）`;
      listBox.appendChild(gh);

      for (const pl of extItems) {
        const already = dstExtSet.has(pl.name.toLowerCase());
        const row = document.createElement('label');
        row.className = 'chk-row';
        row.innerHTML = `
          <input type="checkbox" ${already ? '' : 'checked'} />
          <div class="plugin-item-main">
            <span class="plugin-name">${esc(pl.name)}</span>
            <span class="plugin-spec">${esc(pl.spec)}</span>
            ${already ? '<span class="pill pill-success">目标已安装</span>' : ''}
          </div>
        `;
        const cb = row.querySelector('input');
        renderedEntries.push({ cb, plugin: pl });
        listBox.appendChild(row);
      }
    }

    if (biItems.length > 0) {
      const gh2 = document.createElement('div');
      gh2.className = 'plugin-group-title';
      gh2.textContent = `已开启的 DSH 官方内置插件（${biItems.length} 个）`;
      listBox.appendChild(gh2);

      for (const pl of biItems) {
        const already = dstBiSet.has(pl.name.toLowerCase());
        const supported = !supportedSet || supportedSet.has(pl.name.toLowerCase());
        const row = document.createElement('label');
        row.className = `chk-row ${supported ? '' : 'disabled'}`;
        row.innerHTML = `
          <input type="checkbox" ${supported ? (already ? '' : 'checked') : 'disabled'} />
          <div class="plugin-item-main">
            <span class="plugin-name">${esc(pl.name)}</span>
            <span class="pill pill-accent">官方内置</span>
            ${!supported ? '<span class="pill pill-warning">目标版本不支持</span>' : (already ? '<span class="pill pill-success">目标已开启</span>' : '')}
          </div>
        `;
        const cb = row.querySelector('input');
        renderedEntries.push({ cb, plugin: pl });
        listBox.appendChild(row);
      }
    }
  }

  renderChecklist();
  selSrc.addEventListener('change', renderChecklist);
  selDst.addEventListener('change', renderChecklist);

  wrap.querySelector('#dlgMigToggleAll').addEventListener('click', () => {
    const enabled = renderedEntries.filter((e) => !e.cb.disabled);
    if (enabled.length === 0) return;
    const allChecked = enabled.every((e) => e.cb.checked);
    enabled.forEach((e) => { e.cb.checked = !allChecked; });
  });

  openModal({
    title: '迁移插件与官方特性',
    subtitle: '同步外部已安装插件及已开启的 DSH 官方内置插件到目标实例',
    glyph: '⇄',
    tone: 'accent',
    width: 630,
    bodyEl: wrap,
    buttons: [
      { text: '取消', cls: 'btn-secondary', onClick: closeModal },
      {
        text: '开始迁移',
        cls: 'btn-primary',
        isDefault: true,
        onClick: async () => {
          const picked = renderedEntries
            .filter((e) => !e.cb.disabled && e.cb.checked)
            .map((e) => e.plugin);
          if (picked.length === 0) {
            showToast('请至少勾选一个要迁移的插件', 'warning');
            return;
          }
          const req = {
            sourceKey: selSrc.value,
            targetKey: selDst.value,
            plugins: picked,
            matchTargetVersion: wrap.querySelector('#dlgMigStrategy').value === 'match',
            syncPatchConfig: wrap.querySelector('#dlgMigSyncPatch').checked,
          };
          try {
            const res = await invoke('start_plugin_migration', { req });
            closeModal();
            if (res.instant) {
              showToast(`已秒级同步 ${res.builtinCount} 个官方内置插件 -> ${res.targetName}`, 'success');
              if (res.targetRunning) {
                await promptRestartIfRunning(res.targetName, '插件');
              }
            } else {
              showToast(`开始后台迁移插件 -> ${res.targetName}`, 'info');
            }
          } catch (e) {
            showToast(errMsg(e), 'error', 4200);
          }
        },
      },
    ],
  });
}

// ==================== Dialog: Remove Version (Async Disk Size) ====================
async function openRemoveVersionDialog(version) {
  const wrap = document.createElement('div');
  wrap.innerHTML = `
    <div id="rmVerCard" class="subtle-card" style="padding:10px 12px;margin-bottom:13px">
      <span class="muted">版本目录：versions\\${esc(version)}（计算大小中...）</span>
    </div>

    <label id="rmNpmRow" class="chk-row disabled">
      <input id="rmChkNpm" type="checkbox" disabled />
      <span id="rmNpmText" class="muted">正在统计关联 npm 实例...</span>
    </label>

    <label id="rmSrcRow" class="chk-row disabled" style="margin-top:6px">
      <input id="rmChkSrc" type="checkbox" disabled />
      <span id="rmSrcText" class="muted">正在统计关联源码目录...</span>
    </label>

    <div class="danger-banner">
      删除后无法恢复。选中目录中的会话记录、凭证和已下载的依赖都会一并移除（不会影响共享桌面端 ~/.dsh 数据）。
    </div>
  `;

  let alive = true;
  openModal({
    title: `删除版本 ${version}`,
    subtitle: '移除本地安装的 dsh 版本文件及可选关联实例',
    glyph: '!',
    tone: 'danger',
    width: 560,
    bodyEl: wrap,
    onClose: () => { alive = false; },
    buttons: [
      { text: '取消', cls: 'btn-secondary', onClick: closeModal },
      {
        text: '确认删除',
        cls: 'btn-danger',
        onClick: async () => {
          const deleteInstances = wrap.querySelector('#rmChkNpm').checked;
          const deleteSources = wrap.querySelector('#rmChkSrc').checked;
          closeModal();
          try {
            await invoke('remove_version', { version, deleteInstances, deleteSources });
            showToast(`已开始后台清理版本 ${version}`, 'success');
          } catch (e) {
            await showMessageDialog(errMsg(e), '删除版本失败', { tone: 'danger' });
          }
        },
      },
    ],
  });

  try {
    const usage = await invoke('get_version_usage', { version });
    if (!alive) return;
    wrap.querySelector('#rmVerCard').innerHTML =
      `<span class="muted">版本目录：versions\\${esc(version)}（${esc(usage.versionSizeLabel)}）</span>`;

    const chkNpm = wrap.querySelector('#rmChkNpm');
    const npmRow = wrap.querySelector('#rmNpmRow');
    const npmText = wrap.querySelector('#rmNpmText');
    if (usage.npmInstances.length > 0) {
      chkNpm.disabled = false;
      chkNpm.checked = true;
      npmRow.classList.remove('disabled');
      npmText.className = '';
      npmText.textContent = `同时删除 ${usage.npmInstances.length} 个 npm 实例（${usage.npmInstances.join('、')}）及其配置目录（${usage.npmSizeLabel}）`;
    } else {
      npmText.textContent = '没有 npm 实例使用该版本';
    }

    const chkSrc = wrap.querySelector('#rmChkSrc');
    const srcRow = wrap.querySelector('#rmSrcRow');
    const srcText = wrap.querySelector('#rmSrcText');
    if (usage.sourceInstances.length > 0) {
      chkSrc.disabled = false;
      chkSrc.checked = false;
      srcRow.classList.remove('disabled');
      srcText.className = '';
      const srcPaths = usage.sourceInstances.map((s) => s.source).join('\n');
      srcText.style.whiteSpace = 'pre-wrap';
      srcText.textContent = `同时删除 ${usage.sourceInstances.length} 个源码实例的源码目录和配置目录（${usage.sourceSizeLabel}）：\n${srcPaths}`;
    } else {
      srcText.textContent = '没有关联的源码目录';
    }
  } catch (e) {
    if (alive) showToast(`计算体积失败: ${errMsg(e)}`, 'warning');
  }
}

// ==================== Versions / Node / Registry / Update ====================
async function refreshVersions() {
  try {
    state.versions = await invoke('get_versions_list');
    renderVersions();
  } catch {}
}

async function fetchRegistryVersions(logResult = false) {
  $('lblLatest').textContent = 'dsh 最新：检查中...';
  try {
    const info = await invoke('fetch_registry_versions');
    state.registryInfo = info;
    renderVersions();
    if (logResult) {
      appendLog(`registry 最新版本：${info.latest}   next：${info.next || '-'}   alpha：${info.alpha || '-'}\n`);
    } else {
      appendLog(`已连接 registry，最新版本 ${info.latest}\n`);
    }
  } catch (e) {
    $('lblLatest').textContent = 'dsh 最新：离线';
    appendLog(`无法连接 registry：${errMsg(e)}\n`);
  }
}

async function handleScanNodes(logResult) {
  try {
    state.nodes = await invoke('scan_nodes', { logResult });
    renderNodes();
    if (logResult) showToast(`检测到 ${state.nodes.length} 个 Node 版本`, 'info');
  } catch (e) {
    showToast(errMsg(e), 'error');
  }
}

async function handleSetDefaultNode(nodePath) {
  if (!nodePath) return;
  try {
    state.nodes = await invoke('set_default_node', { nodePath });
    renderNodes();
    showToast('已更新全局默认 Node', 'success');
  } catch (e) {
    await showMessageDialog(errMsg(e), '切换默认 Node', { tone: 'warning' });
  }
}

async function applyRegistryUrl(raw) {
  const trimmed = (raw || '').trim();
  if (!trimmed) return;
  try {
    const url = await invoke('set_registry', { input: trimmed });
    state.config.registry = url;
    updateRegistryUI();
    showToast(`下载源已切换为 ${getRegistryLabel(url)}`, 'success');
  } catch (e) {
    showToast(errMsg(e), 'warning');
    updateRegistryUI();
  }
}

async function handleSaveCustomRegistry() {
  const raw = $('inpCustomRegistry').value.trim();
  if (!raw) {
    showToast('请输入自定义镜像源地址（https://...）', 'warning');
    return;
  }
  await applyRegistryUrl(raw);
}

async function handleTestSingleRegistry() {
  const sel = $('cmbRegistry').value;
  const raw = sel === '__custom__'
    ? ($('inpCustomRegistry').value.trim() || state.config.registry)
    : (sel || state.config.registry);
  $('txtRegistryHint').textContent = `测速中：${raw}`;
  try {
    const res = await invoke('test_registry_speed', { input: raw });
    if (res.ms !== null && res.ms !== undefined) {
      $('txtRegistryHint').textContent = `${res.name}：${res.ms} ms`;
    } else {
      $('txtRegistryHint').textContent = `测速失败：${res.error || '连接超时'}`;
    }
  } catch (e) {
    $('txtRegistryHint').textContent = `测速失败：${errMsg(e)}`;
  }
}

async function handleTestAllRegistries() {
  $('txtRegistryHint').textContent = '正在并发对全部内置下载源测速...';
  const pillsEl = $('registrySpeedList');
  pillsEl.classList.add('hidden');
  try {
    const list = await invoke('test_all_registries_speed');
    pillsEl.innerHTML = list
      .map((r) => {
        if (r.ms !== null && r.ms !== undefined) {
          const cls = r.ms < 400 ? 'pill-success' : (r.ms < 1200 ? 'pill-accent' : 'pill-warning');
          return `<span class="pill ${cls}" style="cursor:pointer" data-url="${esc(r.url)}" title="点击切换到此源">${esc(r.name)}：${r.ms} ms</span>`;
        }
        return `<span class="pill pill-danger">${esc(r.name)}：失败</span>`;
      })
      .join('');
    pillsEl.classList.remove('hidden');
    pillsEl.querySelectorAll('[data-url]').forEach((el) => {
      el.addEventListener('click', async () => {
        await applyRegistryUrl(el.dataset.url);
      });
    });
    updateRegistryUI();
  } catch (e) {
    $('txtRegistryHint').textContent = `测速失败：${errMsg(e)}`;
  }
}

async function handleAppUpdateClick() {
  if (state.pendingRestartVersion) {
    await promptRestartForAppUpdate(state.pendingRestartVersion);
    return;
  }
  if (state.latestUpdate?.hasUpdate) {
    await triggerAppHotUpdate();
    return;
  }

  const btn = $('btnAppUpdate');
  btn.disabled = true;
  btn.textContent = '⟳ 检查中...';
  try {
    const info = await invoke('check_app_update', { silent: false });
    state.latestUpdate = info;
    updateAppUpdateButton();
    if (!info.hasUpdate) {
      await showMessageDialog(`当前已是最新版本 v${info.currentVersion}`, '检查 APP 更新', { tone: 'success' });
    } else {
      await triggerAppHotUpdate();
    }
  } catch (e) {
    await showMessageDialog(`检查 APP 更新失败：${errMsg(e)}`, '检查 APP 更新', { tone: 'danger' });
  } finally {
    btn.disabled = false;
    updateAppUpdateButton();
  }
}

async function triggerAppHotUpdate() {
  const info = state.latestUpdate;
  if (!info) return;
  const ok = await showConfirmDialog(
    `发现新版本 v${info.latestVersion}（当前 v${info.currentVersion}）。\n\n立即执行更新？现有实例与独立数据目录不受影响。`,
    'APP 更新',
    { tone: 'accent', yesText: '立即更新', noText: '取消' }
  );
  if (!ok) return;
  const btn = $('btnAppUpdate');
  btn.disabled = true;
  btn.textContent = '⟳ 升级中...';
  try {
    const res = await invoke('apply_app_update');
    if (res && !res.includes('浏览器')) {
      state.pendingRestartVersion = res;
      updateAppUpdateButton();
      await promptRestartForAppUpdate(res);
    } else {
      showToast(res || '已打开发布页', 'info');
    }
  } catch (e) {
    await showMessageDialog(`更新失败：${errMsg(e)}`, 'APP 更新', { tone: 'danger' });
  } finally {
    btn.disabled = false;
    updateAppUpdateButton();
  }
}

async function promptRestartForAppUpdate(newVer) {
  const runningCount = await invoke('get_running_count');
  if (runningCount > 0) {
    const ans = await showMessageDialog(
      `更新已完成（v${newVer}）。\n\n当前还有 ${runningCount} 个 dsh 实例在运行，重启启动器时一并停止吗？`,
      '重启以完成更新',
      {
        tone: 'accent',
        glyph: '?',
        buttons: [
          { id: 'cancel', text: '稍后重启', cls: 'btn-secondary' },
          { id: 'keep', text: '保留后台重启', cls: 'btn-secondary' },
          { id: 'stop', text: '停止并重启', cls: 'btn-primary', isDefault: true },
        ],
      }
    );
    if (ans === 'cancel') return;
    await invoke('restart_app', { stopRunning: ans === 'stop' });
  } else {
    await invoke('restart_app', { stopRunning: false });
  }
}

// ==================== Event Wiring ====================
function bindUIEvents() {
  // Navigation
  document.querySelectorAll('.nav-tab').forEach((tab) => {
    tab.addEventListener('click', () => switchPage(tab.dataset.page));
  });
  $('btnGoVersions').addEventListener('click', () => switchPage('versions'));
  $('btnGoSettings').addEventListener('click', () => switchPage('settings'));
  $('btnGoRegistry').addEventListener('click', () => switchPage('settings'));
  window.addEventListener('resize', () => requestAnimationFrame(updateNavSlider));

  // Theme & Update
  $('btnTheme').addEventListener('click', toggleTheme);
  $('btnThemeSettings').addEventListener('click', toggleTheme);
  $('btnAppUpdate').addEventListener('click', handleAppUpdateClick);

  // Instance Toolbar
  $('btnStart').addEventListener('click', () => {
    const inst = getSelectedInstance();
    if (!inst) return showMessageDialog('请先选中一个实例。', '提示');
    handleStartInstance(inst.name);
  });
  $('btnStop').addEventListener('click', () => {
    const inst = getSelectedInstance();
    if (inst) handleStopInstance(inst.name);
  });
  $('btnOpen').addEventListener('click', () => {
    const inst = getSelectedInstance();
    if (inst) handleOpenInstanceWeb(inst.name);
  });
  $('btnAdd').addEventListener('click', () => openAddInstanceDialog(''));
  $('btnAddSource').addEventListener('click', async () => {
    try {
      const dir = await invoke('browse_directory', { title: '选择 deepseek-harness 源码目录' });
      if (!dir) return;
      const created = await invoke('add_source_instance', { dir });
      state.selectedInstanceName = created.name;
      showToast(`已添加源码实例 ${created.name}`, 'success');
    } catch (e) {
      await showMessageDialog(errMsg(e), '添加源码实例', { tone: 'warning' });
    }
  });
  $('btnMigratePlugins').addEventListener('click', () => {
    const inst = getSelectedInstance();
    openMigratePluginsDialog(inst ? inst.name : '');
  });
  $('btnEditPort').addEventListener('click', () => {
    const inst = getSelectedInstance();
    if (!inst) return showMessageDialog('请先选中一个实例。', '提示');
    handleEditPort(inst);
  });
  $('btnImport').addEventListener('click', async () => {
    try {
      const count = await invoke('import_local_instances');
      if (count === 0) {
        await showMessageDialog('没有发现新的本机 dsh 安装。', '导入本机');
      } else {
        showToast(`成功导入 ${count} 个本机实例`, 'success');
      }
    } catch (e) {
      await showMessageDialog(errMsg(e), '导入本机失败', { tone: 'danger' });
    }
  });
  $('btnRemove').addEventListener('click', () => {
    const inst = getSelectedInstance();
    if (inst) handleRemoveInstance(inst);
  });

  // Quick Node Bar
  $('cmbNode').addEventListener('change', (e) => {
    if (e.target.value) handleSetDefaultNode(e.target.value);
  });
  $('btnScanNode').addEventListener('click', () => handleScanNodes(true));

  // Versions Page
  $('btnCreateFromVersion').addEventListener('click', () => {
    openAddInstanceDialog(state.selectedVersion || '');
  });
  $('btnRemoveVersion').addEventListener('click', () => {
    if (!state.selectedVersion) {
      return showMessageDialog('请先在「已安装版本」里选中一个版本。', '提示');
    }
    openRemoveVersionDialog(state.selectedVersion);
  });
  $('btnCheckUpdate').addEventListener('click', () => fetchRegistryVersions(true));
  $('btnInstall').addEventListener('click', async () => {
    const ver = $('cmbAvailable').value;
    if (!ver) return showMessageDialog('请选择要安装的版本。', '提示');
    try {
      await invoke('install_version', { version: ver });
    } catch (e) {
      await showMessageDialog(errMsg(e), '安装失败', { tone: 'danger' });
    }
  });

  // Clicking dist-tag card selects that version in combo
  [
    ['txtTagLatest', () => state.registryInfo?.latest],
    ['txtTagNext', () => state.registryInfo?.next],
    ['txtTagAlpha', () => state.registryInfo?.alpha],
  ].forEach(([id, getter]) => {
    $(id).parentElement.addEventListener('click', () => {
      const ver = getter();
      if (!ver) return;
      const cmb = $('cmbAvailable');
      if ([...cmb.options].some((o) => o.value === ver)) {
        cmb.value = ver;
        showToast(`已选择 ${ver}`, 'info', 1600);
      } else {
        showToast(`${ver} 已安装在本地`, 'info', 1800);
      }
    });
  });

  // Settings Page
  $('btnSetDefaultNode').addEventListener('click', () => {
    if (!state.selectedNodePath) {
      return showMessageDialog('请先在 Node 列表中选中一个版本。', '提示');
    }
    handleSetDefaultNode(state.selectedNodePath);
  });
  $('btnScanNodeSettings').addEventListener('click', () => handleScanNodes(true));
  $('btnBrowseNode').addEventListener('click', async () => {
    try {
      const picked = await invoke('browse_node_exe');
      if (picked) await handleSetDefaultNode(picked);
    } catch (e) {
      await showMessageDialog(errMsg(e), '选择 Node', { tone: 'warning' });
    }
  });
  $('cmbRegistry').addEventListener('change', async (e) => {
    const val = e.target.value;
    if (val === '__custom__') {
      $('customRegistryRow').classList.remove('hidden');
      const inp = $('inpCustomRegistry');
      if (!inp.value) inp.value = state.config.registry || '';
      inp.focus();
      inp.select();
    } else {
      $('customRegistryRow').classList.add('hidden');
      await applyRegistryUrl(val);
    }
  });
  $('btnSaveRegistry').addEventListener('click', handleSaveCustomRegistry);
  $('inpCustomRegistry').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') handleSaveCustomRegistry();
  });
  $('btnTestRegistry').addEventListener('click', handleTestSingleRegistry);
  $('btnTestAllRegistry').addEventListener('click', handleTestAllRegistries);
  $('btnOpenDataRoot').addEventListener('click', () => {
    invoke('open_data_root').catch((e) => showToast(errMsg(e), 'error'));
  });
  $('btnOpenVersionsRoot').addEventListener('click', () => {
    invoke('open_versions_root').catch((e) => showToast(errMsg(e), 'error'));
  });
  $('btnOpenVersionsQuick').addEventListener('click', () => {
    invoke('open_versions_root').catch((e) => showToast(errMsg(e), 'error'));
  });
  $('btnUseAppVersionsDir').addEventListener('click', () => {
    handleSetVersionsDir('__app__');
  });
  $('btnPickVersionsDir').addEventListener('click', async () => {
    const picked = await invoke('browse_directory', { title: '选择 dsh 版本存放目录' });
    if (picked) await handleSetVersionsDir(picked);
  });

  // Log Actions
  $('btnClearLog').addEventListener('click', () => clearLog());
  $('btnOpenLogFile').addEventListener('click', () => {
    invoke('open_log_file').catch((e) => showToast(errMsg(e), 'error'));
  });
  $('btnToggleLog').addEventListener('click', toggleLogDrawer);
  setupLogResizer();

  // Global Dismiss
  $('modalCloseBtn').addEventListener('click', closeModal);
  $('modalOverlay').addEventListener('click', (e) => {
    if (e.target === $('modalOverlay')) closeModal();
  });
  document.addEventListener('click', () => closeContextMenu());
  document.addEventListener('contextmenu', (e) => {
    if (!e.target.closest('#tbodyInstances')) closeContextMenu();
  });
}

async function bindBackendEvents() {
  await listen('log-append', (payload) => {
    appendLog(payload.text, payload.logPath || null);
  });
  await listen('log-clear', (logPath) => {
    clearLog(logPath || '');
  });
  await listen('instances-changed', (list) => {
    state.instances = list || [];
    renderInstances();
  });
  await listen('versions-changed', (list) => {
    state.versions = list || [];
    renderVersions();
  });
  await listen('install-state', (payload) => {
    state.installing = !!payload.busy;
    $('txtInstallState').textContent = payload.text || '就绪';
    $('btnInstall').disabled = state.installing;
  });
  await listen('plugin-migration-done', async (payload) => {
    if (payload.ok) {
      showToast(`插件迁移完成 -> ${payload.targetName}`, 'success');
      if (payload.targetRunning) {
        await promptRestartIfRunning(payload.targetName, '插件');
      }
    } else {
      await showMessageDialog(
        `插件迁移失败（退出码 ${payload.exitCode}），请查看下方运行日志。`,
        '迁移插件',
        { tone: 'danger' }
      );
    }
  });
  await listen('close-requested', async (runningCount) => {
    const ans = await showMessageDialog(
      `还有 ${runningCount} 个实例在运行，退出时一并停止？`,
      '退出确认',
      {
        tone: 'accent',
        glyph: '?',
        buttons: [
          { id: 'cancel', text: '取消', cls: 'btn-secondary' },
          { id: 'keep', text: '保留后台退出', cls: 'btn-secondary' },
          { id: 'stop', text: '停止并退出', cls: 'btn-primary', isDefault: true },
        ],
      }
    );
    if (ans === 'stop') {
      await invoke('confirm_app_exit', { stopRunning: true });
    } else if (ans === 'keep') {
      await invoke('confirm_app_exit', { stopRunning: false });
    }
  });
}

// ==================== Bootstrap ====================
async function bootstrap() {
  bindUIEvents();
  await bindBackendEvents();

  try {
    const data = await invoke('get_bootstrap');
    state.appVersion = data.appVersion;
    state.installRoot = data.installRoot;
    state.dataRoot = data.dataRoot;
    state.versionsRoot = data.versionsRoot;
    state.versionsInAppDir = !!data.versionsInAppDir;
    state.config = data.config;
    state.registryPresets = data.registryPresets || [];
    state.instances = data.instances || [];
    state.versions = data.versions || [];
    state.nodes = data.nodes || [];
    state.defaultCwd = data.defaultCwd || '';
    state.pendingRestartVersion = data.pendingRestartVersion || null;

    $('cmbRegistry').innerHTML = [
      ...state.registryPresets.map((p) => `<option value="${esc(p.url)}">${esc(p.name)} (${esc(p.url)})</option>`),
      `<option value="__custom__">自定义镜像源…</option>`,
    ].join('');

    updatePathsUI();
    if (data.activeLogPath) $('txtLogPath').textContent = data.activeLogPath;

    applyTheme(state.config.theme);
    updateRegistryUI();
    updateAppUpdateButton();
    renderNodes();
    renderInstances();
    renderVersions();
    requestAnimationFrame(updateNavSlider);

    if (state.nodes.length > 0) {
      const vers = state.nodes.map((n) => n.version).join('、');
      const active = state.nodes.find((n) => n.isActive) || state.nodes[0];
      appendLog(`已检测到 ${state.nodes.length} 个本机 Node 版本（${vers}），当前使用 ${active.version}\n`);
    } else {
      appendLog('未在本机检测到 Node.js，请点击「重新扫描」或「浏览」选择 node.exe。\n');
    }
    appendLog(`数据目录：${state.dataRoot}\n`);
    appendLog(`dsh 版本目录：${state.versionsRoot}\n`);
    appendLog(`默认工作目录：${state.defaultCwd}\n`);

    // Silent background checks
    fetchRegistryVersions(false);
    invoke('check_app_update', { silent: true })
      .then((info) => {
        state.latestUpdate = info;
        updateAppUpdateButton();
      })
      .catch(() => {});
  } catch (e) {
    await showMessageDialog(`初始化失败：${errMsg(e)}`, '出错了', { tone: 'danger' });
  }
}

bootstrap();
