import { getBridge, type ActionId, type DeviceId, type FileMeta } from './bridge';
import type { IconName } from '../components/ui/Icon';
import { showTransferToast } from './transfers';
import { nexStore, toast } from './ui';

export interface Command {
  id: ActionId;
  label: string;
  hint: string;
  icon: IconName;
  keywords: string;
}

export const COMMANDS: Command[] = [
  { id: 'extend-mac-tv', label: 'Extend Mac to TV', hint: 'Screens', icon: 'extend', keywords: 'display screen cast mirror television' },
  { id: 'send-file-phone', label: 'Send file to Phone', hint: 'Files', icon: 'upload', keywords: 'share transfer airdrop upload' },
  { id: 'control-hp', label: 'Control HP', hint: 'Input', icon: 'control', keywords: 'keyboard mouse windows laptop share input' },
  { id: 'air-mouse', label: 'Air mouse', hint: 'Input', icon: 'mouse', keywords: 'pointer gyro phone remote' },
  { id: 'clipboard-history', label: 'Clipboard history', hint: 'Clipboard', icon: 'clipboard', keywords: 'copy paste sync' },
  { id: 'find-phone', label: 'Find phone', hint: 'Devices', icon: 'find', keywords: 'ring locate lost' },
];

function browserPick(): Promise<FileMeta[]> {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.multiple = true;
    input.onchange = () => resolve(Array.from(input.files ?? []).map((f) => ({ name: f.name, size: f.size })));
    input.click();
  });
}

/** Native picker on the desktop (real paths), `<input type=file>` in the browser. */
export async function pickFiles(): Promise<FileMeta[]> {
  const native = await (await getBridge()).pickFiles();
  return native ?? browserPick();
}

/** Send files; each becomes a transfer whose toast is driven by `transfer` events. */
export async function sendFiles(to: DeviceId, files: FileMeta[], toName: string) {
  if (files.length === 0) return;
  const bridge = await getBridge();
  try {
    const ts = await bridge.sendFiles(to, files);
    ts.forEach(showTransferToast);
  } catch (e) {
    toast({ title: `Couldn't send to ${toName}`, body: String(e), tone: 'warn' });
  }
}

/** Run a command from anywhere (palette, island, quick panel) with feedback. */
export async function runCommand(id: ActionId) {
  if (id === 'send-file-phone') {
    return sendFiles('phone', await pickFiles(), 'Phone');
  }
  const bridge = await getBridge();
  nexStore.set('thinking');
  const message = await bridge.runAction(id);
  nexStore.set('happy');
  setTimeout(() => nexStore.set((s) => (s === 'happy' ? 'idle' : s)), 2200);
  toast({ title: message, tone: 'success' });
}

/** Ask Nex with the mascot reacting: thinking while it works, happy on reply. */
export async function askNex(prompt: string) {
  if (!prompt.trim()) return;
  const bridge = await getBridge();
  nexStore.set('thinking');
  const reply = await bridge.askNex(prompt);
  nexStore.set('happy');
  toast({ title: 'Nex', body: reply, tone: 'nex' });
  setTimeout(() => nexStore.set((s) => (s === 'happy' ? 'idle' : s)), 2600);
}
