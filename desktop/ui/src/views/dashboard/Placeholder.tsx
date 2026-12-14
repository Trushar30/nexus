import { motion } from 'motion/react';
import { NexPixel } from '../../components/nex/NexPixel';
import { spring } from '../../lib/motion';
import styles from './Dashboard.module.css';

export function Placeholder({ tab }: { tab: string }) {
  return (
    <motion.div
      className={styles.placeholder}
      initial={{ opacity: 0, y: 12 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: -8 }}
      transition={spring.gentle}
    >
      <NexPixel state="sleep" size={72} />
      <h2>{tab}</h2>
      <p>This section arrives in phase 2. Overview has everything live for now.</p>
    </motion.div>
  );
}
