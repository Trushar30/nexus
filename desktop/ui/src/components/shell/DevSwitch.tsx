import { motion } from 'motion/react';
import { spring } from '../../lib/motion';
import { Link } from '../ui/Link';
import styles from './DevSwitch.module.css';

const VIEWS = [
  { to: '/', label: 'Dashboard' },
  { to: '/island', label: 'Island' },
  { to: '/panel', label: 'Panel' },
  { to: '/nex', label: 'Nex' },
];

/** Browser-only harness to hop between the three surfaces Tauri will host as separate windows. */
export function DevSwitch({ path }: { path: string }) {
  return (
    <nav className={styles.switch} aria-label="Preview surfaces">
      <span className={styles.tag}>mock ▸</span>
      <span className={styles.links}>
      {VIEWS.map((v) => {
        const active = v.to === '/' ? path === '/' : path.startsWith(v.to);
        return (
          <Link key={v.to} to={v.to} className={styles.item}>
            {active && <motion.span layoutId="devswitch" className={styles.active} transition={spring.snappy} />}
            <span>{v.label}</span>
          </Link>
        );
      })}
      </span>
    </nav>
  );
}
