import { AnimatePresence, motion } from 'motion/react';
import { Icon, type IconName } from '../../components/ui/Icon';
import type { Device } from '../../lib/bridge';
import { spring } from '../../lib/motion';
import styles from './QuickPanel.module.css';

const ICON: Record<Device['kind'], IconName> = { laptop: 'laptop', phone: 'phone', tv: 'tv' };

function statusOf(d: Device): { text: string; tone: string } {
  if (d.role === 'master') return { text: 'Master', tone: 'orange' };
  if (d.status === 'live' || d.status === 'streaming') return { text: 'Live', tone: 'lime' };
  if (d.status === 'offline') return { text: 'Offline', tone: 'muted' };
  return { text: 'Ready', tone: 'muted' };
}

interface Props {
  device: Device;
  open: boolean;
  onToggle: () => void;
  onAction: (label: string) => void;
}

export function DeviceRow({ device, open, onToggle, onAction }: Props) {
  const s = statusOf(device);
  const metric = device.kind === 'phone' && device.battery !== null ? `${device.battery}%` : device.kind === 'tv' ? '' : `${device.latencyMs}ms`;
  const actions = device.kind === 'tv' ? ['Extend here', 'Air mouse'] : device.kind === 'phone' ? ['Send file', 'Find'] : ['Control', 'Send file'];
  return (
    <motion.div layout className={styles.device} data-open={open} transition={spring.snappy}>
      <motion.button layout="position" className={styles.deviceHead} onClick={onToggle} aria-expanded={open}>
        <Icon name={ICON[device.kind]} size={17} />
        <span className={styles.deviceName}>{device.name}</span>
        <span className={styles.status} data-tone={s.tone}>
          <i />
          {s.text}
        </span>
        <span className={styles.metric}>{metric}</span>
        <motion.span className={styles.chev} animate={{ rotate: open ? 90 : 0 }} transition={spring.snappy}>
          <Icon name="chevronRight" size={15} />
        </motion.span>
      </motion.button>
      <AnimatePresence initial={false}>
        {open && (
          <motion.div
            className={styles.deviceActions}
            initial={{ opacity: 0, y: -6 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4, transition: { duration: 0.12 } }}
            transition={spring.snappy}
          >
            {actions.map((a) => (
              <motion.button key={a} whileTap={{ scale: 0.94 }} onClick={() => onAction(`${a} · ${device.short}`)}>
                {a}
              </motion.button>
            ))}
          </motion.div>
        )}
      </AnimatePresence>
    </motion.div>
  );
}
