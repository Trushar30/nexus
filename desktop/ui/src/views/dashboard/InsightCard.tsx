import { AnimatePresence, motion } from 'motion/react';
import { useEffect, useState, type FormEvent } from 'react';
import { Card } from '../../components/ui/Card';
import { Icon } from '../../components/ui/Icon';
import { askNex, runCommand } from '../../lib/actions';
import { getBridge, type Insight } from '../../lib/bridge';
import { spring } from '../../lib/motion';
import styles from './InsightCard.module.css';

type Phase = { kind: 'insight'; insight: Insight } | { kind: 'done'; text: string } | { kind: 'empty' };

function useInsights() {
  const [queue, setQueue] = useState<Insight[] | null>(null);
  useEffect(() => {
    let alive = true;
    void getBridge()
      .then((b) => b.getInsights())
      .then((i) => alive && setQueue(i));
    return () => {
      alive = false;
    };
  }, []);
  return [queue, setQueue] as const;
}

/** "Nex noticed": one actionable insight at a time, with press and exit choreography. */
export function InsightCard() {
  const [queue, setQueue] = useInsights();
  const [done, setDone] = useState<string | null>(null);
  const [exitDir, setExitDir] = useState<1 | -1>(1);
  const [ask, setAsk] = useState('');

  const head = queue?.[0];
  const phase: Phase = done ? { kind: 'done', text: done } : head ? { kind: 'insight', insight: head } : { kind: 'empty' };

  const advance = async (i: Insight) => {
    setQueue((q) => q?.slice(1) ?? null);
    await (await getBridge()).dismissInsight(i.id);
  };

  const accept = (i: Insight) => {
    setExitDir(-1);
    setDone('On it. I’ll ping you when it’s live.');
    void runCommand(i.action);
    setTimeout(() => {
      setDone(null);
      void advance(i);
    }, 1800);
  };

  const dismiss = (i: Insight) => {
    setExitDir(1);
    void advance(i);
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    void askNex(ask);
    setAsk('');
  };

  const key = phase.kind === 'insight' ? phase.insight.id : phase.kind;

  return (
    <Card index={2} tone="orange" className={styles.card}>
      <div className={styles.kicker}>
        <Icon name="bulb" size={15} />
        Nex noticed
      </div>

      <div className={styles.body}>
        <AnimatePresence mode="popLayout" initial={false} custom={exitDir}>
          <motion.div
            key={key}
            className={styles.slide}
            custom={exitDir}
            variants={{
              enter: { opacity: 0, x: 24, scale: 0.98 },
              center: { opacity: 1, x: 0, scale: 1 },
              exit: (dir: number) => ({ opacity: 0, x: dir * 40, rotate: dir * 2, scale: 0.96 }),
            }}
            initial="enter"
            animate="center"
            exit="exit"
            transition={spring.snappy}
          >
            {phase.kind === 'insight' && (
              <>
                <p className={styles.title}>{phase.insight.title}</p>
                <div className={styles.actions}>
                  <motion.button
                    className={styles.primary}
                    whileHover={{ scale: 1.03 }}
                    whileTap={{ scale: 0.92 }}
                    transition={spring.snappy}
                    onClick={() => accept(phase.insight)}
                  >
                    {phase.insight.actionLabel}
                  </motion.button>
                  <motion.button
                    className={styles.secondary}
                    whileTap={{ scale: 0.92 }}
                    onClick={() => dismiss(phase.insight)}
                  >
                    Dismiss
                  </motion.button>
                </div>
              </>
            )}
            {phase.kind === 'done' && (
              <p className={styles.title}>
                <motion.span
                  className={styles.check}
                  initial={{ scale: 0, rotate: -30 }}
                  animate={{ scale: 1, rotate: 0 }}
                  transition={{ type: 'spring', stiffness: 500, damping: 18 }}
                >
                  <Icon name="check" size={14} strokeWidth={2.4} />
                </motion.span>
                {phase.text}
              </p>
            )}
            {phase.kind === 'empty' && <p className={styles.title}>All caught up. I'll flag the next thing worth doing.</p>}
          </motion.div>
        </AnimatePresence>
      </div>

      <form className={styles.ask} onSubmit={submit}>
        <input value={ask} onChange={(e) => setAsk(e.target.value)} placeholder="Ask Nex…" aria-label="Ask Nex" />
        <motion.button type="submit" whileHover={{ x: 2 }} whileTap={{ scale: 0.88 }} aria-label="Send">
          <Icon name="arrowRight" size={16} />
        </motion.button>
      </form>
    </Card>
  );
}
