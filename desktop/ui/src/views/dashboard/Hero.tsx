import { motion } from 'motion/react';
import { useEffect, useState } from 'react';
import { DotMatrixNumber } from '../../components/dot/DotMatrixNumber';
import { Card } from '../../components/ui/Card';
import { spring } from '../../lib/motion';
import { greetingFor, shortDate } from './greeting';
import styles from './Hero.module.css';

function Sparkline({ values }: { values: number[] }) {
  const max = Math.max(8, ...values);
  return (
    <span className={styles.spark} aria-hidden>
      {values.map((v, i) => (
        <motion.span
          key={i}
          className={styles.bar}
          style={{ opacity: 0.35 + (0.65 * i) / values.length }}
          initial={false}
          animate={{ scaleY: Math.max(0.12, v / max) }}
          transition={spring.snappy}
        />
      ))}
    </span>
  );
}

function useNow(everyMs: number) {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const id = setInterval(() => setNow(new Date()), everyMs);
    return () => clearInterval(id);
  }, [everyMs]);
  return now;
}

interface HeroProps {
  name: string;
  live: number;
  latency: number;
  history: number[];
}

export function Hero({ name, live, latency, history }: HeroProps) {
  const now = useNow(60_000);
  return (
    <Card index={0} className={styles.hero}>
      <div className={styles.glow} aria-hidden />
      <div className={styles.grain} aria-hidden />

      <div className={styles.stat}>
        <DotMatrixNumber value={live} pad={2} dot={8} label={`${live} devices live`} />
        <span className={styles.caption}>Devices live</span>
      </div>

      <div className={styles.center}>
        <motion.h1
          className={styles.title}
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ ...spring.gentle, delay: 0.15 }}
        >
          {greetingFor(now)}, {name}
        </motion.h1>
        <motion.p
          className={styles.sub}
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          transition={{ delay: 0.35, duration: 0.4 }}
        >
          {shortDate(now)} · Nex synced {live} devices
        </motion.p>
      </div>

      <div className={`${styles.stat} ${styles.statRight}`}>
        <span className={styles.latency}>
          <DotMatrixNumber value={latency} pad={2} dot={8} label={`${latency} milliseconds`} />
          <span className={styles.unit}>ms</span>
        </span>
        <span className={styles.caption}>
          Mesh latency <Sparkline values={history} />
        </span>
      </div>
    </Card>
  );
}
