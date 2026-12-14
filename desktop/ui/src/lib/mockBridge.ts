import type {
  ActionId,
  ActivityItem,
  BridgeEvents,
  Device,
  DeviceId,
  EventName,
  Insight,
  MeshStats,
  NexusBridge,
  Route,
  Transfer,
} from './bridge';

type Listener<E extends EventName> = (payload: BridgeEvents[E]) => void;

const MIN = 60_000;
const uid = () => Math.random().toString(36).slice(2, 9);
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const jitter = (base: number, spread: number) => Math.max(1, Math.round(base + (Math.random() - 0.5) * spread));

function seedDevices(): Device[] {
  return [
    { id: 'mac', name: 'MacBook Air', short: 'Mac', kind: 'laptop', os: 'macos', status: 'live', latencyMs: 3, battery: 92 },
    { id: 'hp', name: 'HP Laptop', short: 'HP', kind: 'laptop', os: 'windows', status: 'idle', latencyMs: 6, battery: 71 },
    { id: 'phone', name: 'Phone', short: 'Phone', kind: 'phone', os: 'android', status: 'live', role: 'master', latencyMs: 4, battery: 84 },
    { id: 'tv', name: 'Android TV', short: 'TV', kind: 'tv', os: 'androidtv', status: 'streaming', latencyMs: 5, battery: null },
  ];
}

function seedActivity(now: number): ActivityItem[] {
  return [
    { id: uid(), kind: 'clipboard', text: 'Clipboard · Phone → Mac', at: now - 9 * MIN },
    { id: uid(), kind: 'file', text: 'File sent · report.pdf → HP', at: now - 12 * MIN },
    { id: uid(), kind: 'input', text: 'Air mouse · TV', at: now - 28 * MIN },
  ];
}

const ambient: Omit<ActivityItem, 'id' | 'at'>[] = [
  { kind: 'clipboard', text: 'Clipboard · Mac → Phone' },
  { kind: 'notify', text: 'Notification · Mom → Mac' },
  { kind: 'screen', text: 'Screen mirrored · Phone → TV' },
  { kind: 'clipboard', text: 'Clipboard · HP → Mac' },
  { kind: 'input', text: 'Keyboard shared · Mac → HP' },
];

const actionText: Record<ActionId, string> = {
  'extend-mac-tv': 'Extending Mac to Android TV',
  'extend-hp-tv': 'Extending HP to Android TV',
  'send-file-phone': 'Pick a file to send to Phone',
  'control-hp': 'Keyboard and mouse now drive the HP',
  'air-mouse': 'Air mouse on. Tilt your phone to point',
  'clipboard-history': 'Clipboard history synced from 4 devices',
  'find-phone': 'Phone is ringing',
};

/** In-memory stand-in for the Rust core. Emits plausible live events on timers. */
export function createMockBridge(): NexusBridge {
  const listeners = new Map<EventName, Set<Listener<EventName>>>();
  let devices = seedDevices();
  let routes: Route[] = [
    { id: 'r-mac-tv', from: 'mac', to: 'tv', kind: 'extend', fps: 60, active: true },
    { id: 'r-phone-tv', from: 'phone', to: 'tv', kind: 'cast', active: true },
    { id: 'r-mac-hp', from: 'mac', to: 'hp', kind: 'control', active: false },
    { id: 'r-hp-tv', from: 'hp', to: 'tv', kind: 'extend', active: false },
  ];
  let insights: Insight[] = [
    { id: 'i1', title: 'HP is idle. Extend it to the TV?', actionLabel: 'Extend', action: 'extend-hp-tv' },
    { id: 'i2', title: 'Phone is at 84%. Use it as the air mouse tonight?', actionLabel: 'Turn on', action: 'air-mouse' },
  ];
  const activity = seedActivity(Date.now());
  const history = Array.from({ length: 14 }, () => jitter(4, 4));
  let stats: MeshStats = { latencyMs: 3, latencyHistory: history, fps: 60 };

  function emit<E extends EventName>(event: E, payload: BridgeEvents[E]) {
    listeners.get(event)?.forEach((cb) => (cb as Listener<E>)(payload));
  }

  function pushActivity(item: Omit<ActivityItem, 'id' | 'at'>) {
    const full = { ...item, id: uid(), at: Date.now() };
    activity.unshift(full);
    emit('activity', full);
  }

  function setRoute(id: string, active: boolean) {
    routes = routes.map((r) => (r.id === id ? { ...r, active, fps: active ? 60 : r.fps } : r));
    emit('routes', routes);
  }

  function setStatus(id: DeviceId, status: Device['status']) {
    devices = devices.map((d) => (d.id === id ? { ...d, status } : d));
    emit('devices', devices);
  }

  // Live telemetry.
  setInterval(() => {
    const latencyMs = jitter(4, 3);
    stats = {
      latencyMs,
      latencyHistory: [...stats.latencyHistory.slice(1), latencyMs],
      fps: Math.random() > 0.7 ? jitter(58, 2) : 60,
    };
    devices = devices.map((d) => ({ ...d, latencyMs: jitter(d.latencyMs, 2) }));
    emit('stats', stats);
    emit('devices', devices);
  }, 2000);

  setInterval(() => {
    const pick = ambient[Math.floor(Math.random() * ambient.length)];
    if (pick) pushActivity(pick);
  }, 15000);

  setInterval(() => {
    emit('notification', { id: uid(), app: 'WhatsApp', from: 'Mom', text: 'Dinner at 9?' });
  }, 45000);

  return {
    runtime: 'mock',
    getProfile: async () => ({ name: 'Rush', thisDevice: 'mac' }),
    getDevices: async () => devices,
    getRoutes: async () => routes,
    getStats: async () => stats,
    getActivity: async () => activity.slice(0, 6),
    getInsights: async () => insights,

    async runAction(action) {
      await wait(220);
      if (action === 'extend-hp-tv') {
        setRoute('r-hp-tv', true);
        setStatus('hp', 'live');
        pushActivity({ kind: 'screen', text: 'Extended · HP → TV' });
      } else if (action === 'extend-mac-tv') {
        setRoute('r-mac-tv', true);
        pushActivity({ kind: 'screen', text: 'Extended · Mac → TV' });
      } else if (action === 'control-hp') {
        setRoute('r-mac-hp', true);
        setStatus('hp', 'live');
        pushActivity({ kind: 'input', text: 'Keyboard shared · Mac → HP' });
      } else if (action === 'air-mouse') {
        pushActivity({ kind: 'input', text: 'Air mouse · Phone → TV' });
      } else if (action === 'find-phone') {
        pushActivity({ kind: 'notify', text: 'Find my phone · ringing' });
      }
      return actionText[action];
    },

    async stopRoute(routeId) {
      await wait(120);
      setRoute(routeId, false);
    },

    async sendFiles(to, files) {
      const name = files.length === 1 ? (files[0]?.name ?? 'file') : `${files.length} files`;
      const t: Transfer = { id: uid(), name, from: 'mac', to, progress: 0, done: false };
      const tick = setInterval(() => {
        t.progress = Math.min(1, t.progress + 0.06 + Math.random() * 0.08);
        t.done = t.progress >= 1;
        emit('transfer', { ...t });
        if (t.done) {
          clearInterval(tick);
          const target = devices.find((d) => d.id === to)?.short ?? to;
          pushActivity({ kind: 'file', text: `File sent · ${name} → ${target}` });
        }
      }, 140);
      return { ...t };
    },

    async setToggle(id, on) {
      await wait(60);
      if (id === 'extend') setRoute('r-mac-tv', on);
      if (id === 'control') setRoute('r-mac-hp', on);
    },

    async dismissInsight(id) {
      insights = insights.filter((i) => i.id !== id);
    },

    async replyToNotification(_id, text) {
      await wait(200);
      pushActivity({ kind: 'notify', text: `Replied · “${text.slice(0, 24)}”` });
    },

    async askNex(prompt) {
      await wait(1400);
      const p = prompt.toLowerCase();
      if (p.includes('tv')) return 'The TV is streaming from your Mac at 60fps. Want the HP on it too?';
      if (p.includes('phone')) return 'Phone is at 84% and is the mesh master right now.';
      return 'All 4 devices are healthy. Mesh latency is under 5ms.';
    },

    listen(event, cb) {
      const set = listeners.get(event) ?? new Set();
      set.add(cb as Listener<EventName>);
      listeners.set(event, set);
      return () => set.delete(cb as Listener<EventName>);
    },
  };
}
