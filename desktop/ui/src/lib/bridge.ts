/**
 * The contract between the UI and the Nexus core.
 *
 * In the browser this is served by `mockBridge`; inside Tauri the same
 * interface is served by `tauriBridge`, which maps every method to a Rust
 * command via `invoke` and every event to `listen`.
 */

export type DeviceId = 'mac' | 'hp' | 'phone' | 'tv';
export type DeviceKind = 'laptop' | 'phone' | 'tv';
export type DeviceStatus = 'live' | 'idle' | 'streaming' | 'ready' | 'offline';

export interface Device {
  id: DeviceId;
  name: string;
  short: string;
  kind: DeviceKind;
  os: 'macos' | 'windows' | 'android' | 'androidtv';
  status: DeviceStatus;
  role?: 'master';
  latencyMs: number;
  battery: number | null;
}

export type RouteKind = 'extend' | 'cast' | 'control' | 'file';

export interface Route {
  id: string;
  from: DeviceId;
  to: DeviceId;
  kind: RouteKind;
  fps?: number;
  active: boolean;
}

export interface MeshStats {
  latencyMs: number;
  latencyHistory: number[];
  fps: number;
}

export type ActivityKind = 'clipboard' | 'file' | 'input' | 'screen' | 'notify';

export interface ActivityItem {
  id: string;
  kind: ActivityKind;
  text: string;
  at: number;
}

export interface Insight {
  id: string;
  title: string;
  actionLabel: string;
  action: ActionId;
}

export interface PhoneNotification {
  id: string;
  app: string;
  from: string;
  text: string;
}

/**
 * offered: incoming, waiting for this user to accept · waiting: outgoing, waiting for the
 * peer to accept · active: bytes flowing · paused: connection dropped, resumes on reconnect
 * · done: SHA-256 verified · failed: declined, cancelled or checksum mismatch.
 */
export type TransferState = 'offered' | 'waiting' | 'active' | 'paused' | 'done' | 'failed';

export interface Transfer {
  id: string;
  name: string;
  from: DeviceId;
  to: DeviceId;
  progress: number; // 0..1, from real byte counts
  done: boolean;
  direction: 'in' | 'out';
  state: TransferState;
  bytes: number;
  total: number;
  error?: string;
  /** Where an incoming file was saved (desktop). */
  path?: string;
  peerName: string;
}

export interface FileMeta {
  name: string;
  size: number;
  /** Absolute path (desktop picker / window drop). */
  path?: string;
}

/** A device the core knows about, for the pairing screen. */
export interface PeerInfo {
  id: string;
  name: string;
  slot: DeviceId | null;
  paired: boolean;
  connected: boolean;
  addrs: string[];
  latencyMs: number | null;
}

export interface ThisDevice {
  id: string;
  name: string;
  slot: DeviceId;
  fingerprint: string;
  addr: string | null;
}

export type PairingEvent =
  | { state: 'armed'; code: string }
  | { state: 'requested'; id: string; name: string }
  | { state: 'paired'; id: string; name: string }
  | { state: 'failed'; id: string; reason: string };

export type ToggleId = 'extend' | 'control' | 'airmouse' | 'clipboard' | 'share' | 'dnd';

export type ActionId =
  | 'extend-mac-tv'
  | 'extend-hp-tv'
  | 'send-file-phone'
  | 'control-hp'
  | 'air-mouse'
  | 'clipboard-history'
  | 'find-phone';

export interface Profile {
  name: string;
  thisDevice: DeviceId;
}

export type Toggles = Partial<Record<ToggleId, boolean>>;

export interface BridgeEvents {
  devices: Device[];
  routes: Route[];
  stats: MeshStats;
  activity: ActivityItem;
  notification: PhoneNotification;
  transfer: Transfer;
  pairing: PairingEvent;
  toggles: Toggles;
}

export type EventName = keyof BridgeEvents;
export type Unlisten = () => void;

export interface NexusBridge {
  readonly runtime: 'tauri' | 'mock';
  getProfile(): Promise<Profile>;
  getDevices(): Promise<Device[]>;
  getRoutes(): Promise<Route[]>;
  getStats(): Promise<MeshStats>;
  getActivity(): Promise<ActivityItem[]>;
  getInsights(): Promise<Insight[]>;
  runAction(action: ActionId): Promise<string>;
  stopRoute(routeId: string): Promise<void>;
  /** One transfer per file. Files need a `path` on the desktop. */
  sendFiles(to: DeviceId, files: FileMeta[]): Promise<Transfer[]>;
  /** Native file picker (desktop); null means "use a browser <input type=file>". */
  pickFiles(): Promise<FileMeta[] | null>;
  /** Metadata for paths dropped on a desktop window. */
  statPaths(paths: string[]): Promise<FileMeta[]>;
  acceptFile(id: string): Promise<void>;
  declineFile(id: string): Promise<void>;
  cancelTransfer(id: string): Promise<void>;
  getTransfers(): Promise<Transfer[]>;
  setToggle(id: ToggleId, on: boolean): Promise<void>;
  getToggles(): Promise<Toggles>;
  dismissInsight(id: string): Promise<void>;
  replyToNotification(id: string, text: string): Promise<void>;
  askNex(prompt: string): Promise<string>;
  // pairing
  thisDevice(): Promise<ThisDevice>;
  listPeers(): Promise<PeerInfo[]>;
  /** Arm a fresh 6-digit code on this device (valid 5 minutes, 3 attempts). */
  armPairing(): Promise<string>;
  pairWith(peer: string, code: string): Promise<PeerInfo>;
  unpair(peer: string): Promise<boolean>;
  connectAddr(addr: string): Promise<string>;
  listen<E extends EventName>(event: E, cb: (payload: BridgeEvents[E]) => void): Unlisten;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export const isTauri = typeof window !== 'undefined' && window.__TAURI_INTERNALS__ !== undefined;

let instance: Promise<NexusBridge> | null = null;

/** Resolve the bridge once. Tauri and mock implementations are split into their own chunks. */
export function getBridge(): Promise<NexusBridge> {
  instance ??= isTauri
    ? import('./tauriBridge').then((m) => m.createTauriBridge())
    : import('./mockBridge').then((m) => m.createMockBridge());
  return instance;
}
