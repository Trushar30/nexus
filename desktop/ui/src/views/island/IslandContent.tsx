import { motion } from 'motion/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';
import { DotMatrixNumber } from '../../components/dot/DotMatrixNumber';
import { NexPixel } from '../../components/nex/NexPixel';
import { Icon } from '../../components/ui/Icon';
import { askNex, COMMANDS, runCommand } from '../../lib/actions';
import { getBridge, type PhoneNotification, type Transfer } from '../../lib/bridge';
import { acceptTransfer, cancelTransfer, declineTransfer, describe } from '../../lib/transfers';
import { spring } from '../../lib/motion';
import { nexStore, toast } from '../../lib/ui';
import type { IslandState } from './islandTypes';
import styles from './Island.module.css';

interface Props {
  state: IslandState;
  onState: (s: IslandState) => void;
  notification: PhoneNotification;
  fps: number;
  devicesLive: number;
  /** The real transfer to show in the file state (none: dev preview animation). */
  transfer?: Transfer | null;
}

const QUICK = [
  { id: 'extend-mac-tv', label: 'Extend to TV' },
  { id: 'control-hp', label: 'Control HP' },
  { id: 'air-mouse', label: 'Air Mouse' },
  { id: 'send-file-phone', label: 'Send File' },
  { id: 'clipboard-history', label: 'Clipboard' },
  { id: 'find-phone', label: 'Find Phone' },
] as const;

function Idle({ live }: { live: number }) {
  const nex = nexStore.use((s) => s);
  return (
    <div className={styles.idle}>
      <NexPixel size={18} state={nex} />
      <span className={styles.count}>
        <span className={styles.lime} />
        {live}
      </span>
    </div>
  );
}

function Notification({ n, onReply }: { n: PhoneNotification; onReply: () => void }) {
  const nex = nexStore.use((s) => s);
  return (
    <div className={styles.row}>
      <NexPixel size={28} state={nex} />
      <span className={styles.text}>
        {n.app} · {n.from}: {n.text}
      </span>
      <motion.button className={styles.cta} onClick={onReply} whileHover={{ scale: 1.05 }} whileTap={{ scale: 0.9 }}>
        Reply
      </motion.button>
    </div>
  );
}

function Reply({ n, onDone }: { n: PhoneNotification; onDone: (sent: boolean) => void }) {
  const [text, setText] = useState('');
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => ref.current?.focus(), []);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!text.trim()) return;
    await (await getBridge()).replyToNotification(n.id, text);
    toast({ title: `Replied to ${n.from}`, body: text, tone: 'success' });
    onDone(true);
  };
  return (
    <form className={styles.reply} onSubmit={submit}>
      <span className={styles.replyHead}>
        <NexPixel size={22} state="listening" amplitude={text.length ? 0.6 : 0.15} />
        {n.app} · {n.from}: <b>{n.text}</b>
      </span>
      <span className={styles.replyField}>
        <input
          ref={ref}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => e.key === 'Escape' && onDone(false)}
          placeholder={`Reply to ${n.from}…`}
          aria-label={`Reply to ${n.from}`}
        />
        <motion.button type="submit" className={styles.cta} whileTap={{ scale: 0.9 }} disabled={!text.trim()}>
          Send
        </motion.button>
      </span>
    </form>
  );
}

/** A real transfer: accept/decline, live progress from byte counts, paused, saved. */
function FileLive({ t, onDone }: { t: Transfer; onDone: () => void }) {
  const finish = useRef(onDone);
  useEffect(() => {
    finish.current = onDone;
  });
  useEffect(() => {
    if (!t.done) return;
    const timer = setTimeout(() => finish.current(), t.state === 'done' ? 1600 : 2200);
    return () => clearTimeout(timer);
  }, [t.done, t.state]);
  const { title, body } = describe(t);

  if (t.state === 'offered') {
    return (
      <div className={styles.row}>
        <Icon name="file" size={16} />
        <span className={`${styles.text} ${styles.ellipsis}`} title={t.name}>
          {t.name} from {t.peerName}
        </span>
        <motion.button className={styles.ghost} onClick={() => void declineTransfer(t.id)} whileTap={{ scale: 0.9 }}>
          Decline
        </motion.button>
        <motion.button className={styles.cta} onClick={() => void acceptTransfer(t.id)} whileHover={{ scale: 1.05 }} whileTap={{ scale: 0.9 }}>
          Accept
        </motion.button>
      </div>
    );
  }
  const ok = t.state === 'done';
  return (
    <div className={styles.file}>
      <span className={styles.text} title={body}>
        {ok ? (
          <>
            <Icon name="check" size={14} className={styles.okIcon} /> Saved to Downloads
          </>
        ) : t.state === 'failed' ? (
          title
        ) : t.state === 'paused' ? (
          <>Paused · {t.name} · resumes when {t.peerName} is back</>
        ) : t.state === 'waiting' ? (
          <>Waiting for {t.peerName} · {t.name}</>
        ) : (
          <>
            {t.name} {t.direction === 'in' ? 'from' : 'to'} {t.peerName} · {Math.floor(t.progress * 100)}%
          </>
        )}
        {!t.done && (
          <button className={styles.inlineX} onClick={() => void cancelTransfer(t.id)} aria-label="Cancel transfer">
            <Icon name="x" size={12} />
          </button>
        )}
      </span>
      <span className={styles.track}>
        <motion.span
          className={styles.fill}
          data-done={ok}
          data-paused={t.state === 'paused' || t.state === 'failed'}
          initial={false}
          animate={{ scaleX: t.progress }}
          transition={spring.gentle}
        />
      </span>
    </div>
  );
}

/** Dev-preview animation (browser island toolbar). */
function FileTransfer({ onDone }: { onDone: () => void }) {
  const [p, setP] = useState(0.18);
  const done = p >= 1;
  const finish = useRef(onDone);
  useEffect(() => {
    finish.current = onDone;
  });
  useEffect(() => {
    if (done) {
      const t = setTimeout(() => finish.current(), 1400);
      return () => clearTimeout(t);
    }
    const t = setTimeout(() => setP((v) => Math.min(1, v + 0.04 + Math.random() * 0.05)), 160);
    return () => clearTimeout(t);
  }, [p, done]);
  return (
    <div className={styles.file}>
      <span className={styles.text}>
        {done ? (
          <>
            <Icon name="check" size={14} className={styles.okIcon} /> Saved to Downloads
          </>
        ) : (
          <>photo.jpg from Phone · {Math.round(p * 100)}%</>
        )}
      </span>
      <span className={styles.track}>
        <motion.span className={styles.fill} data-done={done} initial={false} animate={{ scaleX: p }} transition={spring.gentle} />
      </span>
    </div>
  );
}

function Extending({ fps, onStop }: { fps: number; onStop: () => void }) {
  return (
    <div className={styles.row}>
      <span className={styles.text}>Extending to TV</span>
      <span className={styles.fps}>
        <DotMatrixNumber value={fps} pad={2} dot={3} />
        <span>fps</span>
      </span>
      <motion.button className={styles.cta} onClick={onStop} whileHover={{ scale: 1.05 }} whileTap={{ scale: 0.9 }}>
        Stop
      </motion.button>
    </div>
  );
}

function Expanded() {
  const [hover, setHover] = useState<string | null>(null);
  const [ask, setAsk] = useState('');
  const nex = nexStore.use((s) => s);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void askNex(ask);
    setAsk('');
  };
  return (
    <div className={styles.expanded}>
      <div className={styles.grid} onMouseLeave={() => setHover(null)}>
        {QUICK.map((q) => {
          const cmd = COMMANDS.find((c) => c.id === q.id);
          return (
            <motion.button
              key={q.id}
              className={styles.action}
              onMouseEnter={() => setHover(q.id)}
              onClick={() => void runCommand(q.id)}
              whileTap={{ scale: 0.9 }}
            >
              {hover === q.id && <motion.span layoutId="island-hover" className={styles.actionBg} transition={spring.snappy} />}
              <motion.span className={styles.actionIcon} animate={{ y: hover === q.id ? -2 : 0 }} transition={spring.snappy}>
                {cmd && <Icon name={cmd.icon} size={22} strokeWidth={1.5} />}
              </motion.span>
              <span className={styles.actionLabel}>{q.label}</span>
            </motion.button>
          );
        })}
      </div>
      <form className={styles.ask} onSubmit={submit}>
        <NexPixel size={30} state={nex} />
        <input value={ask} onChange={(e) => setAsk(e.target.value)} placeholder="Ask Nex…" aria-label="Ask Nex" />
      </form>
    </div>
  );
}

export function IslandContent({ state, onState, notification, fps, devicesLive, transfer }: Props) {
  switch (state) {
    case 'idle':
      return <Idle live={devicesLive} />;
    case 'notification':
      return <Notification n={notification} onReply={() => onState('reply')} />;
    case 'reply':
      return <Reply n={notification} onDone={(sent) => onState(sent ? 'idle' : 'notification')} />;
    case 'file':
      return transfer ? (
        <FileLive t={transfer} onDone={() => onState('idle')} />
      ) : (
        <FileTransfer onDone={() => onState('idle')} />
      );
    case 'extending':
      return (
        <Extending
          fps={fps}
          onStop={() => {
            void getBridge().then((b) => b.stopRoute('r-mac-tv'));
            toast({ title: 'Stopped extending to TV' });
            onState('idle');
          }}
        />
      );
    case 'expanded':
      return <Expanded />;
  }
}
