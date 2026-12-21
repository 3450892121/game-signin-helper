// 主窗口使用 Tauri v2 的全局 API。Rust 端仍需独立校验调用方、通道与参数。
(() => {
  'use strict';

  if (!(window.__TAURI__ && window.__TAURI__.core &&
        typeof window.__TAURI__.core.invoke === 'function')) return;

  const INVOKE_CHANNELS = new Set([
    'settings:load', 'settings:save', 'games:list',
    'accounts:list', 'accounts:remove', 'accounts:setEnabled', 'accounts:setTime',
    'login:sendSms', 'login:sms', 'login:webOpen', 'login:webCancel', 'login:paste',
    'run:account', 'run:game', 'run:all',
    'logs:recent', 'results:today', 'results:history', 'calendar:month',
    'notify:test', 'qqbot:bind:start', 'qqbot:status', 'qqbot:bind:cancel',
    'system:autostart:get', 'system:autostart:set', 'system:task:status', 'system:task:sync',
    'scheduler:info', 'app:info', 'app:quit',
  ]);
  const EVENT_CHANNELS = new Set([
    'event:log', 'event:progress', 'event:webLogin', 'event:accounts', 'event:visibility',
  ]);

  window.app = Object.freeze({
    invoke(channel, payload) {
      if (!INVOKE_CHANNELS.has(channel)) {
        return Promise.resolve({ ok: false, error: '不支持的操作' });
      }
      return window.__TAURI__.core.invoke('dispatch', {
        channel, payload: payload === undefined ? null : payload,
      });
    },

    on(eventName, handler) {
      if (!EVENT_CHANNELS.has(eventName)) throw new Error('不支持的事件');
      if (typeof handler !== 'function') throw new TypeError('事件回调必须是函数');

      // listen 异步返回解绑函数。调用方可以立即取消，等待期间不再转发事件。
      let cancelled = false;
      const ready = window.__TAURI__.event.listen(eventName, (ev) => {
        if (!cancelled) handler(ev && ev.payload);
      }).catch(() => {
        console.warn('未能订阅应用事件', eventName);
      });
      return async () => {
        if (cancelled) return;
        cancelled = true;
        const unlisten = await ready;
        if (unlisten) await unlisten();
      };
    },
  });
})();
