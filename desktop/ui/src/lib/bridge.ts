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

export interface Transfer {
  id: string;
  name: string;
  from: DeviceId;
  to: DeviceId;
  progress: number; // 0..1
  done: boolean;
}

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

export interface BridgeEvents {
  devices: Device[];
  routes: Route[];
  stats: MeshStats;
  activity: ActivityItem;
  notification: PhoneNotification;
  transfer: Transfer;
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
  sendFiles(to: DeviceId, files: { name: string; size: number }[]): Promise<Transfer>;
  setToggle(id: ToggleId, on: boolean): Promise<void>;
  dismissInsight(id: string): Promise<void>;
  replyToNotification(id: string, text: string): Promise<void>;
  askNex(prompt: string): Promise<string>;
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
