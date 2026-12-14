import { AnimatePresence, motion } from 'motion/react';
import { useCallback, useEffect, useState, type CSSProperties, type FormEvent } from 'react';
import { DotMatrixNumber } from '../../components/dot/DotMatrixNumber';
import { NexPixel } from '../../components/nex/NexPixel';
import type { NexState } from '../../components/nex/faces';
import { Card } from '../../components/ui/Card';
import { Icon, type IconName } from '../../components/ui/Icon';
import { getBridge, type DeviceId, type PeerInfo, type ThisDevice } from '../../lib/bridge';
import { useBridgeEvent } from '../../lib/hooks';
import { spring } from '../../lib/motion';
import { toast } from '../../lib/ui';
import { CodeEntry } from './CodeEntry';
import styles from './Pairing.module.css';

/** Code lifetime enforced by the core (5 minutes). The bar is a CSS animation, no JS timer. */
const CODE_TTL_S = 300;
const ICON: Record<DeviceId, IconName> = { mac: 'laptop', hp: 'laptop', phone: 'phone', tv: 'tv' };

function usePeers() {
  const [peers, setPeers] = useState<PeerInfo[]>([]);
  const refresh = useCallback(() => {
    void getBridge()
      .then((b) => b.listPeers())
      .then(setPeers);
  }, []);
  useEffect(refresh, [refresh]);
  // Every discovery / connection / pairing change re-emits `devices`.
  useBridgeEvent('devices', refresh);
  useBridgeEvent('pairing', refresh);
  return { peers, refresh };
}

function shortId(id: string) {
  return id.slice(0, 4) + ' ' + id.slice(4, 8);
}

/** The code this device shows, re-lit dot by dot when it changes. */
function ShowCode({ code, onNew }: { code: string | null; onNew: () => void }) {
  if (!code) {
    return (
      <div className={styles.showEmpty}>
        <p>Pair a new device by showing a code here and typing it on the other one.</p>
        <motion.button className={styles.primary} onClick={onNew} whileTap={{ scale: 0.95 }}>
          Show pairing code
        </motion.button>
      </div>
    );
  }
  return (
    <div className={styles.show}>
      <motion.div key={code} initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={spring.gentle}>
        <DotMatrixNumber value={`${code.slice(0, 3)} ${code.slice(3)}`} dot={9} label={`Pairing code ${code}`} className={styles.bigCode} />
      </motion.div>
      <span key={`ttl-${code}`} className={styles.ttl} style={{ animationDuration: `${CODE_TTL_S}s` }} />
      <p className={styles.hint}>Type this on the other device · valid 5 minutes, 3 tries</p>
      <motion.button className={styles.ghost} onClick={onNew} whileTap={{ scale: 0.95 }}>
        New code
      </motion.button>
    </div>
  );
}

function PeerRow({
  p,
  onPair,
  onUnpair,
}: {
  p: PeerInfo;
  onPair: (p: PeerInfo) => void;
  onUnpair: (p: PeerInfo) => void;
}) {
  const [confirm, setConfirm] = useState(false);
  const status = p.paired ? (p.connected ? 'live' : 'idle') : 'ready';
  return (
    <motion.li layout className={styles.peer} data-status={status} transition={spring.snappy}>
      <span className={styles.peerIcon}>
        <Icon name={p.slot ? ICON[p.slot] : 'laptop'} size={18} />
      </span>
      <span className={styles.peerText}>
        <b>{p.name}</b>
        <span>
          <i className={styles.dot} />
          {p.paired ? (p.connected ? `Connected${p.latencyMs ? ` · ${p.latencyMs} ms` : ''}` : 'Paired · offline') : 'Nearby · not paired'}
          <em>{shortId(p.id)}</em>
        </span>
      </span>
      {p.paired ? (
        confirm ? (
          <span className={styles.confirm}>
            <motion.button className={styles.danger} onClick={() => onUnpair(p)} whileTap={{ scale: 0.94 }}>
              Unpair
            </motion.button>
            <motion.button className={styles.ghost} onClick={() => setConfirm(false)} whileTap={{ scale: 0.94 }}>
              Keep
            </motion.button>
          </span>
        ) : (
          <motion.button className={styles.ghost} onClick={() => setConfirm(true)} whileTap={{ scale: 0.94 }}>
            Unpair
          </motion.button>
        )
      ) : (
        <motion.button className={styles.primary} onClick={() => onPair(p)} whileTap={{ scale: 0.94 }}>
          Pair
        </motion.button>
      )}
    </motion.li>
  );
}

/** Success overlay: NexPixel in its happy state with a dot ring burst. */
function Success({ name, onDone }: { name: string; onDone: () => void }) {
  useEffect(() => {
    const t = setTimeout(onDone, 2600);
    return () => clearTimeout(t);
  }, [onDone]);
  return (
    <motion.div
      className={styles.success}
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0, transition: { duration: 0.25 } }}
      onClick={onDone}
    >
      <span className={styles.burst} aria-hidden>
        {Array.from({ length: 16 }, (_, i) => (
          <i key={i} style={{ '--a': `${i * 22.5}deg`, '--d': `${(i % 4) * 30}ms` } as CSSProperties} />
        ))}
      </span>
      <motion.div initial={{ scale: 0.5, y: 20 }} animate={{ scale: 1, y: 0 }} transition={{ type: 'spring', stiffness: 260, damping: 16 }}>
        <NexPixel size={120} state="happy" />
      </motion.div>
      <motion.h3 initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} transition={{ ...spring.gentle, delay: 0.15 }}>
        Paired with {name}
      </motion.h3>
      <motion.p initial={{ opacity: 0 }} animate={{ opacity: 1 }} transition={{ delay: 0.3 }}>
        Certificates pinned · clipboard, files and notifications are live
      </motion.p>
    </motion.div>
  );
}

/** Mesh tab: this device's code, nearby and paired devices, code entry, unpair. */
export default function PairingView() {
  const { peers, refresh } = usePeers();
  const [me, setMe] = useState<ThisDevice | null>(null);
  const [code, setCode] = useState<string | null>(null);
  const [target, setTarget] = useState<PeerInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<string | null>(null);
  const [incoming, setIncoming] = useState<string | null>(null);
  const [addr, setAddr] = useState('');

  useEffect(() => {
    void getBridge()
      .then((b) => b.thisDevice())
      .then(setMe);
  }, []);

  useBridgeEvent('pairing', (e) => {
    if (e.state === 'armed') setCode(e.code);
    if (e.state === 'requested') setIncoming(e.name);
    if (e.state === 'paired') {
      setIncoming(null);
      setTarget(null);
      setCode(null); // one code, one pairing
      setSuccess(e.name);
    }
    if (e.state === 'failed') setIncoming(null);
  });

  const arm = async () => setCode(await (await getBridge()).armPairing());

  const pair = async (digits: string) => {
    if (!target) return;
    setBusy(true);
    setError(null);
    try {
      await (await getBridge()).pairWith(target.id, digits);
      // Success comes through the `pairing` event (also for pairings started elsewhere).
    } catch (e) {
      setError(String(e).replace(/^Error: /, ''));
      throw e;
    } finally {
      setBusy(false);
    }
  };

  const unpair = async (p: PeerInfo) => {
    await (await getBridge()).unpair(p.id);
    toast({ title: `Unpaired ${p.name}`, body: 'It needs a new code to reconnect' });
    refresh();
  };

  const connect = async (e: FormEvent) => {
    e.preventDefault();
    try {
      await (await getBridge()).connectAddr(addr.trim());
      setAddr('');
      toast({ title: `Connected to ${addr.trim()}`, body: 'Pair it below', tone: 'success' });
      refresh();
    } catch (err) {
      toast({ title: "Couldn't connect", body: String(err), tone: 'warn' });
    }
  };

  const paired = peers.filter((p) => p.paired);
  const nearby = peers.filter((p) => !p.paired);
  const face: NexState = error ? 'alert' : busy || incoming ? 'thinking' : 'idle';

  return (
    <motion.main
      key="pairing"
      className={styles.grid}
      initial={{ opacity: 0, y: 12 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: -8 }}
      transition={spring.gentle}
    >
      <Card index={0} className={styles.codeCard}>
        <header className={styles.cardHead}>
          <NexPixel size={36} state={face} />
          <span>
            <h2>This device</h2>
            <p>
              {me?.name ?? '…'} · <code>{me ? me.fingerprint.slice(0, 16).replace(/(.{4})/g, '$1 ') : ''}</code>
            </p>
          </span>
        </header>

        <AnimatePresence mode="wait">
          {target ? (
            <motion.section
              key="enter"
              className={styles.enter}
              initial={{ opacity: 0, x: 24 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: -24 }}
              transition={spring.snappy}
            >
              <h3>Pair with {target.name}</h3>
              <p className={styles.hint}>Enter the 6-digit code shown on {target.name}</p>
              <CodeEntry onSubmit={pair} busy={busy} error={error} />
              <p className={styles.status} data-error={!!error}>
                {busy ? 'Checking code…' : error ?? 'The code never leaves your network (SPAKE2)'}
              </p>
              <motion.button
                className={styles.ghost}
                onClick={() => {
                  setTarget(null);
                  setError(null);
                }}
                whileTap={{ scale: 0.95 }}
              >
                Back
              </motion.button>
            </motion.section>
          ) : (
            <motion.section
              key="show"
              initial={{ opacity: 0, x: -24 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: 24 }}
              transition={spring.snappy}
            >
              <ShowCode code={code} onNew={() => void arm()} />
              <AnimatePresence>
                {incoming && (
                  <motion.p className={styles.incoming} initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}>
                    {incoming} is pairing…
                  </motion.p>
                )}
              </AnimatePresence>
            </motion.section>
          )}
        </AnimatePresence>

        <AnimatePresence>{success && <Success name={success} onDone={() => setSuccess(null)} />}</AnimatePresence>
      </Card>

      <Card index={1} className={styles.listCard}>
        <section>
          <h3 className={styles.sectionTitle}>
            Nearby <span>{nearby.length}</span>
          </h3>
          {nearby.length === 0 ? (
            <p className={styles.empty}>
              Looking for devices on this network… Open Nexus on the other device, or connect by address below.
            </p>
          ) : (
            <ul className={styles.peers}>
              {nearby.map((p) => (
                <PeerRow
                  key={p.id}
                  p={p}
                  onPair={(x) => {
                    setError(null);
                    setTarget(x);
                  }}
                  onUnpair={unpair}
                />
              ))}
            </ul>
          )}
        </section>
        <section>
          <h3 className={styles.sectionTitle}>
            Paired <span>{paired.length}</span>
          </h3>
          {paired.length === 0 ? (
            <p className={styles.empty}>No paired devices yet.</p>
          ) : (
            <ul className={styles.peers}>
              {paired.map((p) => (
                <PeerRow key={p.id} p={p} onPair={setTarget} onUnpair={unpair} />
              ))}
            </ul>
          )}
        </section>
        <form className={styles.addr} onSubmit={connect}>
          <Icon name="share" size={16} />
          <input
            value={addr}
            onChange={(e) => setAddr(e.target.value)}
            placeholder="Connect by address · 100.101.4.2:47000"
            aria-label="Connect by IP address and port"
          />
          <motion.button type="submit" className={styles.ghost} disabled={!addr.trim()} whileTap={{ scale: 0.95 }}>
            Connect
          </motion.button>
        </form>
      </Card>
    </motion.main>
  );
}
