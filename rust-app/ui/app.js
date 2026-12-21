// 游戏社区签到助手 · Rust + Tauri v2。界面只通过 bridge.js 与后台通信。
(() => {
  'use strict';

  const bridge = window.app;
  const bridgeOk = typeof bridge?.invoke === 'function';

  async function invoke(channel, payload) {
    if (!bridgeOk) return { ok: false, error: '请通过签到助手主程序启动' };
    try {
      return await bridge.invoke(channel, payload) || { ok: false, error: '后台没有返回结果' };
    } catch {
      // 不回显 IPC 异常，避免其中的请求参数被带到界面或日志。
      return { ok: false, error: '暂时无法连接签到服务，请稍后重试' };
    }
  }

  function onEvent(event, handler) {
    if (!bridge?.on) return;
    try {
      const unsubscribe = bridge.on(event, handler);
      window.addEventListener('pagehide', unsubscribe, { once: true });
    } catch {
      $('#bridge-warn').textContent = '暂时无法接收实时更新，请重新打开签到助手。';
      $('#bridge-warn').classList.remove('hidden');
    }
  }

  /* ==================== 状态 ==================== */
  const state = {
    settings: null,          // settings:load 结果
    games: [],               // games:list
    accounts: [],            // accounts:list（无凭据字段）
    taskStatus: null,        // system:task:status
    appInfo: null,           // app:info
    page: 'accounts',
  };

  // 每次打开新建会话，异步回调只更新对应的弹窗。输入内容不写入本地存储。
  let dlg = null;

  /* ==================== 小工具 ==================== */
  const $ = (sel) => document.querySelector(sel);
  const $$ = (sel) => Array.prototype.slice.call(document.querySelectorAll(sel));

  function esc(s) {
    return String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({
      '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
    }[c]));
  }

  /** ⓘ 悬浮提示：data-tip + title 兜底（键盘/无障碍） */
  function tip(text) {
    const t = String(text == null ? '' : text);
    return '<span class="tip" data-tip="' + esc(t) + '" title="' + esc(t) + '" tabindex="0">ⓘ</span>';
  }

  function fmtTime(iso) {
    if (!iso) return '';
    const d = new Date(iso);
    if (isNaN(d.getTime())) return '';
    const p = (x) => String(x).padStart(2, '0');
    return p(d.getHours()) + ':' + p(d.getMinutes()) + ':' + p(d.getSeconds());
  }

  /* ---------- Toast ---------- */
  function toast(msg, type) {
    const root = $('#toast-root');
    if (!root) return;
    const el = document.createElement('div');
    el.className = 'toast ' + (type || 'info');
    el.textContent = msg;
    root.appendChild(el);
    if (root.childElementCount > 3) root.firstElementChild.remove();
    setTimeout(() => { el.style.opacity = '0'; el.style.transition = 'opacity .25s'; }, 3400);
    setTimeout(() => { if (el.parentNode) el.parentNode.removeChild(el); }, 3700);
  }

  /* ---------- 确认弹窗 ---------- */
  function confirmDialog(text) {
    return new Promise((resolve) => {
      const modal = $('#confirm-modal');
      $('#confirm-text').textContent = text;
      modal.classList.remove('hidden');
      const done = (v) => {
        modal.classList.add('hidden');
        $('#confirm-ok').removeEventListener('click', okH);
        $('#confirm-cancel').removeEventListener('click', cancelH);
        resolve(v);
      };
      const okH = () => done(true);
      const cancelH = () => done(false);
      $('#confirm-ok').addEventListener('click', okH);
      $('#confirm-cancel').addEventListener('click', cancelH);
    });
  }

  /* ==================== 页面切换 ==================== */
  function switchPage(page) {
    state.page = page;
    $$('.tab').forEach((t) => {
      const active = t.dataset.page === page;
      t.classList.toggle('active', active);
      if (active) t.setAttribute('aria-current', 'page');
      else t.removeAttribute('aria-current');
    });
    $$('.page').forEach((p) => p.classList.toggle('active', p.id === 'page-' + page));
    $('#main').scrollTop = 0;
    if (page === 'calendar') { loadCalendarPage(); }
    if (page === 'accounts') { renderAccounts(); }
  }

  /* ==================== 初始化加载 ==================== */
  async function init() {
    if (!bridgeOk) {
      $('#bridge-warn').classList.remove('hidden');
      // 独立打开 HTML 时仅供预览布局，禁用真实输入和操作。
      state.games = [
        { id: 'kuro', name: '鸣潮', community: '库街区', loginMethods: ['sms', 'web', 'paste'] },
        { id: 'mihoyo', name: '崩铁', community: '米游社', loginMethods: ['web', 'paste'] },
        { id: 'tajiduo', name: '异环', community: '塔吉多', loginMethods: ['sms', 'paste'] },
      ];
      state.settings = { defaultTime: '06:00', games: {} };
    } else {
      const [g, a, s, i] = await Promise.all([
        invoke('games:list'), invoke('accounts:list'), invoke('settings:load'),
        invoke('app:info'),
      ]);
      if (g.ok && Array.isArray(g.games)) state.games = g.games;
      if (a.ok && Array.isArray(a.accounts)) state.accounts = a.accounts;
      if (s.ok && s.settings) state.settings = s.settings;
      if (!state.settings) {
        $('#bridge-warn').textContent = '无法读取设置，请重新打开签到助手。';
        $('#bridge-warn').classList.remove('hidden');
      } else {
        state.settings.games ||= {};
      }
      if (i.ok && i.info) state.appInfo = i.info;
      if (state.appInfo && state.appInfo.version) document.title = '游戏社区签到助手 v' + state.appInfo.version;
      const as = await invoke('system:autostart:get');
      if (state.settings && as.ok && typeof as.enabled === 'boolean') state.settings.autoStart = as.enabled;
      refreshTaskStatus();
    }

    bindStaticEvents();
    onEvent('event:log', handleLogEvent);
    onEvent('event:progress', handleProgressEvent);
    onEvent('event:accounts', () => { refreshAccounts(); if (state.page === 'calendar') loadCalendarPage(); });
    onEvent('event:webLogin', handleWebLoginEvent);
    onEvent('event:visibility', handleVisibilityEvent);

    renderAll();
    if (!bridgeOk || !state.settings) {
      $$('#btn-run-all, .panel-global input, .panel-global select, #page-notify input, #page-notify button, #page-notify select, .method-panel input, .method-panel textarea, .method-panel button')
        .forEach((el) => { el.disabled = true; });
    }
  }

  function renderAll() {
    renderHeader();
    renderAccounts();
    renderSystemPanel();
    renderNotify();
    renderFooter();
  }

  /* ==================== 顶栏/页脚 ==================== */
  function renderHeader() {
    renderNextTrigger();
    renderAppVersion();
  }

  function renderAppVersion() {
    const el = $('#app-version');
    if (!el) return;
    if (state.appInfo && state.appInfo.version) {
      el.textContent = 'v' + state.appInfo.version;
      el.classList.add('has-version');
    } else {
      el.textContent = '';
      el.classList.remove('has-version');
    }
  }

  function renderFooter() {
    const f = $('#footer');
    if (!f) return;
    const v = state.appInfo?.version ? 'v' + state.appInfo.version : '';
    const dir = state.appInfo && state.appInfo.dataDir ? (' · 数据目录：' + state.appInfo.dataDir) : '';
    // 凭据加密状态警示（页脚）
    let warns = '';
    const enc = state.appInfo && state.appInfo.encryption;
    if (enc) {
      const list = [];
      if (enc.mode === 'plain') list.push('DPAPI 未启用，请检查凭据加密状态');
      if (enc.hasPlainFlag) list.push('检测到历史明文凭据，建议重新绑定账号');
      if (list.length) warns = ' ⚠️ ' + list.join('；');
    }
    f.textContent = '游戏社区签到助手 ' + v + dir + warns;
    f.classList.toggle('footer-warn', !!warns);
  }

  function openAbout() {
    const info = state.appInfo;
    if (!info) return;
    $('#about-version').textContent = '版本 v' + info.version;
    const meta = [info.runtime || 'Rust + Tauri v2 (WebView2)'];
    if (typeof info.packaged === 'boolean') meta.push(info.packaged ? '打包版' : '开发版');
    if (info.buildTime) meta.push('构建于 ' + info.buildTime);
    $('#about-meta').textContent = meta.join(' · ');
    $('#about-datadir').textContent = '数据目录：' + (info.dataDir || '未提供');
    const enc = info.encryption || {};
    let status = 'DPAPI 加密状态未知';
    if (enc.mode === 'plain') status = 'DPAPI 未启用，凭据以明文保存';
    else if (enc.available === false) status = 'DPAPI 不可用';
    else if (enc.available || enc.mode === 'encrypted' || enc.mode === 'dpapi') status = '凭据已加密（Windows DPAPI）';
    if (enc.hasPlainFlag) status += '，检测到历史明文凭据';
    $('#about-encryption').textContent = status;
    $('#about-modal').classList.remove('hidden');
  }

  function closeAbout() { $('#about-modal').classList.add('hidden'); }

  /* 下次触发时间：启用游戏 × 有启用账号，取最近一次（今天未到则今天，否则明天） */
  function renderNextTrigger() {
    const el = $('#next-trigger');
    if (!el) return;
    const s = state.settings;
    if (!s) return;
    const now = new Date();
    const p = (x) => String(x).padStart(2, '0');
    const today = p(now.getHours()) + ':' + p(now.getMinutes());
    const items = [];
    for (const a of state.accounts) {
      if (a.enabled === false) continue;
      const gs = (s.games || {})[a.game];
      if (gs?.enabled === false) continue;
      const t = effectiveTime(a, s);   // 统一走本文件唯一的 effectiveTime()，别再内联一份回退逻辑
      if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(t)) continue;
      const g = state.games.find((x) => x.id === a.game);
      const day = t > today ? '今天' : '明天';
      items.push({ text: day + ' ' + t + ' ' + (g ? g.name : a.game) + '·' + (a.nickname || a.id), sort: (day === '今天' ? 0 : 1) + t });
    }
    items.sort((a, b) => (a.sort < b.sort ? -1 : 1));
    const shown = items.slice(0, 2);
    el.textContent = items.length
      ? ('下次签到：' + shown.map((i) => i.text).join(' · ') + (items.length > 2 ? ' …' : ''))
      : '未启用签到（请到账号管理页设置时间并启用）';
    el.title = items.length ? items.map((i) => i.text).join('\n') : '未启用签到';
    el.setAttribute('aria-label', el.title);
  }

  /* ==================== 账号管理页 ==================== */
  function gameIcon(g) { return (g && g.icon) ? g.icon : '🎮'; }

  function renderAccounts() {
    const box = $('#game-cards');
    if (!box) return;
    const s = state.settings || { games: {} };

    // 全局统一时间输入回显 + 违反「全局最晚」的提示
    const gdi = $('#set-default-time');
    if (gdi) gdi.value = s.defaultTime || '06:00';
    const gh = $('#global-time-hint');
    if (gh) {
      const late = [];
      for (const g of state.games) { const t = (s.games || {})[g.id] && (s.games[g.id].time || ''); if (t && t > s.defaultTime) late.push(g.name); }
      for (const a of state.accounts) { if (a.time && a.time > s.defaultTime) late.push((a.nickname || a.id)); }
      gh.textContent = late.length ? '⚠ ' + late.join('、') + ' 的时间晚于全局，请调整' : '未单独设置的游戏/账号使用该时间 · 所有游戏/账号时间都不能晚于它';
    }

    if (!state.games.length) {
      box.innerHTML = '<div class="empty-list">无法读取内置游戏，请重新打开签到助手。</div>';
      return;
    }
    box.innerHTML = state.games.map((g) => {
      const gs = (s.games || {})[g.id] || { enabled: true };
      const gTime = gs.time || '';
      const accounts = state.accounts.filter((a) => a.game === g.id);
      const rows = accounts.length
        ? accounts.map((a) => {
          const lr = a.lastResult;
          let lastHtml = '<span class="info">尚未签到</span>';
          if (lr && lr.title) {
            const cls = lr.ok ? 'ok' : (lr.ok === false ? 'fail' : 'info');
            const when = [lr.date, fmtTime(lr.at)].filter(Boolean).join(' ');
            lastHtml = '<span class="' + cls + '">' + esc(lr.title) + (lr.reward ? '（' + esc(lr.reward) + '）' : '') + (when ? ' · ' + esc(when) : '') + '</span>';
          }
          const eff = effectiveTime(a, s);
          const effText = a.time ? ('生效：' + esc(eff)) : (gTime ? '跟随游戏 ' + esc(gTime) : (s.defaultTime ? '跟随全局 ' + esc(s.defaultTime) : ''));
          return (
            '<div class="account-row" data-account="' + esc(a.id) + '">' +
              '<div class="account-info">' +
                '<div class="account-line1">' +
                  '<span class="account-nickname">' + esc(a.nickname || '未命名账号') + '</span>' +
                  (a._decryptFailed ? '<span class="account-warning">凭据解密失败，请重新登录</span>' : '') +
                  '<span class="account-last">最近结果：' + lastHtml + '</span>' +
                '</div>' +
                '<div class="account-line2">' +
                  '<label class="time-label">🕐 签到时间</label>' +
                  '<input class="input time-input acct-time" type="time" step="60" data-role="account-time" data-id="' + esc(a.id) + '" value="' + esc(a.time || '') + '" title="留空=跟随游戏/全局">' +
                  '<span class="eff-hint">' + effText + '</span>' +
                  tip('留空=跟随游戏统一时间（游戏也没设就用全局）。设置后只对这个账号生效。想让某个账号晚点签，需要把全局时间也调到更晚（全局=兜底的最后时间）。') +
                  '<span class="acct-err"></span>' +
                '</div>' +
              '</div>' +
              '<div class="account-actions">' +
                '<label class="switch" title="停用后不参与定时签到与补跑">' +
                  '<input type="checkbox" data-role="account-enabled" data-id="' + esc(a.id) + '"' + (a.enabled !== false ? ' checked' : '') + '>' +
                  '<span class="track"></span><span>启用</span>' +
                '</label>' +
                '<button class="btn mini" data-role="run-account" data-id="' + esc(a.id) + '">立即签到</button>' +
                '<button class="btn mini danger" data-role="remove-account" data-id="' + esc(a.id) + '">删除</button>' +
              '</div>' +
            '</div>'
          );
        }).join('')
        : '<div class="empty-list">暂无账号，点击右上角「+ 添加账号」即可绑定</div>';

      return (
        '<div class="game-card' + (gs.enabled === false ? ' game-off' : '') + '" data-game="' + esc(g.id) + '">' +
          '<div class="game-card-head">' +
            '<div class="card-head-left">' +
              '<span class="game-mark" aria-hidden="true">' + esc(gameIcon(g)) + '</span>' +
              '<div class="game-heading-copy">' +
                '<span class="game-title">' + esc(g.name) + '</span>' +
                '<span class="game-community">' + esc(g.community) + '</span>' +
                '<span class="game-account-count">' + accounts.length + ' 个账号</span>' +
              '</div>' +
            '</div>' +
            '<div class="card-head-right">' +
              '<label class="switch" title="关闭后该游戏全部账号不参与定时签到">' +
                '<input type="checkbox" data-role="game-enabled" data-game="' + esc(g.id) + '"' + (gs.enabled !== false ? ' checked' : '') + '>' +
                '<span class="track"></span><span>启用签到</span>' +
              '</label>' +
              '<button class="btn mini" data-role="run-game" data-game="' + esc(g.id) + '">立即签到</button>' +
              '<button class="btn primary mini" data-role="add-account" data-game="' + esc(g.id) + '">+ 添加账号</button>' +
            '</div>' +
          '</div>' +
          '<div class="game-time-box">' +
            '<label class="time-label">游戏时间</label>' +
            '<input class="input time-input game-time-input" type="time" step="60" data-role="game-time" data-game="' + esc(g.id) + '" value="' + esc(gTime) + '" title="留空=跟随全局 ' + esc(gTime || s.defaultTime || '') + '">' +
            '<span class="eff-hint">' + (gTime ? '生效：' + esc(gTime) : (s.defaultTime ? '跟随全局 ' + esc(s.defaultTime) : '')) + '</span>' +
            tip('该游戏所有账号的默认签到时间；某账号单独设置了时间则优先用它的。留空=跟随全局。') +
          '</div>' +
          '<div class="account-list">' + rows + '</div>' +
        '</div>'
      );
    }).join('');
    if (!bridgeOk || !state.settings) {
      $$('#game-cards input, #game-cards button').forEach((el) => {
        el.disabled = bridgeOk || el.dataset.role !== 'add-account';
      });
    }
  }

  // 账号和顶栏使用相同的时间优先级。
  function effectiveTime(a, s) {
    s = s || state.settings || {};
    const gs = (s.games || {})[a.game] || {};
    return a.time || gs.time || s.defaultTime || '';
  }

  async function refreshAccounts() {
    const r = await invoke('accounts:list');
    if (r.ok && Array.isArray(r.accounts)) { state.accounts = r.accounts; renderAccounts(); renderNextTrigger(); }
  }

  // 日常设置变更不携带通知配置，防止回写页面上的掩码或未保存的输入。
  async function savePreferences(changes) {
    const settings = { ...state.settings, ...changes };
    delete settings.notify;
    const result = await invoke('settings:save', { settings });
    if (result.ok) Object.assign(state.settings, changes);
    return result;
  }

  function saveGameSettings(game, changes) {
    const games = state.settings.games;
    return savePreferences({ games: { ...games, [game]: { ...games[game], ...changes } } });
  }

  /* ---------- 账号页操作 ---------- */
  async function onAccountAction(target) {
    const role = target.dataset.role;
    if (role === 'game-enabled') {
      const game = target.dataset.game;
      const checked = target.checked;
      const r = await saveGameSettings(game, { enabled: checked });
      if (r.ok) { toast(checked ? '已启用 ' + gameName(game) + ' 签到' : '已停用 ' + gameName(game) + ' 签到', 'success'); }
      else toast('保存失败：' + (r.error || ''), 'error');
      renderAccounts(); renderNextTrigger();
      return;
    }
    if (role === 'account-enabled') {
      const id = target.dataset.id;
      const checked = target.checked;
      const r = await invoke('accounts:setEnabled', { id: id, enabled: checked });
      if (r.ok) toast(checked ? '账号已启用' : '账号已停用', 'success');
      else toast('操作失败：' + (r.error || ''), 'error');
      refreshAccounts();
      return;
    }
    if (role === 'run-account') {
      const id = target.dataset.id;
      target.disabled = true;
      const r = await invoke('run:account', { id: id });
      target.disabled = false;
      if (r.ok) toast('已执行，结果见签到日历：' + (r.summary || ''), 'success');
      else toast('执行失败：' + (r.error || ''), 'error');
      refreshAccounts();
      return;
    }
    if (role === 'run-game') {
      const game = target.dataset.game;
      target.disabled = true;
      const r = await invoke('run:game', { gameId: game });
      target.disabled = false;
      if (r.ok) toast(gameName(game) + '签到执行完成（结果见签到日历）', r.summary ? 'success' : 'info');
      else toast('执行失败：' + (r.error || ''), 'error');
      refreshAccounts();
      return;
    }
    if (role === 'remove-account') {
      const id = target.dataset.id;
      const acc = state.accounts.find((a) => a.id === id);
      const name = (acc && acc.nickname) || id;
      const ok = await confirmDialog('确定删除账号「' + name + '」？删除后无法恢复。');
      if (!ok) return;
      const r = await invoke('accounts:remove', { id: id });
      if (r.ok) { toast('账号已删除', 'success'); refreshAccounts(); }
      else toast('删除失败：' + (r.error || ''), 'error');
      return;
    }
    if (role === 'add-account') {
      const game = state.games.find((g) => g.id === target.dataset.game);
      if (game) openLoginDialog(game);
    }
  }

  function gameName(id) {
    const g = state.games.find((x) => x.id === id);
    return g ? g.name : id;
  }

  /* ==================== 账号页：系统设置面板 ==================== */
  function renderSystemPanel() {
    const s = state.settings;
    if (!s) return;
    const ab = $('#set-autostart'); if (ab) ab.checked = !!s.autoStart;
    const st = $('#set-systask'); if (st) st.checked = !!s.useSystemTask;
    const cbEl = $('#set-close-behavior');
    if (cbEl) cbEl.value = s.closeBehavior === 'exit' ? 'exit' : 'tray';
    renderTimerHint();
    renderTaskStatus();
  }

  /* 定时方式提示：游戏/账号时间靠内置定时器（挂后台）；全局时间是系统任务兜底 */
  function renderTimerHint() {
    const el = $('#timer-mode-hint');
    if (!el) return;
    const s = state.settings || {};
    el.textContent = '各账号会在设定时间自动签到，请保持助手在后台运行。' +
      (s.useSystemTask
        ? '系统任务已开启，即使助手没有运行，Windows 也会在全局时间启动助手补签。'
        : '开启系统任务后，Windows 可在全局时间启动助手补签。');
  }

  async function refreshTaskStatus() {
    const result = await invoke('system:task:status');
    state.taskStatus = result.ok && Array.isArray(result.tasks) ? result.tasks : null;
    renderTaskStatus();
  }

  function renderTaskStatus() {
    const box = $('#systask-status');
    if (!box) return;
    if (!state.taskStatus) {
      box.textContent = '暂未获取到系统任务状态。';
      return;
    }
    if (!state.taskStatus.length) {
      box.textContent = '当前没有系统任务。开启上方开关后，将按全局时间创建「签到助手-全局」任务。';
      return;
    }
    box.innerHTML = '<div class="task-line">本应用系统计划任务（仅操作「签到助手-*」前缀任务）：</div>' +
      state.taskStatus.map((t) =>
        '<div class="task-line">· ' + esc(t.name) + '（' + esc(t.time || '') + '）— ' +
        (t.synced ? '<span class="synced">✓ 已同步</span>' : '<span class="unsynced">⚠ 未同步</span>') + '</div>'
      ).join('');
  }

  /** 全局统一时间：在失焦或按回车时保存（避免输入过程中逐位触发重绘抢焦点） */
  async function onDefaultTimeChange() {
    const inp = $('#set-default-time');
    const msg = $('#global-time-msg');
    const s = state.settings;
    const val = inp.value;
    if (val === (s.defaultTime || '')) return;
    msg.textContent = ''; msg.className = 'form-msg';
    if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(val)) { msg.textContent = '时间格式不正确（应为 HH:mm）'; msg.className = 'form-msg err'; inp.value = s.defaultTime || ''; return; }
    // 前置校验：任何游戏/账号时间不得晚于新全局时间
    const late = [];
    for (const g of state.games) { const t = (s.games || {})[g.id] && (s.games[g.id].time || ''); if (t && t > val) late.push(g.name + ' ' + t); }
    for (const a of state.accounts) { if (a.time && a.time > val) late.push((a.nickname || a.id) + ' ' + a.time); }
    if (late.length) {
      msg.textContent = '无法保存：以下时间晚于新全局时间，请先调整（或把全局时间设晚）：' + late.join('、');
      msg.className = 'form-msg err';
      inp.value = s.defaultTime || '';
      return;
    }
    const r = await savePreferences({ defaultTime: val });
    if (r.ok) {
      msg.textContent = '✓ 全局统一时间已设为 ' + val; msg.className = 'form-msg ok';
      toast('全局统一时间已设为 ' + val, 'success');
      renderAccounts(); renderNextTrigger();
      refreshQqbotStatus();
      if (s.useSystemTask) refreshTaskStatus();
    } else {
      msg.textContent = '保存失败：' + (r.error || ''); msg.className = 'form-msg err';
      inp.value = s.defaultTime || '';
    }
  }

  /** 游戏统一时间：失焦或按回车时保存；留空=跟随全局；不得晚于全局 */
  async function onGameTimeChange(inp) {
    const game = inp.dataset.game;
    const val = inp.value;
    const s = state.settings;
    const gs = s.games[game] || {};
    if (val === (gs.time || '')) return;
    if (val && !/^([01]\d|2[0-3]):[0-5]\d$/.test(val)) { toast('时间格式不正确（应为 HH:mm）', 'error'); inp.value = gs.time || ''; return; }
    if (val && val > s.defaultTime) {
      toast(gameName(game) + '时间不能晚于全局统一时间（' + s.defaultTime + '），如需设晚请先调晚全局时间', 'error');
      inp.value = gs.time || '';
      return;
    }
    const r = await saveGameSettings(game, { time: val });
    if (r.ok) {
      const gmsg = $('#global-time-msg');
      if (gmsg) { gmsg.textContent = ''; gmsg.className = 'form-msg'; }
      toast(gameName(game) + '签到时间已' + (val ? '设为 ' + val : '改为跟随全局 ' + (s.defaultTime || '')), 'success');
      renderAccounts(); renderNextTrigger();
    } else {
      toast('保存失败：' + (r.error || ''), 'error');
      renderAccounts();
    }
  }

  /** 账号自定义时间：失焦或按回车时保存；留空=跟随游戏/全局；不得晚于全局 */
  async function onAccountTimeChange(inp) {
    const id = inp.dataset.id;
    const val = inp.value;
    const acc = state.accounts.find((a) => a.id === id);
    if (val === ((acc && acc.time) || '')) return;
    const row = inp.closest('.account-row');
    const errEl = row ? row.querySelector('.acct-err') : null;
    if (errEl) { errEl.textContent = ''; }
    if (val && !/^([01]\d|2[0-3]):[0-5]\d$/.test(val)) {
      if (errEl) { errEl.textContent = '时间格式不正确（HH:mm）'; }
      inp.value = (acc && acc.time) || '';
      return;
    }
    if (val && val > state.settings.defaultTime) {
      if (errEl) { errEl.textContent = '不能晚于全局统一时间（' + state.settings.defaultTime + '），如需设晚请先调晚全局时间'; }
      inp.value = (acc && acc.time) || '';
      return;
    }
    const r = await invoke('accounts:setTime', { id: id, time: val });
    if (r.ok) {
      const gmsg = $('#global-time-msg');
      if (gmsg) { gmsg.textContent = ''; gmsg.className = 'form-msg'; }
      toast('账号签到时间已' + (val ? '设为 ' + val : '恢复跟随游戏/全局'), 'success');
      refreshAccounts(); renderNextTrigger();
    } else {
      if (errEl) { errEl.textContent = r.error || '保存失败'; }
      inp.value = (acc && acc.time) || '';
    }
  }

  async function onAutostartToggle(checked) {
    const s = state.settings;
    const r = await invoke('system:autostart:set', { enabled: checked });
    const msg = $('#systask-msg');
    if (!r.ok) {
      msg.textContent = '设置失败：' + (r.error || ''); msg.className = 'form-msg err';
      s.autoStart = !checked; $('#set-autostart').checked = !checked;
      return;   // 注册表未改成功时不再把状态写入设置
    }
    s.autoStart = checked;
    const rs = await savePreferences({ autoStart: checked });
    if (rs.ok) {
      msg.textContent = '✓ 开机自启已' + (checked ? '开启' : '关闭'); msg.className = 'form-msg ok';
    } else {
      // 注册表已切换但设置持久化失败——如实提示，不谎报成功
      msg.textContent = '开机自启已' + (checked ? '开启' : '关闭') + '，但设置保存失败：' + (rs.error || '');
      msg.className = 'form-msg err';
    }
  }

  async function onSystaskToggle(checked) {
    const msg = $('#systask-msg');
    msg.textContent = ''; msg.className = 'form-msg';
    const r = await savePreferences({ useSystemTask: checked });
    if (!r.ok) {
      $('#set-systask').checked = !checked;
      msg.textContent = '保存失败，系统计划任务未变更：' + (r.error || ''); msg.className = 'form-msg err';
      toast('系统计划任务设置保存失败：' + (r.error || ''), 'error');
      return;
    }
    if (r.taskSync && r.taskSync.ok === false) {
      // 保存成功但后台自动同步任务失败：如实报告（不手动补 sync，避免按磁盘旧值误删）
      msg.textContent = '设置已保存，但系统任务同步失败：' + (r.taskSync.detail || ''); msg.className = 'form-msg err';
      toast('系统任务同步失败：' + (r.taskSync.detail || ''), 'error');
    } else {
      msg.textContent = checked ? '✓ 系统计划任务已开启并同步' : '✓ 系统计划任务已关闭并清除';
      msg.className = 'form-msg ok';
      toast(checked ? '系统计划任务已写入' : '系统计划任务已清除', 'success');
    }
    refreshTaskStatus();
    renderTimerHint();
  }

  // 关闭窗口时退出或保留托盘中的后台引擎。
  async function onCloseBehaviorChange(value) {
    const s = state.settings;
    if (value !== 'tray' && value !== 'exit') return;
    const msg = $('#systask-msg');
    msg.textContent = ''; msg.className = 'form-msg';
    const r = await savePreferences({ closeBehavior: value });
    if (r.ok) {
      msg.textContent = value === 'exit'
        ? '✓ 已设：关闭窗口=直接退出（不再后台常驻；已开启系统计划任务仍会到点自动补签到）'
        : '✓ 关闭窗口后会释放界面内存，签到助手继续在托盘运行';
      msg.className = 'form-msg ok';
      toast('关闭窗口行为已更新', 'success');
    } else {
      $('#set-close-behavior').value = s.closeBehavior || 'tray';
      msg.textContent = '保存失败：' + (r.error || ''); msg.className = 'form-msg err';
    }
  }

  /* ==================== 签到日历页（游戏切换 + 单张月历 + 日期明细） ==================== */
  const calState = { year: 0, month: 0, data: {}, gameId: '', detailGame: '', detailDate: '', error: '', dataRequest: 0, detailRequest: 0 };
  const calPad = (x) => String(x).padStart(2, '0');

  function todayDs() {
    const n = new Date();
    return n.getFullYear() + '-' + calPad(n.getMonth() + 1) + '-' + calPad(n.getDate());
  }

  async function loadCalendarPage() {
    if (!state.games.length) {
      calState.dataRequest++; calState.detailRequest++;
      $('#cal-games').innerHTML = '';
      $('#cal-cards').innerHTML = '<div class="empty-list">无法读取内置游戏，暂时不能显示日历。</div>';
      $('#cal-title').textContent = '';
      $('#cal-day-detail').classList.add('hidden');
    } else {
      const now = new Date();
      if (!calState.year) { calState.year = now.getFullYear(); calState.month = now.getMonth() + 1; }
      if (await loadCalendarData()) renderCalendar();
    }
    loadRecentLogs();
  }

  async function loadCalendarData() {
    const request = ++calState.dataRequest;
    const r = await invoke('calendar:month', { year: calState.year, month: calState.month });
    if (request !== calState.dataRequest) return false;
    calState.data = (r.ok && r.games) ? r.games : {};
    calState.error = r.ok ? '' : (r.error || '暂时无法读取签到记录，请切换月份后重试');
    return true;
  }

  function monthDoneCount(gameId) {
    const d = calState.data[gameId] || {};
    let n = 0;
    for (const k of Object.keys(d)) if (k <= todayDs() && d[k].status === 'ok') n++;
    return n;
  }

  function buildMiniCalendar(gameId) {
    const data = calState.data[gameId] || {};
    const dsToday = todayDs();
    const first = new Date(calState.year, calState.month - 1, 1);
    const daysInMonth = new Date(calState.year, calState.month, 0).getDate();
    const offset = (first.getDay() + 6) % 7;
    let html = ['一', '二', '三', '四', '五', '六', '日'].map((w) => '<div class="cal-wd">' + w + '</div>').join('');
    for (let i = 0; i < offset; i++) html += '<div class="cal-cell cal-blank"></div>';
    for (let d = 1; d <= daysInMonth; d++) {
      const ds = calState.year + '-' + calPad(calState.month) + '-' + calPad(d);
      const st = data[ds];
      const isToday = ds === dsToday;
      const isFuture = ds > dsToday;
      let cls = 'cal-cell', mark = '', status = '';
      if (!isFuture) {
        if (st && st.status === 'ok') { cls += ' cal-ok'; mark = '已签'; status = '当天全部成功'; }
        else if (st) { cls += ' cal-fail'; mark = '未完'; status = '失败或部分未完成'; }
        else { cls += ' cal-fail cal-nodata'; mark = '无记录'; status = '当天无签到记录'; }
      } else {
        cls += ' cal-future'; status = '尚未到这一天';
      }
      if (isToday) cls += ' cal-today';
      const rewards = (st && Array.isArray(st.rewards)) ? st.rewards : [];
      const hasReward = !isFuture && rewards.length > 0;
      const tip = hasReward ? '🎁 ' + rewards.join('\n🎁 ') + '\n' : '';
      const rewardText = hasReward ? '<span class="cal-reward-text">' + esc(rewards.join('、')) + '</span>' : '';
      const top = '<span class="cal-celltop"><span class="cal-daynum">' + d + (isToday ? '<small class="cal-today-label">今天</small>' : '') + '</span><span class="cal-day-status">' + mark + '</span></span>';
      const selected = ds === calState.detailDate;
      html += '<button type="button" class="cal-day' + (selected ? ' is-selected' : '') + '"' + (isFuture ? ' disabled' : ' data-clickable="1"') +
        ' data-game="' + esc(gameId) + '" data-date="' + ds + '" aria-pressed="' + selected + '"' +
        (isToday ? ' aria-current="date"' : '') + ' title="' + esc(ds + ' · ' + status + '\n' + tip + (isFuture ? '' : '点击查看当天明细')) + '"' +
        ' aria-label="' + esc(ds + '，' + status + (hasReward ? '，' + rewards.join('、') : '')) + '">' +
        '<span class="' + cls + '">' + top + rewardText + '</span></button>';
    }
    return html;
  }

  function renderCalendar() {
    const box = $('#cal-cards');
    if (!box) return;
    $('#cal-title').textContent = calState.year + '年' + calState.month + '月';
    const game = state.games.find((g) => g.id === calState.gameId) || state.games[0];
    if (!game) return;
    calState.gameId = game.id;
    const prefix = calState.year + '-' + calPad(calState.month) + '-';
    const lastDay = prefix + calPad(new Date(calState.year, calState.month, 0).getDate());
    if (!calState.detailDate.startsWith(prefix)) calState.detailDate = prefix + '01' > todayDs() ? '' : (lastDay < todayDs() ? lastDay : todayDs());
    $('#cal-games').innerHTML = state.games.map((g) => {
      const okCount = monthDoneCount(g.id);
      const selected = g.id === game.id;
      return '<button type="button" class="cal-game-tab' + (selected ? ' selected' : '') + '" data-cal-game="' + esc(g.id) + '" aria-pressed="' + selected + '">' +
        '<span class="cal-game-icon" aria-hidden="true">' + esc(gameIcon(g)) + '</span>' +
        '<span class="cal-game-copy"><strong>' + esc(g.name) + '</strong><small>' + esc(g.community) + (calState.error ? ' · 记录未读取' : ' · 已完成 ' + okCount + ' 天') + '</small></span>' +
        '<span class="cal-game-check" aria-hidden="true">' + (selected ? '✓' : '') + '</span></button>';
    }).join('');
    box.innerHTML = '<div class="cal-card" data-game="' + esc(game.id) + '">' +
      (calState.error ? '<div class="empty-list">读取失败：' + esc(calState.error) + '</div>' : '<div class="cal-grid mini">' + buildMiniCalendar(game.id) + '</div>') + '</div>';
    const detail = $('#cal-day-detail');
    detail.classList.remove('hidden');
    if (calState.detailDate && !calState.error) showDayDetail(game.id, calState.detailDate);
    else {
      calState.detailRequest++;
      detail.innerHTML = '<div class="cal-detail-head">日期明细</div><div class="cal-detail-empty">' + (calState.error ? '记录读取失败，暂不显示日期结果。' : '这个月还没开始，回到今天查看签到结果。') + '</div>';
    }
  }

  async function showDayDetail(gameId, ds) {
    const request = ++calState.detailRequest;
    calState.detailGame = gameId;
    calState.detailDate = ds;
    const box = $('#cal-day-detail');
    if (!box) return;
    box.classList.remove('hidden');
    const g = state.games.find((x) => x.id === gameId);
    const head = '<div class="cal-detail-head"><span class="cal-detail-label">账号明细</span><h3>' + esc(ds) + '</h3><p>' + esc(g ? g.name : gameId) + '</p></div>';
    box.innerHTML = head + '<div class="cal-detail-empty">正在读取记录…</div>';
    $$('.cal-day[data-clickable]').forEach((day) => {
      const selected = day.dataset.game === gameId && day.dataset.date === ds;
      day.classList.toggle('is-selected', selected);
      day.setAttribute('aria-pressed', String(selected));
    });
    const r = await invoke('results:history', { date: ds });
    if (request !== calState.detailRequest || gameId !== calState.gameId) return;
    const results = (r.ok && r.results) ? r.results : {};
    const list = results[gameId] || [];
    box.innerHTML = head;
    if (!r.ok) { box.innerHTML += '<div class="cal-detail-empty">读取失败：' + esc(r.error || '请稍后重试') + '</div>'; return; }
    if (!list.length) { box.innerHTML += '<div class="cal-detail-empty">当天还没有签到记录。<br>可到「账号管理」查看账号状态或立即签到。</div>'; return; }
    box.innerHTML += list.map((it) =>
      '<div class="result-row">' +
        '<span class="result-badge">' + (it.ok ? '✅' : '❌') + '</span>' +
        '<div class="result-main"><strong>' + esc(it.nickname || '未命名账号') + '</strong><p>' + esc(it.title || '') + '</p>' +
        (it.reward ? '<span class="result-reward">' + esc(it.reward) + '</span>' : '') +
        (it.at ? '<span class="result-time">' + esc(fmtTime(it.at)) + '</span>' : '') + '</div>' +
      '</div>').join('');
  }

  async function moveCalMonth(delta) {
    let m = calState.month + delta, y = calState.year;
    if (m < 1) { m = 12; y--; }
    if (m > 12) { m = 1; y++; }
    calState.year = y; calState.month = m; calState.detailDate = ''; calState.detailRequest++;
    if (await loadCalendarData()) renderCalendar();
  }

  async function calGoToday() {
    const now = new Date();
    calState.year = now.getFullYear(); calState.month = now.getMonth() + 1;
    calState.detailDate = ''; calState.detailRequest++;
    if (await loadCalendarData()) renderCalendar();
  }

  async function loadRecentLogs() {
    const r = await invoke('logs:recent', { n: 200 });
    const stream = $('#log-stream');
    if (!stream) return;
    stream.innerHTML = '';
    if (r.ok && Array.isArray(r.logs)) r.logs.slice(-500).forEach((l) => appendLogLine(l.time, l.msg, false));
    else stream.innerHTML = '<div class="log-line msg-error">无法获取日志</div>';
    if ($('#log-autoscroll').checked) scrollLogToBottom();
  }

  function appendLogLine(time, msg, scroll = true) {
    const stream = $('#log-stream');
    if (!stream) return;
    const div = document.createElement('div');
    let cls = '';
    const m = String(msg || '');
    if (/❌|失败|错误|异常/.test(m)) cls = ' msg-error';
    else if (/⚠️|警告|跳过|过期|降级|极验/.test(m)) cls = ' msg-warn';
    else if (/✅|成功|完成/.test(m)) cls = ' msg-success';
    div.innerHTML = '<span class="log-time">' + esc(fmtTime(time)) + '</span>' + esc(m);
    div.className = 'log-line' + cls;
    stream.appendChild(div);
    // 日志流 DOM 上限 500 条（长期常驻降内存；点开日历/日志仍自动重拉，不丢信息）
    const max = 500;
    while (stream.childNodes.length > max) stream.removeChild(stream.firstChild);
    if (scroll && $('#log-autoscroll').checked) scrollLogToBottom();
  }

  function scrollLogToBottom() {
    const stream = $('#log-stream');
    if (stream) stream.scrollTop = stream.scrollHeight;
  }

  /* ==================== 通知设置页 ==================== */
  const SECRET_FIELDS = [
    { channel: 'email', key: 'pass', inputId: 'notify-email-pass' },
    { channel: 'qqbot', key: 'appSecret', inputId: 'notify-qqbot-secret' },
  ];
  const MASK = '********';

  // 页面状态只保留掩码。新密钥仅从输入框交给当前的保存或测试请求。
  function maskSecrets(notify) {
    for (const { channel, key } of SECRET_FIELDS) {
      if (notify[channel]?.[key]) notify[channel][key] = MASK;
    }
  }

  function renderNotify() {
    const s = state.settings;
    if (!s) return;
    const n = s.notify || {};
    maskSecrets(n);
    for (const { channel, key, inputId } of SECRET_FIELDS) {
      $('#' + inputId).value = n[channel]?.[key] || '';
    }
    // 邮箱授权码由 SECRET_FIELDS 统一处理。
    const em = n.email || {};
    $('#notify-email-host').value = em.smtpHost || '';
    $('#notify-email-port').value = em.smtpPort || '';
    $('#notify-email-user').value = em.user || '';
    $('#notify-email-to').value = em.to || '';
    // QQ 机器人回显（appSecret 由 SECRET_FIELDS 通用掩码回显）
    const q = n.qqbot || {};
    $('#notify-qqbot-appid').value = q.appId || '';
    refreshQqbotStatus();
  }

  // null 表示保留已有密钥，空字符串表示用户主动清空。
  function buildNotifyPayload() {
    const out = {
      email: {
        smtpHost: $('#notify-email-host').value.trim(),
        smtpPort: $('#notify-email-port').value.trim(),
        user: $('#notify-email-user').value.trim(),
        pass: null,
        to: $('#notify-email-to').value.trim(),
      },
      qqbot: { appId: $('#notify-qqbot-appid').value.trim(), appSecret: null },  // openid 由绑定流程写入
    };
    for (const f of SECRET_FIELDS) {
      const input = $('#' + f.inputId).value;
      out[f.channel][f.key] = input === MASK ? null : input;
    }
    return out;
  }

  async function saveNotify() {
    const msg = $('#notify-msg');
    msg.textContent = ''; msg.className = 'form-msg';
    const notify = buildNotifyPayload();
    const r = await invoke('settings:save', { settings: { ...state.settings, notify } });
    if (!r.ok) {
      msg.textContent = '保存失败：' + (r.error || '请稍后重试');
      msg.className = 'form-msg err';
      return false;
    }
    const masked = {};
    for (const { channel, key, inputId } of SECRET_FIELDS) {
      const input = $('#' + inputId);
      const saved = notify[channel][key];
      const display = saved === '' ? '' : MASK;
      if (input.value === saved) input.value = display;
      masked[channel] = { ...notify[channel], [key]: display };
    }
    state.settings.notify = masked;
    msg.textContent = '✓ 通知设置已保存（密钥未改动时保留原值）';
    msg.className = 'form-msg ok';
    toast('通知设置已保存', 'success');
    return true;
  }

  async function testNotify(channel) {
    const cfg = buildNotifyPayload()[channel];
    const btn = $('.btn-test[data-channel="' + channel + '"]');
    if (btn) btn.disabled = true;
    const r = await invoke('notify:test', { channel: channel, cfg: cfg });
    if (btn) btn.disabled = false;
    if (r.ok) { toast(channel + ' 测试发送成功：' + (r.detail || ''), 'success'); }
    else toast(channel + ' 测试失败：' + (r.error || '发送失败'), 'error');
  }

  /* ---------- QQ 机器人：绑定轮询与状态直显 ---------- */
  let qqBindPollTimer = null;

  function renderQqbotStatus(r) {
    const el = $('#notify-qqbot-status');
    if (!el) return;
    const b = r.bind || {};
    const rp = r.report || {};
    // 发送时刻直显（= 全局统一签到时间 + 30 分钟）
    const tEl = $('#notify-qqbot-time');
    if (tEl) {
      const pad = (x) => String(x).padStart(2, '0');
      tEl.textContent = rp.sendTime
        ? '日报每天 ' + pad(rp.sendTime.hh) + ':' + pad(rp.sendTime.mm) + ' 自动发送（=「全局统一签到时间 + 30 分钟」）'
        : '日报在「全局统一签到时间 + 30 分钟」后自动发送';
    }
    // 上次发送结果直显
    const repEl = $('#notify-qqbot-report');
    if (repEl) {
      if (rp.lastError) { repEl.textContent = '⚠️ 上次日报发送失败：' + rp.lastError; repEl.className = 'form-msg err'; }
      else if (rp.lastDate) { repEl.textContent = '上次日报：' + rp.lastDate + ' 已发送 ✅'; repEl.className = 'form-msg ok'; }
      else { repEl.textContent = ''; repEl.className = 'form-msg'; }
    }
    // 绑定状态
    const waiting = b.status === 'connecting' || b.status === 'waiting';
    if (waiting) {
      // 安全 DOM 构造（码只含 [A-Z2-9]，仍不做 innerHTML 拼接）
      el.textContent = '';
      el.appendChild(document.createTextNode('⏳ 请在 QQ 里给机器人发送绑定码：'));
      const codeEl = document.createElement('b');
      codeEl.textContent = b.code || '…';
      el.appendChild(codeEl);
      el.appendChild(document.createTextNode('（3 分钟内有效）'));
      el.className = 'form-msg';
    } else if (b.status === 'done') {
      el.textContent = '✅ 绑定成功' + (b.openid ? '（身份尾号 ' + b.openid.slice(-6) + '）' : '');
      el.className = 'form-msg ok';
    } else if (b.status === 'error' || b.status === 'expired') {
      el.textContent = '⚠️ ' + (b.error || '绑定失败，请重试');
      el.className = 'form-msg err';
    } else if (b.openid) {
      el.textContent = '✅ 已绑定（身份尾号 ' + b.openid.slice(-6) + '）';
      el.className = 'form-msg ok';
    } else {
      el.textContent = '未绑定：点「开始绑定」并在 QQ 里给机器人发一条消息';
      el.className = 'form-msg';
    }
    const btn = $('#btn-qqbot-bind');
    if (btn) { btn.disabled = waiting; btn.textContent = waiting ? '绑定中…' : '开始绑定'; }
    const cancel = $('#btn-qqbot-cancel');
    if (cancel) cancel.classList.toggle('hidden', !waiting);
  }

  async function refreshQqbotStatus() {
    if (!$('#notify-qqbot-status')) return;
    const r = await invoke('qqbot:status');
    if (!r.ok) return;
    renderQqbotStatus(r);
    // 从托盘重建界面时，恢复尚未完成的绑定轮询。
    if (!qqBindPollTimer && ['connecting', 'waiting'].includes(r.bind?.status)) startQqbotPoll();
  }

  function stopQqbotPoll() {
    if (qqBindPollTimer) { clearInterval(qqBindPollTimer); qqBindPollTimer = null; }
  }

  function startQqbotPoll() {
    stopQqbotPoll();
    let tries = 0;
    qqBindPollTimer = setInterval(async () => {
      tries++;
      const r = await invoke('qqbot:status');
      if (r.ok) renderQqbotStatus(r);
      const st = r.ok && r.bind && r.bind.status;
      if (st === 'done' || st === 'error' || st === 'expired' || tries > 140) stopQqbotPoll();
    }, 1500);
  }

  async function bindQqbot() {
    if (!await saveNotify()) return;
    const r = await invoke('qqbot:bind:start');
    if (!r.ok) {
      const el = $('#notify-qqbot-status');
      if (el) { el.textContent = '⚠️ ' + (r.error || '无法开始绑定'); el.className = 'form-msg err'; }
      return;
    }
    toast('绑定已开始：请把界面上显示的绑定码发给 QQ 里的机器人', 'success');
    startQqbotPoll();
    refreshQqbotStatus();
  }

  /* ==================== 登录弹窗 ==================== */
  // 按后台返回的顺序展示。方式标识可能是 cookie / token，表单统一按 kind 选择。
  function buildMethods(game) {
    const methods = [];
    for (const entry of game.loginMethods || []) {
      const m = typeof entry === 'string' ? { id: entry } : entry;
      if (!m || m.disabled) continue;
      const kind = m.kind || (['cookie', 'token'].includes(m.id) ? 'paste' : m.id);
      if (!['sms', 'web', 'paste'].includes(kind) || methods.some((x) => x.kind === kind)) continue;
      const label = kind === 'sms' ? '短信验证码'
        : kind === 'web' ? '网页登录'
        : game.id === 'mihoyo' || m.id === 'cookie' ? '粘贴 Cookie' : '粘贴 token';
      methods.push({ ...m, kind, label });
    }
    return methods;
  }

  function renderDlgHelp(method) {
    const box = $('#dlg-help');
    box.open = false;
    const help = method.help || {};
    const links = Array.isArray(help.links) ? help.links : (help.url ? [{ url: help.url, text: help.urlText }] : []);
    const steps = Array.isArray(help.steps) ? help.steps : [];
    const urls = links.filter((link) => /^https:\/\//i.test(link.url)).map((link) =>
      '<div class="help-link"><a href="' + esc(link.url) + '" target="_blank" rel="noopener noreferrer">' +
      esc(link.text || link.url) + '</a></div>'
    ).join('');
    const instructions = steps.length
      ? '<ol class="help-steps">' + steps.map((step) => '<li>' + esc(step) + '</li>').join('') + '</ol>'
      : '';
    const hint = method.kind === 'paste' || !steps.length ? esc(method.hint || '') : '';
    $('#dlg-help-content').innerHTML = urls + hint + instructions;
    box.classList.toggle('hidden', !urls && !hint && !instructions);
  }

  function openLoginDialog(game) {
    const methods = buildMethods(game);
    if (!methods.length) {
      toast('暂时没有可用的登录方式，请稍后再试', 'warn');
      return;
    }
    dlg = { game, methods, active: null, timer: null, webRequest: null, submitting: false, opener: document.activeElement };
    $('#dlg-title').textContent = '添加账号 · ' + game.name + '（' + game.community + '）';
    $('#dlg-send-code').disabled = !bridgeOk;
    $('#dlg-send-code').textContent = '发送验证码';
    $$('#dlg-sms-login, #dlg-paste-login').forEach((btn) => {
      btn.disabled = !bridgeOk;
      btn.textContent = '登录并绑定';
    });
    $('#dlg-back').textContent = '返回' + methods[0].label;
    $('#dlg-alt-wrap').classList.toggle('hidden', methods.length < 2);
    $('#dlg-methods').innerHTML = methods.slice(1).map((m) =>
      '<button class="btn" data-method="' + m.kind + '">' + m.label + '</button>'
    ).join('');
    $('.degrade-actions').innerHTML = methods.filter((m) => m.kind !== 'web').map((m) =>
      '<button class="btn secondary" data-switch="' + m.kind + '">改用' + m.label + '</button>'
    ).join('');

    $('#login-modal').classList.remove('hidden');
    $('#app').inert = true;
    selectMethod(methods[0].kind);
  }

  function resetPaste() {
    $('#dlg-paste').value = '';
    $('#dlg-paste-show').checked = false;
    $('#dlg-paste').classList.add('masked');
  }

  function cancelWebLogin() {
    if (!dlg.webRequest) return;
    dlg.webRequest = null;
    invoke('login:webCancel', { game: dlg.game.id });
  }

  function selectMethod(kind) {
    if (!dlg || dlg.submitting || kind === dlg.active) return;
    const method = dlg.methods.find((m) => m.kind === kind);
    if (!method) return;
    cancelWebLogin();
    resetPaste();
    dlg.active = kind;
    const primary = method === dlg.methods[0];
    $('#dlg-alt-wrap').open = !primary;
    $('#dlg-alt-wrap summary').textContent = primary ? '遇到问题？展开其他登录方式' : '其他登录方式';
    $('#dlg-back').classList.toggle('hidden', primary);
    $('#dlg-method-name').textContent = kind === 'web' ? '一键网页登录' : method.label;
    $$('#dlg-methods button').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.method === kind)));
    $$('.method-panel').forEach((panel) => panel.classList.toggle('hidden', panel.id !== 'panel-' + kind));
    setDlgMsg('');
    renderDlgHelp(method);

    if (kind === 'web') resetWebPanel();
    if (kind === 'paste') {
      $('#dlg-paste-hint').textContent = '请' + method.label + '，仅用于绑定账号。请勿将内容发给他人。';
      $('#dlg-paste').placeholder = '在此' + method.label + '…';
    }
    $('.login-modal .modal-body').scrollTop = 0;
    const focus = { sms: '#dlg-mobile', web: '#dlg-web-open', paste: '#dlg-paste' };
    $(bridgeOk ? focus[kind] : '#dlg-close').focus();
  }

  function setDlgMsg(text, type) {
    const el = $('#dlg-msg');
    el.textContent = text;
    el.className = 'dialog-msg' + (type ? ' ' + type : '');
  }

  function closeLoginDialog() {
    if (!dlg) return;
    clearInterval(dlg.timer);
    cancelWebLogin();
    $('#login-modal').classList.add('hidden');
    $('#app').inert = false;
    $('#dlg-mobile').value = '';
    $('#dlg-code').value = '';
    resetPaste();
    setDlgMsg('');
    $('#dlg-web-degrade-reason').textContent = '';
    dlg.opener?.focus({ preventScroll: true });
    dlg = null;
  }

  function finishLogin() {
    toast('「' + dlg.game.name + '」账号添加成功', 'success');
    closeLoginDialog();
    refreshAccounts();
  }

  function startSmsCountdown() {
    const btn = $('#dlg-send-code');
    let remaining = 60;
    btn.textContent = '重新发送（60 秒）';
    dlg.timer = setInterval(() => {
      remaining--;
      if (remaining > 0) {
        btn.textContent = '重新发送（' + remaining + ' 秒）';
      } else {
        clearInterval(dlg.timer);
        btn.disabled = false;
        btn.textContent = '发送验证码';
      }
    }, 1000);
  }

  function validMobile(mobile) {
    if (/^1[3-9]\d{9}$/.test(mobile)) return true;
    setDlgMsg('请输入正确的 11 位手机号', 'err');
    return false;
  }

  async function onSendSms() {
    const btn = $('#dlg-send-code');
    if (btn.disabled || dlg.submitting) return;
    const mobile = $('#dlg-mobile').value.trim();
    if (!validMobile(mobile)) return;
    btn.disabled = true;
    btn.textContent = '发送中…';
    const session = dlg;
    const r = await invoke('login:sendSms', { game: session.game.id, mobile });
    if (session !== dlg) return;
    if (r.needCaptcha || !r.ok) {
      btn.disabled = false;
      btn.textContent = '发送验证码';
      if (dlg.active !== 'sms') return;
      if (r.needCaptcha) {
        setDlgMsg('需要人机验证。请用官方 App 给同一手机号发码后在这里填写，或展开其他登录方式。', 'warn');
      } else {
        setDlgMsg(r.error || '验证码发送失败，请稍后重试', 'err');
      }
      return;
    }
    startSmsCountdown();
    if (dlg.active === 'sms') {
      setDlgMsg('验证码已发送，请查收短信', 'ok');
      $('#dlg-code').focus();
    }
  }

  async function submitLogin() {
    if (!bridgeOk || !dlg || dlg.submitting) return;
    const session = dlg;
    const payload = { game: dlg.game.id };
    const sms = dlg.active === 'sms';
    if (sms) {
      payload.mobile = $('#dlg-mobile').value.trim();
      payload.code = $('#dlg-code').value.trim();
      if (!validMobile(payload.mobile)) return;
      if (!/^\d{4,8}$/.test(payload.code)) return setDlgMsg('请输入正确的验证码', 'err');
    } else {
      payload.raw = $('#dlg-paste').value.trim();
      if (!payload.raw) return setDlgMsg('请先粘贴凭据内容', 'err');
    }
    const btn = $(sms ? '#dlg-sms-login' : '#dlg-paste-login');
    dlg.submitting = true;
    btn.disabled = true;
    btn.textContent = '登录中…';
    setDlgMsg('');
    const r = await invoke(sms ? 'login:sms' : 'login:paste', payload);
    if (session !== dlg) return;
    dlg.submitting = false;
    btn.disabled = false;
    btn.textContent = '登录并绑定';
    if (r.ok && r.account) finishLogin();
    else setDlgMsg(r.error || '登录失败，请检查后重试', 'err');
  }

  function resetWebPanel() {
    const btn = $('#dlg-web-open');
    btn.disabled = !bridgeOk;
    btn.textContent = '🌐 打开' + dlg.game.community + '登录窗口（自动提取账号）';
    $('#dlg-web-status').textContent = '';
    $('#dlg-web-degrade').classList.add('hidden');
  }

  function showWebFailure(reason) {
    resetWebPanel();
    $('#dlg-web-degrade-reason').textContent = reason || '未能自动绑定账号，请重试或选择其他方式。';
    $('#dlg-web-degrade').classList.remove('hidden');
  }

  async function onWebOpen() {
    if (!dlg || dlg.webRequest) return;
    const btn = $('#dlg-web-open');
    btn.disabled = true;
    btn.textContent = '正在打开窗口…';
    $('#dlg-web-status').textContent = '';
    $('#dlg-web-degrade').classList.add('hidden');
    const request = invoke('login:webOpen', { game: dlg.game.id });
    dlg.webRequest = request;
    const r = await request;
    // 用户可能已切换方式，或窗口事件比打开请求先到。
    if (dlg?.webRequest !== request) return;
    if (!r.ok) {
      dlg.webRequest = null;
      showWebFailure(r.error);
      return;
    }
    btn.textContent = '等待网页登录…';
    $('#dlg-web-status').textContent = '请在新窗口完成登录，成功后会自动返回。';
  }

  function handleWebLoginEvent(ev) {
    if (!dlg?.webRequest || ev?.game !== dlg.game.id) return;
    dlg.webRequest = null;
    if (ev.status === 'success' && ev.account) {
      finishLogin();
    } else if (ev.status === 'closed') {
      resetWebPanel();
      $('#dlg-web-status').textContent = '登录窗口已关闭，可重新打开或改用其他方式。';
    } else {
      showWebFailure(ev.error);
    }
  }

  /* ==================== 事件处理 ==================== */
  function handleLogEvent(ev) {
    if (!ev) return;
    appendLogLine(ev.time, ev.msg);
  }

  // 窗口暂时不可见时清空日志，恢复时按需重拉。
  function handleVisibilityEvent(ev) {
    if (!ev) return;
    const stream = $('#log-stream');
    if (!stream) return;
    if (ev.visible === false) {
      state._hiddenOnce = true;
      stream.innerHTML = '';
    } else if (ev.visible === true && state._hiddenOnce) {
      state._hiddenOnce = false;
      if (state.page === 'calendar') loadRecentLogs();
    }
  }

  function handleProgressEvent(ev) {
    if (!ev) return;
    if (ev.type === 'account-done') {
      const title = (ev.result && ev.result.title) || ev.summary || '签到完成';
      toast(title, ev.result && ev.result.ok ? 'success' : 'warn');
      refreshAccounts();
      if (state.page === 'calendar') loadCalendarPage();   // 刷新当天日历状态
    } else if (ev.type === 'game-done') {
      toast(gameName(ev.gameId) + ' 签到结束：成功 ' + ev.ok + ' / 失败 ' + ev.fail, ev.fail > 0 ? 'warn' : 'success');
      refreshAccounts();
      if (state.page === 'calendar') loadCalendarPage();   // 刷新当天日历状态
    }
  }

  /* ==================== 静态事件绑定 ==================== */
  function bindStaticEvents() {
    // 页面切换
    $$('.tab').forEach((t) => t.addEventListener('click', () => switchPage(t.dataset.page)));

    // 立即签到全部
    $('#btn-run-all').addEventListener('click', async (e) => {
      e.target.disabled = true;
      const r = await invoke('run:all', {});
      e.target.disabled = false;
      if (r.ok) toast('全部签到执行完成（结果见签到日历）', 'success');
      else toast('执行失败：' + (r.error || ''), 'error');
      refreshAccounts();
    });

    // 账号管理页（事件委托）
    $('#game-cards').addEventListener('click', (e) => {
      const btn = e.target.closest('[data-role]');
      if (!btn) return;
      if (['run-account', 'run-game', 'remove-account', 'add-account'].indexOf(btn.dataset.role) >= 0) onAccountAction(btn);
    });
    $('#game-cards').addEventListener('change', (e) => {
      const t = e.target;
      if (t.dataset.role === 'game-enabled' || t.dataset.role === 'account-enabled') onAccountAction(t);
    });
    // 时间输入统一在失焦或按回车时提交，避免 <input type="time"> 键入第一位数字就触发重绘失焦。
    $('#game-cards').addEventListener('focusout', (e) => {
      const t = e.target;
      if (t.dataset.role === 'game-time') onGameTimeChange(t);
      else if (t.dataset.role === 'account-time') onAccountTimeChange(t);
    });
    $('#game-cards').addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' || e.isComposing) return;
      const t = e.target;
      if (t.dataset.role === 'game-time' || t.dataset.role === 'account-time') {
        e.preventDefault();
        t.blur();
      }
    });

    // 全局时间同样改为失焦或按回车提交
    $('#set-default-time').addEventListener('blur', onDefaultTimeChange);
    $('#set-default-time').addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); e.target.blur(); }
    });
    $('#set-autostart').addEventListener('change', (e) => onAutostartToggle(e.target.checked));
    $('#set-systask').addEventListener('change', (e) => onSystaskToggle(e.target.checked));

    const cbEl = $('#set-close-behavior');
    if (cbEl) cbEl.addEventListener('change', (e) => onCloseBehaviorChange(e.target.value));

    // 签到日历：游戏切换、月份导航与日期明细
    $('#cal-prev').addEventListener('click', () => moveCalMonth(-1));
    $('#cal-next').addEventListener('click', () => moveCalMonth(1));
    $('#cal-today').addEventListener('click', calGoToday);
    $('#cal-games').addEventListener('click', (e) => {
      const tab = e.target.closest('[data-cal-game]');
      if (!tab) return;
      calState.gameId = tab.dataset.calGame;
      renderCalendar();
      const current = $$('#cal-games button').find((b) => b.dataset.calGame === calState.gameId);
      if (current) current.focus({ preventScroll: true });
    });
    // 点任意日历格子 → 显示该游戏该日明细
    document.addEventListener('click', async (e) => {
      const cell = e.target.closest('.cal-day[data-clickable]');
      if (cell) {
        const g = cell.dataset.game;
        const d = cell.dataset.date;
        if (g && d) {
          await showDayDetail(g, d);
          if (calState.gameId === g && calState.detailDate === d && window.matchMedia('(max-width: 1279px)').matches) {
            $('#cal-day-detail').scrollIntoView({ block: 'nearest', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
          }
        }
      }
    });
    $('#log-autoscroll').addEventListener('change', () => { if ($('#log-autoscroll').checked) scrollLogToBottom(); });
    $('.details-panel').addEventListener('toggle', (e) => {
      if (e.target.open && $('#log-autoscroll').checked) scrollLogToBottom();
    });

    // 通知设置页
    $('#btn-save-notify').addEventListener('click', async () => {
      if (await saveNotify()) refreshQqbotStatus();
    });
    $$('.btn-test').forEach((b) => b.addEventListener('click', () => testNotify(b.dataset.channel)));
    // QQ 机器人绑定
    $('#btn-qqbot-bind').addEventListener('click', bindQqbot);
    $('#btn-qqbot-cancel').addEventListener('click', async () => {
      await invoke('qqbot:bind:cancel');
      stopQqbotPoll();
      refreshQqbotStatus();
    });

    // 登录弹窗
    $('#dlg-close').addEventListener('click', closeLoginDialog);
    $('#dlg-web-open').addEventListener('click', onWebOpen);
    $('#dlg-back').addEventListener('click', () => selectMethod(dlg.methods[0].kind));
    $('#dlg-methods').addEventListener('click', (e) => {
      const btn = e.target.closest('[data-method]');
      if (btn) selectMethod(btn.dataset.method);
    });
    $('#dlg-web-degrade').addEventListener('click', (e) => {
      const btn = e.target.closest('[data-switch]');
      if (btn) selectMethod(btn.dataset.switch);
    });
    $('#dlg-send-code').addEventListener('click', onSendSms);
    $('#dlg-sms-login').addEventListener('click', submitLogin);
    $('#dlg-paste-login').addEventListener('click', submitLogin);
    $('#dlg-paste-show').addEventListener('change', (e) => {
      $('#dlg-paste').classList.toggle('masked', !e.target.checked);
    });

    // 关于弹窗
    $('#app-version').addEventListener('click', openAbout);
    $('#about-close').addEventListener('click', closeAbout);
    $('#about-ok').addEventListener('click', closeAbout);
    $('#about-modal').addEventListener('click', (e) => { if (e.target.id === 'about-modal') closeAbout(); });
    // 弹窗内 Enter 快捷提交
    $('#login-modal').addEventListener('keydown', (e) => {
      if (e.key === 'Escape') closeLoginDialog();
      if (e.key !== 'Enter' || e.isComposing) return;
      if (e.target.id === 'dlg-code') submitLogin();
      else if (e.target.id === 'dlg-mobile') onSendSms();
    });
    // 点击遮罩关闭
    $('#login-modal').addEventListener('click', (e) => { if (e.target.id === 'login-modal') closeLoginDialog(); });
  }

  /* ==================== 启动 ==================== */
  document.addEventListener('DOMContentLoaded', init);
})();
