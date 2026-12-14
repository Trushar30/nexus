import { useEffect, useState } from 'react';
import { getBridge, type Transfer } from './bridge';
import { useBridgeEvent } from './hooks';
import { dismissToast, toast } from './ui';

/** "1.2 MB" */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`;
}

export const pct = (t: Transfer) => `${Math.floor(t.progress * 100)}%`;

export async function acceptTransfer(id: string) {
  await (await getBridge()).acceptFile(id);
}
export async function declineTransfer(id: string) {
  await (await getBridge()).declineFile(id);
}
export async function cancelTransfer(id: string) {
  await (await getBridge()).cancelTransfer(id);
}

/** One-line status for a transfer, shared by toasts, the island and the toast window. */
export function describe(t: Transfer): { title: string; body: string } {
  const verb = t.direction === 'in' ? 'Receiving' : 'Sending';
  const size = formatBytes(t.total);
  switch (t.state) {
    case 'offered':
      return { title: `${t.peerName} wants to send ${t.name}`, body: size };
    case 'waiting':
      return { title: `Sending ${t.name}`, body: `Waiting for ${t.peerName} to accept` };
    case 'active':
      return { title: `${verb} ${t.name}`, body: `${pct(t)} · ${formatBytes(t.bytes)} of ${size}` };
    case 'paused':
      return { title: `Paused · ${t.name}`, body: `Connection lost at ${pct(t)}; resumes when ${t.peerName} is back` };
    case 'done':
      return t.direction === 'in'
        ? { title: `Saved ${t.name}`, body: 'Downloads › Nexus · SHA-256 verified' }
        : { title: `Sent ${t.name}`, body: `to ${t.peerName} · verified` };
    case 'failed':
      return { title: `${t.name} · ${t.error ?? 'failed'}`, body: t.direction === 'in' ? `from ${t.peerName}` : `to ${t.peerName}` };
  }
}

/** Show or update the single toast that tracks a transfer. */
export function showTransferToast(t: Transfer) {
  const { title, body } = describe(t);
  switch (t.state) {
    case 'offered':
      toast({
        id: t.id,
        title,
        body,
        sticky: true,
        actions: [
          { label: 'Decline', onClick: () => void declineTransfer(t.id) },
          { label: 'Accept', primary: true, onClick: () => void acceptTransfer(t.id) },
        ],
      });
      return;
    case 'waiting':
    case 'active':
    case 'paused':
      toast({
        id: t.id,
        title,
        body,
        progress: t.progress,
        sticky: true,
        tone: t.state === 'paused' ? 'warn' : 'default',
        actions: [{ label: 'Cancel', onClick: () => void cancelTransfer(t.id) }],
      });
      return;
    case 'done':
      toast({ id: t.id, title, body, tone: 'success' });
      return;
    case 'failed':
      if (t.error === 'declined' && t.direction === 'in') dismissToast(t.id);
      else toast({ id: t.id, title, body, tone: 'warn' });
  }
}

/** Live transfers keyed by id (snapshot + `transfer` events). */
export function useTransfers(): Transfer[] {
  const [map, setMap] = useState<Record<string, Transfer>>({});
  useEffect(() => {
    let alive = true;
    void getBridge()
      .then((b) => b.getTransfers())
      .then((list) => alive && setMap((m) => ({ ...Object.fromEntries(list.map((t) => [t.id, t])), ...m })));
    return () => {
      alive = false;
    };
  }, []);
  useBridgeEvent('transfer', (t) => setMap((m) => ({ ...m, [t.id]: t })));
  return Object.values(map);
}
