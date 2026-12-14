import { motion } from 'motion/react';
import { Icon } from '../../components/ui/Icon';
import { spring } from '../../lib/motion';
import { paletteStore } from '../../lib/ui';
import styles from './TopBar.module.css';

export const TABS = ['Overview', 'Mesh', 'Screens', 'Files', 'Nex'] as const;
export type Tab = (typeof TABS)[number];

interface TopBarProps {
  tab: Tab;
  onTab: (t: Tab) => void;
  name: string;
  live: number;
}

export function TopBar({ tab, onTab, name, live }: TopBarProps) {
  return (
    <header className={styles.bar}>
      <div className={styles.brand}>
        <span className={styles.logo}>NEXUS</span>
        <span className={styles.status}>
          <span className={styles.liveDot} />
          Mesh live · {live} devices
        </span>
      </div>

      <nav className={styles.nav} aria-label="Sections">
        {TABS.map((t) => (
          <button
            key={t}
            className={styles.tab}
            aria-current={tab === t ? 'page' : undefined}
            onClick={() => onTab(t)}
          >
            {tab === t && <motion.span layoutId="nav-pill" className={styles.pill} transition={spring.snappy} />}
            <span className={styles.tabLabel}>{t}</span>
          </button>
        ))}
      </nav>

      <div className={styles.right}>
        <motion.button
          className={styles.search}
          onClick={() => paletteStore.set(true)}
          whileTap={{ scale: 0.97 }}
          aria-label="Search actions (Command K)"
        >
          <Icon name="search" size={15} />
          <span>Search</span>
          <kbd>⌘K</kbd>
        </motion.button>
        <motion.button className={styles.bell} whileHover={{ rotate: [0, -14, 10, -6, 0] }} whileTap={{ scale: 0.9 }} aria-label="Notifications">
          <Icon name="bell" size={16} />
          <span className={styles.badge} />
        </motion.button>
        <motion.button className={styles.me} whileTap={{ scale: 0.96 }}>
          <span className={styles.avatar}>{name.slice(0, 1)}</span>
          {name}
        </motion.button>
      </div>
    </header>
  );
}
