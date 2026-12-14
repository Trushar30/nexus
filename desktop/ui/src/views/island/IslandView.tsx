import { motion } from 'motion/react';
import { useState } from 'react';
import type { MeshStats, NexusBridge, PhoneNotification } from '../../lib/bridge';
import { useBridgeEvent, useLive } from '../../lib/hooks';
import { spring } from '../../lib/motion';
import { Island } from './Island';
import { ISLAND_STATES, type IslandState } from './islandTypes';
import styles from './IslandView.module.css';

const loadStats = (b: NexusBridge) => b.getStats();
const NO_STATS: MeshStats = { latencyMs: 0, latencyHistory: [], fps: 60 };
const DEFAULT_NOTE: PhoneNotification = { id: 'n0', app: 'WhatsApp', from: 'Mom', text: 'Dinner at 9?' };

function MenuBar() {
  return (
    <div className={styles.menubar} aria-hidden>
      <span className={styles.menuLeft}>
        <b>Nexus</b>
        <span>File</span>
        <span>Edit</span>
        <span>View</span>
        <span>Window</span>
      </span>
      <span className={styles.menuRight}>
        <span>100%</span>
        <span>Mon 14 Dec</span>
        <span>9:41 PM</span>
      </span>
    </div>
  );
}

/** Simulated MacBook notch with a dev toolbar to drive each island state. */
export default function IslandView() {
  const [state, setState] = useState<IslandState>('idle');
  const [note, setNote] = useState(DEFAULT_NOTE);
  const stats = useLive('stats', loadStats, NO_STATS);

  // Real phone notifications from the bridge pop the island when it is free.
  useBridgeEvent('notification', (n) => {
    setNote(n);
    setState((s) => (s === 'idle' ? 'notification' : s));
  });

  const active = state === 'reply' ? 'notification' : state;

  return (
    <div className={styles.screen}>
      <div className={styles.wallpaper} aria-hidden />
      <MenuBar />
      <div className={styles.stage}>
        <Island state={state} onState={setState} notification={note} fps={stats.fps} devicesLive={4} />
      </div>

      <div className={styles.caption}>
        <h1>NEXUS ISLAND · macOS</h1>
        <p>Hover the island for quick actions. Use the toolbar to preview every state.</p>
      </div>

      <motion.nav
        className={styles.toolbar}
        aria-label="Island states"
        initial={{ y: 30, opacity: 0 }}
        animate={{ y: 0, opacity: 1 }}
        transition={{ ...spring.gentle, delay: 0.2 }}
      >
        <span className={styles.tag}>dev</span>
        {ISLAND_STATES.map((s) => (
          <button key={s.id} className={styles.tool} aria-pressed={active === s.id} onClick={() => setState(s.id)}>
            {active === s.id && <motion.span layoutId="island-tool" className={styles.toolBg} transition={spring.snappy} />}
            <span>{s.label}</span>
          </button>
        ))}
      </motion.nav>
    </div>
  );
}
