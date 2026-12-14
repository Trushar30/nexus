import { LayoutGroup, motion } from 'motion/react';
import { useEffect, useState, type FormEvent } from 'react';
import { NexPixel } from '../../components/nex/NexPixel';
import { Icon, type IconName } from '../../components/ui/Icon';
import { askNex } from '../../lib/actions';
import { getBridge, type Device, type ToggleId } from '../../lib/bridge';
import { useBridgeEvent } from '../../lib/hooks';
import { spring } from '../../lib/motion';
import { nexStore, toast } from '../../lib/ui';
import { DeviceRow } from './DeviceRow';
import { Tile } from './Tile';
import styles from './QuickPanel.module.css';

const TILES: { id: ToggleId; label: string; icon: IconName; accent: string; ink: string }[] = [
  { id: 'extend', label: 'Extend to TV', icon: 'extend', accent: 'var(--orange)', ink: 'var(--orange-ink)' },
  { id: 'control', label: 'Control Mac', icon: 'control', accent: 'var(--blue)', ink: '#fff' },
  { id: 'airmouse', label: 'Air Mouse', icon: 'cursor', accent: 'var(--orange)', ink: 'var(--orange-ink)' },
  { id: 'clipboard', label: 'Clipboard sync', icon: 'clipboard', accent: 'var(--lime)', ink: 'var(--lime-ink)' },
  { id: 'share', label: 'Share screen', icon: 'share', accent: 'var(--lime)', ink: 'var(--lime-ink)' },
  { id: 'dnd', label: 'Do Not Disturb', icon: 'moon', accent: '#e9e9ee', ink: '#111' },
];

const RECENT = [
  { id: 'r1', kind: 'Notification', detail: 'Mom: Dinner at 9?', icon: 'bell' as const, thumb: 'avatar' },
  { id: 'r2', kind: 'File', detail: 'photo.jpg', icon: 'file' as const, thumb: 'photo' },
];

const stagger = {
  hidden: {},
  show: { transition: { staggerChildren: 0.035, delayChildren: 0.08 } },
};
const item = {
  hidden: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: spring.snappy },
};

export function QuickPanel({ devices, onClose }: { devices: Device[]; onClose: () => void }) {
  const [toggles, setToggles] = useState<Record<ToggleId, boolean>>({
    extend: true,
    control: true,
    airmouse: true,
    clipboard: false,
    share: false,
    dnd: false,
  });
  // Real states (DND is synced across devices, so it can change from elsewhere).
  useEffect(() => {
    void getBridge()
      .then((b) => b.getToggles())
      .then((t) => setToggles((cur) => ({ ...cur, ...t })));
  }, []);
  useBridgeEvent('toggles', (t) => setToggles((cur) => ({ ...cur, ...t })));
  const [openRow, setOpenRow] = useState<string | null>(null);
  const [ask, setAsk] = useState('');
  const nex = nexStore.use((s) => s);
  const live = devices.filter((d) => d.status !== 'offline').length;

  const flip = (id: ToggleId) => {
    const on = !toggles[id];
    setToggles((t) => ({ ...t, [id]: on }));
    void getBridge().then((b) => b.setToggle(id, on));
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    void askNex(ask);
    setAsk('');
  };

  const listen = () => {
    nexStore.set('listening');
    setTimeout(() => void askNex('What is on the TV?'), 2200);
  };

  return (
    <motion.aside
      className={styles.panel}
      aria-label="Nexus quick panel"
      initial={{ opacity: 0, y: 48, scale: 0.97 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 32, scale: 0.98, transition: { duration: 0.16 } }}
      transition={{ type: 'spring', stiffness: 380, damping: 32 }}
    >
      <motion.div variants={stagger} initial="hidden" animate="show" className={styles.inner}>
        <motion.header variants={item} className={styles.head}>
          <NexPixel size={28} state={nex} />
          <span className={styles.brand}>NEXUS</span>
          <span className={styles.livePill}>
            <i />
            {live} live
          </span>
          <motion.button className={styles.close} onClick={onClose} whileTap={{ scale: 0.88 }} aria-label="Close panel">
            <Icon name="x" size={14} />
          </motion.button>
        </motion.header>

        <motion.div variants={item} className={styles.tiles}>
          {TILES.map((t) => (
            <Tile key={t.id} {...t} on={toggles[t.id]} onToggle={() => flip(t.id)} />
          ))}
        </motion.div>

        <motion.section variants={item} className={styles.section}>
          <h3 className={styles.sectionTitle}>Devices</h3>
          <LayoutGroup>
            <div className={styles.devices}>
              {devices
                .filter((d) => d.id !== 'hp')
                .map((d) => (
                  <DeviceRow
                    key={d.id}
                    device={d}
                    open={openRow === d.id}
                    onToggle={() => setOpenRow((o) => (o === d.id ? null : d.id))}
                    onAction={(label) => toast({ title: label, tone: 'success' })}
                  />
                ))}
            </div>
          </LayoutGroup>
        </motion.section>

        <motion.section variants={item} className={styles.section}>
          <h3 className={styles.sectionTitle}>Recent</h3>
          <div className={styles.recent}>
            {RECENT.map((r) => (
              <motion.button key={r.id} className={styles.recentItem} whileHover={{ x: 2 }} whileTap={{ scale: 0.98 }}>
                <Icon name={r.icon} size={16} />
                <span className={styles.recentText}>
                  <b>{r.kind}</b>
                  <span>{r.detail}</span>
                </span>
                <span className={styles.thumb} data-kind={r.thumb}>
                  {r.thumb === 'avatar' ? 'M' : ''}
                </span>
              </motion.button>
            ))}
          </div>
        </motion.section>

        <motion.form variants={item} className={styles.ask} onSubmit={submit}>
          <input value={ask} onChange={(e) => setAsk(e.target.value)} placeholder="Ask Nex…" aria-label="Ask Nex" />
          <motion.button type="button" onClick={listen} whileTap={{ scale: 0.85 }} aria-label="Talk to Nex" data-on={nex === 'listening'}>
            <Icon name="mic" size={16} />
          </motion.button>
        </motion.form>
      </motion.div>
    </motion.aside>
  );
}
