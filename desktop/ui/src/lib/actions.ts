import { getBridge, type ActionId, type DeviceId } from './bridge';
import type { IconName } from '../components/ui/Icon';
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

function pickFiles(): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.multiple = true;
    input.onchange = () => resolve(Array.from(input.files ?? []));
    input.click();
  });
}

export async function sendFiles(to: DeviceId, files: { name: string; size: number }[], toName: string) {
  if (files.length === 0) return;
  const bridge = await getBridge();
  const t = await bridge.sendFiles(to, files);
  toast({ id: t.id, title: `Sending ${t.name}`, body: `to ${toName}`, progress: 0, sticky: true });
}

/** Run a command from anywhere (palette, island, quick panel) with feedback. */
export async function runCommand(id: ActionId) {
  if (id === 'send-file-phone') {
    const files = await pickFiles();
    return sendFiles('phone', files.map((f) => ({ name: f.name, size: f.size })), 'Phone');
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
