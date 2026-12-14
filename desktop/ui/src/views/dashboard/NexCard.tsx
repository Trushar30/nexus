import { motion } from 'motion/react';
import { useEffect, useState } from 'react';
import { NexPixel } from '../../components/nex/NexPixel';
import { NEX_STATES, type NexState } from '../../components/nex/faces';
import { Card } from '../../components/ui/Card';
import { Chip } from '../../components/ui/Chip';
import { askNex } from '../../lib/actions';
import { spring } from '../../lib/motion';
import { nexStore } from '../../lib/ui';
import styles from './NexCard.module.css';

const LABEL: Record<NexState, string> = {
  idle: 'Active',
  listening: 'Listening',
  thinking: 'Thinking',
  happy: 'Done',
  alert: 'Needs you',
  sleep: 'Resting',
};

/** Simulated mic level while listening (the Tauri build feeds the real one). */
function useMicLevel(on: boolean) {
  const [level, setLevel] = useState(0);
  useEffect(() => {
    if (!on) return;
    let t = 0;
    const id = setInterval(() => {
      t += 1;
      setLevel(Math.min(1, Math.abs(Math.sin(t * 0.35)) * 0.7 + Math.random() * 0.35));
    }, 70);
    return () => {
      clearInterval(id);
      setLevel(0);
    };
  }, [on]);
  return level;
}

export function NexCard() {
  const state = nexStore.use((s) => s);
  const level = useMicLevel(state === 'listening');

  const cycle = () => {
    const i = NEX_STATES.indexOf(state);
    nexStore.set(NEX_STATES[(i + 1) % NEX_STATES.length] ?? 'idle');
  };

  const talk = () => {
    nexStore.set('listening');
    setTimeout(() => void askNex('How is the TV doing?'), 2600);
  };

  return (
    <Card index={3} className={styles.card}>
      <NexPixel state={state} size={132} amplitude={level} onClick={cycle} label={`Nex is ${state}. Click to cycle states.`} />
      <motion.div key={state} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} transition={spring.snappy}>
        <Chip tone="orange">Nex · {LABEL[state]}</Chip>
      </motion.div>
      <motion.button
        className={styles.talk}
        onClick={talk}
        disabled={state === 'listening' || state === 'thinking'}
        whileHover={{ scale: 1.02 }}
        whileTap={{ scale: 0.95 }}
        transition={spring.snappy}
      >
        {state === 'listening' ? 'Listening…' : 'Talk to Nex'}
      </motion.button>
    </Card>
  );
}
