import { AnimatePresence } from 'motion/react';
import { useEffect, useState } from 'react';
import type { ActivityItem, Device, MeshStats, NexusBridge, Profile, Route } from '../../lib/bridge';
import { getBridge } from '../../lib/bridge';
import { useBridgeEvent, useLive } from '../../lib/hooks';
import { ActivityCard } from './ActivityCard';
import { DropOverlay } from './DropOverlay';
import { GaugeCard } from './GaugeCard';
import { Hero } from './Hero';
import { InsightCard } from './InsightCard';
import { MeshCard } from './MeshCard';
import { NexCard } from './NexCard';
import { Placeholder } from './Placeholder';
import PairingView from '../pairing/PairingView';
import { TopBar, type Tab } from './TopBar';
import styles from './Dashboard.module.css';

const loadDevices = (b: NexusBridge) => b.getDevices();
const loadRoutes = (b: NexusBridge) => b.getRoutes();
const loadStats = (b: NexusBridge) => b.getStats();
const NO_STATS: MeshStats = { latencyMs: 0, latencyHistory: Array<number>(14).fill(0), fps: 0 };

function useActivity() {
  const [items, setItems] = useState<ActivityItem[]>([]);
  useEffect(() => {
    let alive = true;
    void getBridge()
      .then((b) => b.getActivity())
      .then((a) => alive && setItems(a));
    return () => {
      alive = false;
    };
  }, []);
  useBridgeEvent('activity', (item) => setItems((prev) => [item, ...prev].slice(0, 8)));
  return items;
}

function useProfile() {
  const [p, setP] = useState<Profile>({ name: 'Rush', thisDevice: 'mac' });
  useEffect(() => {
    void getBridge()
      .then((b) => b.getProfile())
      .then(setP);
  }, []);
  return p;
}

export default function Dashboard() {
  const [tab, setTab] = useState<Tab>('Overview');
  const profile = useProfile();
  const devices = useLive<'devices'>('devices', loadDevices, [] as Device[]);
  const routes = useLive<'routes'>('routes', loadRoutes, [] as Route[]);
  const stats = useLive('stats', loadStats, NO_STATS);
  const activity = useActivity();
  const live = devices.filter((d) => d.status !== 'offline').length;

  return (
    <div className={styles.page}>
      <TopBar tab={tab} onTab={setTab} name={profile.name} live={live} />
      <Hero name={profile.name} live={live} latency={stats.latencyMs} history={stats.latencyHistory} />
      <AnimatePresence mode="wait">
        {tab === 'Overview' ? (
          <main key="overview" className={styles.bento}>
            <MeshCard devices={devices} routes={routes} />
            <InsightCard />
            <NexCard />
            <GaugeCard fps={stats.fps} />
            <ActivityCard items={activity} />
          </main>
        ) : tab === 'Mesh' ? (
          <PairingView key="mesh" />
        ) : (
          <Placeholder key={tab} tab={tab} />
        )}
      </AnimatePresence>
      <DropOverlay devices={devices} self={profile.thisDevice} />
    </div>
  );
}
