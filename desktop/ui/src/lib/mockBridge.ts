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
  PeerInfo,
  Route,
  Toggles,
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

function seedPeers(): PeerInfo[] {
  return [
    { id: 'b7e4c1d09a3f5e21', name: 'HP Laptop', slot: 'hp', paired: true, connected: true, addrs: ['192.168.1.20:47000'], latencyMs: 6 },
    { id: 'a91f03c6d2e84b57', name: 'Phone', slot: 'phone', paired: true, connected: true, addrs: ['192.168.1.31:47000'], latencyMs: 4 },
    { id: 'c4d2e8f1a6b39071', name: 'Android TV', slot: 'tv', paired: false, connected: false, addrs: ['192.168.1.40:47000'], latencyMs: null },
  ];
}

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
  let peers = seedPeers();
  let toggles: Toggles = { extend: true, control: true, airmouse: true, clipboard: true, share: false, dnd: false };
  const transfers = new Map<string, Transfer>();

  function putTransfer(t: Transfer) {
    transfers.set(t.id, t);
    emit('transfer', { ...t });
  }

  /** Simulated byte flow for a transfer that has been accepted. */
  function flow(id: string, onDone: (t: Transfer) => void) {
    const tick = setInterval(() => {
      const t = transfers.get(id);
      if (!t || t.done || t.state !== 'active') return clearInterval(tick);
      const bytes = Math.min(t.total, t.bytes + Math.round(t.total * (0.06 + Math.random() * 0.08)));
      const done = bytes >= t.total;
      putTransfer({ ...t, bytes, progress: t.total ? bytes / t.total : 1, done, state: done ? 'done' : 'active' });
      if (done) {
        clearInterval(tick);
        onDone(transfers.get(id) ?? t);
      }
    }, 140);
  }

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
    if (toggles.dnd) return;
    emit('notification', { id: uid(), app: 'WhatsApp', from: 'Mom', text: 'Dinner at 9?' });
  }, 45000);

  // One incoming file offer, so the accept/decline UI can be tried in the browser.
  setTimeout(() => {
    putTransfer({
      id: uid(),
      name: 'photo.jpg',
      from: 'phone',
      to: 'mac',
      progress: 0,
      done: false,
      direction: 'in',
      state: 'offered',
      bytes: 0,
      total: 3_400_000,
      peerName: 'Phone',
    });
  }, 25000);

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
      const target = devices.find((d) => d.id === to)?.short ?? to;
      return files.map((f) => {
        const t: Transfer = {
          id: uid(),
          name: f.name,
          from: 'mac',
          to,
          progress: 0,
          done: false,
          direction: 'out',
          state: 'waiting',
          bytes: 0,
          total: f.size,
          peerName: target,
        };
        transfers.set(t.id, t);
        // The peer accepts after a beat.
        setTimeout(() => {
          putTransfer({ ...t, state: 'active' });
          flow(t.id, (done) => pushActivity({ kind: 'file', text: `File sent · ${done.name} → ${target}` }));
        }, 700);
        return { ...t };
      });
    },

    pickFiles: async () => null,
    statPaths: async () => [],

    async acceptFile(id) {
      const t = transfers.get(id);
      if (!t) return;
      putTransfer({ ...t, state: 'active' });
      flow(id, (done) => pushActivity({ kind: 'file', text: `File saved · ${done.name} ← ${done.peerName}` }));
    },

    async declineFile(id) {
      const t = transfers.get(id);
      if (t) putTransfer({ ...t, state: 'failed', done: true, error: 'declined' });
    },

    async cancelTransfer(id) {
      const t = transfers.get(id);
      if (t) putTransfer({ ...t, state: 'failed', done: true, error: 'cancelled' });
    },

    getTransfers: async () => [...transfers.values()],
    getToggles: async () => toggles,

    async setToggle(id, on) {
      await wait(60);
      toggles = { ...toggles, [id]: on };
      emit('toggles', toggles);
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

    thisDevice: async () => ({
      id: 'f3a8c2e19b7d4056',
      name: 'MacBook Air',
      slot: 'mac',
      fingerprint: 'f3a8c2e19b7d40561c2e8a9b3f7d0e4a5b6c7d8e9f0a1b2c3d4e5f60718293a',
      addr: '192.168.1.12:47000',
    }),
    listPeers: async () => peers,

    async armPairing() {
      const code = String(Math.floor(Math.random() * 1_000_000)).padStart(6, '0');
      emit('pairing', { state: 'armed', code });
      return code;
    },

    async pairWith(peer, code) {
      await wait(900);
      const p = peers.find((x) => x.id === peer || x.slot === peer);
      if (!p) throw new Error(`unknown device ${peer}`);
      // Mock rule: 000000 is the "wrong code" so the failure state can be seen.
      if (code === '000000') {
        emit('pairing', { state: 'failed', id: p.id, reason: 'confirmation failed' });
        throw new Error('pairing failed: confirmation failed');
      }
      peers = peers.map((x) => (x.id === p.id ? { ...x, paired: true, connected: true, latencyMs: 5 } : x));
      if (p.slot) setStatus(p.slot, 'live');
      emit('pairing', { state: 'paired', id: p.id, name: p.name });
      pushActivity({ kind: 'notify', text: `Paired · ${p.name}` });
      return peers.find((x) => x.id === p.id) ?? p;
    },

    async unpair(peer) {
      const p = peers.find((x) => x.id === peer || x.slot === peer);
      if (!p) return false;
      peers = peers.map((x) => (x.id === p.id ? { ...x, paired: false, connected: false, latencyMs: null } : x));
      if (p.slot) setStatus(p.slot, 'ready');
      pushActivity({ kind: 'notify', text: `Unpaired · ${p.name}` });
      return true;
    },

    async connectAddr(addr) {
      await wait(400);
      if (!/^[\d.]+:\d+$/.test(addr)) throw new Error(`not an ip:port address: ${addr}`);
      const id = uid() + uid();
      peers = [...peers, { id, name: addr, slot: null, paired: false, connected: true, addrs: [addr], latencyMs: null }];
      emit('devices', devices);
      return id;
    },

    listen(event, cb) {
      const set = listeners.get(event) ?? new Set();
      set.add(cb as Listener<EventName>);
      listeners.set(event, set);
      return () => set.delete(cb as Listener<EventName>);
    },
  };
}
