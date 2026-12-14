// Screenshots of every surface at 1440×900. Needs `npx playwright install chromium`.
// Usage: npm run build && npm run screens
import { spawn } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { chromium } from 'playwright';

const PORT = 4179;
const base = `http://localhost:${PORT}`;
const out = new URL('../screens/', import.meta.url).pathname;
mkdirSync(out, { recursive: true });

const server = spawn('npx', ['vite', 'preview', '--port', String(PORT), '--strictPort'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitForServer() {
  for (let i = 0; i < 60; i++) {
    try {
      if ((await fetch(base)).ok) return;
    } catch {}
    await sleep(250);
  }
  throw new Error('preview server did not start');
}

try {
  await waitForServer();
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
  const shot = (name) => page.screenshot({ path: `${out}${name}.png` });

  await page.goto(base + '/');
  await page.evaluate(() => document.fonts.ready);
  await sleep(2200);
  await shot('dashboard');

  await page.hover('text=MacBook Air');
  await sleep(500);
  await shot('dashboard-hover-node');

  await page.keyboard.press('Control+k');
  await sleep(400);
  await page.keyboard.type('ext');
  await sleep(400);
  await shot('dashboard-palette');
  await page.keyboard.press('Escape');
  await sleep(300);

  // Simulate a file drag over the window, pointer near the Phone target.
  await page.evaluate(() => {
    const dt = new DataTransfer();
    dt.items.add(new File(['x'], 'report.pdf'));
    window.dispatchEvent(new DragEvent('dragenter', { dataTransfer: dt, bubbles: true }));
  });
  await sleep(500);
  await page.evaluate(() => {
    const dt = new DataTransfer();
    dt.items.add(new File(['x'], 'report.pdf'));
    window.dispatchEvent(new DragEvent('dragover', { dataTransfer: dt, clientX: 760, clientY: 500, bubbles: true, cancelable: true }));
  });
  await sleep(600);
  await shot('dashboard-drop');
  await page.evaluate(() => {
    const dt = new DataTransfer();
    dt.items.add(new File(['x'], 'report.pdf'));
    window.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
  });
  await sleep(1400);
  await shot('dashboard-after-drop');

  await page.goto(base + '/island');
  await page.evaluate(() => document.fonts.ready);
  await sleep(1200);
  await shot('island');
  for (const [label, name] of [
    ['Notification', 'island-notification'],
    ['File transfer', 'island-file'],
    ['Extending', 'island-extending'],
    ['Expanded', 'island-expanded'],
  ]) {
    await page.click(`nav >> text=${label}`);
    await sleep(900);
    await shot(name);
  }
  await page.click('nav >> text=Notification');
  await sleep(700);
  await page.click('text=Reply');
  await sleep(900);
  await shot('island-reply');

  await page.goto(base + '/panel');
  await page.evaluate(() => document.fonts.ready);
  await sleep(1400);
  await shot('panel');
  await page.click('button[aria-pressed] >> text=Clipboard sync');
  await page.click('button[aria-expanded] >> text=Phone');
  await sleep(700);
  await shot('panel-interacted');

  // Reduced motion must render without errors too.
  const rm = await browser.newPage({ viewport: { width: 1440, height: 900 }, reducedMotion: 'reduce' });
  rm.on('pageerror', (e) => errors.push('[reduced] ' + String(e)));
  await rm.goto(base + '/');
  await sleep(1200);
  await rm.screenshot({ path: `${out}dashboard-reduced-motion.png` });
  await rm.close();

  await page.goto(base + '/nex');
  await sleep(1500);
  await page.screenshot({ path: `${out}nex.png`, fullPage: true });

  await browser.close();
  if (errors.length) console.log('PAGE ERRORS:\n' + errors.join('\n'));
  else console.log('no page errors');
} finally {
  server.kill();
}
