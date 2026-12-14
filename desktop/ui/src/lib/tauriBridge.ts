import type { BridgeEvents, EventName, NexusBridge } from './bridge';

/**
 * Tauri implementation. Requires `app.withGlobalTauri = true` in tauri.conf.json
 * (no @tauri-apps/api dependency needed in the web bundle). Each method maps to
 * a `#[tauri::command]` of the same snake_case name; events are emitted by the
 * core as `nexus://<event>`.
 */
interface TauriGlobal {
  core: { invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> };
  event: {
    listen<T>(event: string, cb: (e: { payload: T }) => void): Promise<() => void>;
  };
}

function tauri(): TauriGlobal {
  const t = (window as unknown as { __TAURI__?: TauriGlobal }).__TAURI__;
  if (!t) throw new Error('window.__TAURI__ missing: enable app.withGlobalTauri');
  return t;
}

const call = <T>(cmd: string, args?: Record<string, unknown>) => tauri().core.invoke<T>(cmd, args);

export function createTauriBridge(): NexusBridge {
  return {
    runtime: 'tauri',
    getProfile: () => call('get_profile'),
    getDevices: () => call('get_devices'),
    getRoutes: () => call('get_routes'),
    getStats: () => call('get_stats'),
    getActivity: () => call('get_activity'),
    getInsights: () => call('get_insights'),
    runAction: (action) => call('run_action', { action }),
    stopRoute: (routeId) => call('stop_route', { routeId }),
    sendFiles: (to, files) => call('send_files', { to, files }),
    setToggle: (id, on) => call('set_toggle', { id, on }),
    dismissInsight: (id) => call('dismiss_insight', { id }),
    replyToNotification: (id, text) => call('reply_to_notification', { id, text }),
    askNex: (prompt) => call('ask_nex', { prompt }),
    listen<E extends EventName>(event: E, cb: (payload: BridgeEvents[E]) => void) {
      let off: (() => void) | null = null;
      let cancelled = false;
      void tauri()
        .event.listen<BridgeEvents[E]>(`nexus://${event}`, (e) => cb(e.payload))
        .then((fn) => {
          if (cancelled) fn();
          else off = fn;
        });
      return () => {
        cancelled = true;
        off?.();
      };
    },
  };
}
