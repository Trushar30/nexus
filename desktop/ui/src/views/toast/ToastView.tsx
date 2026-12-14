import { AnimatePresence, motion } from 'motion/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';
import { NexPixel } from '../../components/nex/NexPixel';
import { Icon } from '../../components/ui/Icon';
import { getBridge, isTauri, type PhoneNotification, type Transfer } from '../../lib/bridge';
import { hideWindow, useTransparentWindow } from '../../lib/desktop';
import { useBridgeEvent } from '../../lib/hooks';
import { spring } from '../../lib/motion';
import { acceptTransfer, cancelTransfer, declineTransfer, describe } from '../../lib/transfers';
import styles from './ToastView.module.css';

type Card = { kind: 'note'; id: string; n: PhoneNotification } | { kind: 'file'; id: string; t: Transfer };

const NOTE_MS = 9000;
const DONE_MS = 4200;

function NoteCard({ n, onClose, onHold }: { n: PhoneNotification; onClose: () => void; onHold: (hold: boolean) => void }) {
  const [replying, setReplying] = useState(false);
  const [text, setText] = useState('');
  const [sent, setSent] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (replying) input.current?.focus();
  }, [replying]);

  const send = async (e: FormEvent) => {
    e.preventDefault();
    if (!text.trim()) return;
    await (await getBridge()).replyToNotification(n.id, text);
    setSent(true);
    setTimeout(onClose, 900);
  };

  return (
    <>
      <span className={styles.head}>
        <NexPixel size={26} state={sent ? 'happy' : replying ? 'listening' : 'alert'} amplitude={text ? 0.6 : 0.15} />
        <span className={styles.text}>
          <strong>
            {n.app} · {n.from}
          </strong>
          <span>{sent ? 'Reply sent' : n.text}</span>
        </span>
        <button className={styles.close} onClick={onClose} aria-label="Dismiss">
          <Icon name="x" size={14} />
        </button>
      </span>
      {replying && !sent ? (
        <form className={styles.reply} onSubmit={send}>
          <input
            ref={input}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => e.key === 'Escape' && (setReplying(false), onHold(false))}
            placeholder={`Reply to ${n.from}…`}
            aria-label={`Reply to ${n.from}`}
          />
          <motion.button type="submit" className={styles.primary} disabled={!text.trim()} whileTap={{ scale: 0.92 }}>
            Send
          </motion.button>
        </form>
      ) : (
        !sent && (
          <span className={styles.actions}>
            <motion.button
              className={styles.primary}
              onClick={() => {
                setReplying(true);
                onHold(true);
              }}
              whileTap={{ scale: 0.92 }}
            >
              Reply
            </motion.button>
          </span>
        )
      )}
    </>
  );
}

function FileCard({ t, onClose }: { t: Transfer; onClose: () => void }) {
  const { title, body } = describe(t);
  return (
    <>
      <span className={styles.head}>
        <span className={styles.badge} data-state={t.state}>
          <Icon name={t.state === 'done' ? 'check' : 'file'} size={14} />
        </span>
        <span className={styles.text}>
          <strong title={title}>{title}</strong>
          <span>{body}</span>
        </span>
        <button className={styles.close} onClick={onClose} aria-label="Dismiss">
          <Icon name="x" size={14} />
        </button>
      </span>
      {t.state !== 'offered' && t.state !== 'failed' && (
        <span className={styles.track}>
          <motion.span
            className={styles.fill}
            data-state={t.state}
            initial={false}
            animate={{ scaleX: t.progress }}
            transition={spring.gentle}
          />
        </span>
      )}
      {t.state === 'offered' && (
        <span className={styles.actions}>
          <motion.button className={styles.ghost} onClick={() => void declineTransfer(t.id)} whileTap={{ scale: 0.92 }}>
            Decline
          </motion.button>
          <motion.button className={styles.primary} onClick={() => void acceptTransfer(t.id)} whileTap={{ scale: 0.92 }}>
            Accept
          </motion.button>
        </span>
      )}
      {(t.state === 'active' || t.state === 'waiting' || t.state === 'paused') && (
        <span className={styles.actions}>
          <motion.button className={styles.ghost} onClick={() => void cancelTransfer(t.id)} whileTap={{ scale: 0.92 }}>
            Cancel
          </motion.button>
        </span>
      )}
    </>
  );
}

/**
 * Windows / Linux notification surface (the `toast` window): mirrored notifications with
 * quick reply, file offers and live transfer progress, stacked above the tray corner.
 * Hides its window when the stack empties.
 */
export default function ToastView() {
  const [cards, setCards] = useState<Card[]>([]);
  const timers = useRef(new Map<string, ReturnType<typeof setTimeout>>());
  const held = useRef(new Set<string>());
  useTransparentWindow(isTauri);

  const remove = (id: string) => {
    clearTimeout(timers.current.get(id));
    timers.current.delete(id);
    held.current.delete(id);
    setCards((cs) => cs.filter((c) => c.id !== id));
  };
  const schedule = (id: string, ms: number) => {
    clearTimeout(timers.current.get(id));
    timers.current.set(
      id,
      setTimeout(() => !held.current.has(id) && remove(id), ms),
    );
  };

  // Opened by a file offer before this page loaded: pick up what needs attention.
  useEffect(() => {
    void getBridge()
      .then((b) => b.getTransfers())
      .then((ts) => {
        const open = ts.filter((t) => t.state === 'offered' || (t.direction === 'in' && (t.state === 'active' || t.state === 'paused')));
        if (open.length) setCards((cs) => [...cs, ...open.filter((t) => !cs.some((c) => c.id === t.id)).map((t) => ({ kind: 'file' as const, id: t.id, t }))]);
      });
  }, []);

  useBridgeEvent('notification', (n) => {
    setCards((cs) => [...cs.filter((c) => c.id !== n.id), { kind: 'note' as const, id: n.id, n }].slice(-4));
    schedule(n.id, NOTE_MS);
  });

  useBridgeEvent('transfer', (t) => {
    // Outgoing transfers waiting for the peer are shown in the dashboard; the toast is for
    // things that need attention here or that just finished.
    setCards((cs) => {
      const has = cs.some((c) => c.id === t.id);
      if (!has && t.direction === 'out' && t.state !== 'done' && t.state !== 'failed') return cs;
      const card: Card = { kind: 'file', id: t.id, t };
      return has ? cs.map((c) => (c.id === t.id ? card : c)) : [...cs, card].slice(-4);
    });
    if (t.done) schedule(t.id, DONE_MS);
    else clearTimeout(timers.current.get(t.id));
  });

  useEffect(() => {
    if (isTauri && cards.length === 0) {
      // Let the exit animation finish before the window disappears.
      const t = setTimeout(() => hideWindow('toast'), 350);
      return () => clearTimeout(t);
    }
  }, [cards.length]);

  return (
    <div className={styles.root} data-desktop={isTauri}>
      <div className={styles.stack} aria-live="polite">
        <AnimatePresence initial={false}>
          {cards.map((c) => (
            <motion.div
              key={c.id}
              layout
              className={styles.card}
              initial={{ opacity: 0, x: 40, scale: 0.96 }}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={{ opacity: 0, x: 30, scale: 0.97, transition: { duration: 0.18 } }}
              transition={spring.snappy}
            >
              {c.kind === 'note' ? (
                <NoteCard
                  n={c.n}
                  onClose={() => remove(c.id)}
                  onHold={(hold) => {
                    if (hold) held.current.add(c.id);
                    else {
                      held.current.delete(c.id);
                      schedule(c.id, NOTE_MS);
                    }
                  }}
                />
              ) : (
                <FileCard t={c.t} onClose={() => remove(c.id)} />
              )}
            </motion.div>
          ))}
        </AnimatePresence>
        {!isTauri && cards.length === 0 && <p className={styles.empty}>Toast window (Windows / Linux). Notifications and file offers appear here.</p>}
      </div>
    </div>
  );
}
