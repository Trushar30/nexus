import { AnimatePresence, motion } from 'motion/react';
import { Card } from '../../components/ui/Card';
import type { ActivityItem } from '../../lib/bridge';
import { spring } from '../../lib/motion';
import { clock } from './greeting';
import styles from './ActivityCard.module.css';

/** Timeline of mesh events; new ones slide in from the top. */
export function ActivityCard({ items }: { items: ActivityItem[] }) {
  return (
    <Card index={5} className={styles.card}>
      <h2 className={styles.title}>Activity</h2>
      <ol className={styles.list}>
        <AnimatePresence initial={false}>
          {items.slice(0, 5).map((item, i) => (
            <motion.li
              key={item.id}
              layout
              className={styles.item}
              data-first={i === 0}
              initial={{ opacity: 0, y: -18, scale: 0.97 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, transition: { duration: 0.15 } }}
              transition={spring.snappy}
            >
              <span className={styles.dot} />
              <span className={styles.text}>{item.text}</span>
              <time className={styles.time}>{clock(item.at)}</time>
            </motion.li>
          ))}
        </AnimatePresence>
      </ol>
    </Card>
  );
}
