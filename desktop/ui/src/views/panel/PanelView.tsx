import { AnimatePresence, motion } from 'motion/react';
import { useEffect, useState } from 'react';
import { NexPixel } from '../../components/nex/NexPixel';
import { Icon } from '../../components/ui/Icon';
import { isTauri, type Device, type NexusBridge } from '../../lib/bridge';
import { hideWindow, useTransparentWindow } from '../../lib/desktop';
import { useLive } from '../../lib/hooks';
import { nexStore } from '../../lib/ui';
import { QuickPanel } from './QuickPanel';
import styles from './PanelView.module.css';

const loadDevices = (b: NexusBridge) => b.getDevices();

/** Simulated Windows 11 desktop: taskbar with the Nexus tray icon and its flyout. */
export default function PanelView() {
  const [open, setOpen] = useState(true);
  const devices = useLive<'devices'>('devices', loadDevices, [] as Device[]);
  const nex = nexStore.use((s) => s);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  useTransparentWindow(isTauri);

  // Desktop app: the panel window is the flyout; closing hides the window.
  if (isTauri) {
    const mac = navigator.userAgent.includes('Mac');
    return (
      <div className={styles.bare} data-edge={mac ? 'top' : 'bottom'}>
        <QuickPanel devices={devices} onClose={() => hideWindow('panel')} />
      </div>
    );
  }

  return (
    <div className={styles.screen}>
      <div className={styles.wallpaper} aria-hidden>
        <span className={styles.bloom} />
        <span className={styles.bloom2} />
      </div>
      <div className={styles.caption}>
        <h1>NEXUS QUICK PANEL · Windows 11</h1>
        <p>Click the Nexus icon in the tray to open or close.</p>
      </div>

      <AnimatePresence>{open && <QuickPanel devices={devices} onClose={() => setOpen(false)} />}</AnimatePresence>

      <footer className={styles.taskbar}>
        <span className={styles.apps} aria-hidden>
          {Array.from({ length: 7 }, (_, i) => (
            <i key={i} data-i={i} />
          ))}
        </span>
        <span className={styles.tray}>
          <Icon name="chevronRight" size={14} style={{ rotate: '-90deg' }} />
          <motion.button
            className={styles.trayIcon}
            data-open={open}
            onClick={() => setOpen((o) => !o)}
            whileTap={{ scale: 0.86 }}
            aria-label="Nexus"
            title="NEXUS"
          >
            <NexPixel size={16} state={nex} />
          </motion.button>
          <span className={styles.clock}>
            <span>9:41 PM</span>
            <span>14-12-2026</span>
          </span>
        </span>
      </footer>
    </div>
  );
}
