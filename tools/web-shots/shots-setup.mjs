// Screenshot the Phase 1 first-run / wizard / tailnet screens (vite preview
// + Playwright). No daemon is running in this VM, so the screens run in
// ?demo=1 mode with sample data — that IS the state under test here
// (layout, copy, stepper navigation, demo detection fixtures). The real
// daemon-rendered QR and live claim handshake are NOT verified by these shots.
// Usage: node shots-setup.mjs [baseUrl] [outDir]
import { chromium } from 'playwright';

const base = process.argv[2] ?? 'http://localhost:4173';
const outDir = process.argv[3] ?? '.';

const browser = await chromium.launch();
const errors = [];

async function newPage(viewport) {
  const page = await browser.newPage({ viewport });
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(`[console.error] ${m.text()}`);
  });
  page.on('pageerror', (e) => errors.push(`[pageerror] ${String(e)}`));
  return page;
}

async function shot(page, name) {
  await page.waitForTimeout(500);
  await page.screenshot({ path: `${outDir}/web-setup-${name}.png` });
  console.log('saved', name);
}

const desktop = { width: 1280, height: 800 };
const phone = { width: 390, height: 844 };

// --- /setup first-run screen (query route + pathname route) ---
{
  const page = await newPage(desktop);
  await page.goto(`${base}/?setup=1&demo=1`, { waitUntil: 'networkidle' });
  await page.waitForSelector('.setup-screen', { timeout: 10000 });
  await shot(page, 'setup-desktop');
  await page.close();
}
{
  const page = await newPage(phone);
  await page.goto(`${base}/setup?demo=1`, { waitUntil: 'networkidle' });
  await page.waitForSelector('.setup-screen', { timeout: 10000 });
  await shot(page, 'setup-phone-pathname');
  await page.close();
}

// --- Wizard: pair step, then stepper-nav to Wi-Fi and Inverter + demo scan ---
{
  const page = await newPage(phone);
  await page.goto(`${base}/?wizard=1&demo=1`, { waitUntil: 'networkidle' });
  await page.waitForSelector('.wizard', { timeout: 10000 });
  await shot(page, 'wizard-pair-phone');
  await page.locator('.stepper button', { hasText: 'Wi-Fi' }).click();
  await shot(page, 'wizard-wifi-phone');
  await page.locator('.stepper button', { hasText: 'Inverter' }).click();
  await page.locator('button', { hasText: 'Start detection' }).click();
  await page.waitForTimeout(600);
  await shot(page, 'wizard-inverter-detected-phone');
  // Generator step (no-generator answer) + confirm step
  await page.locator('.stepper button', { hasText: 'Generator' }).click();
  await shot(page, 'wizard-generator-phone');
  await page.locator('.stepper button', { hasText: 'Confirm' }).click();
  await shot(page, 'wizard-confirm-phone');
  await page.close();
}

// --- Tailnet post-join screen ---
{
  const page = await newPage(phone);
  await page.goto(`${base}/?tailnet=1&demo=1`, { waitUntil: 'networkidle' });
  await page.waitForSelector('.tailnet-screen', { timeout: 10000 });
  await shot(page, 'tailnet-phone');
  await page.close();
}

console.log('console/page errors:', errors.length ? errors : 'none');
await browser.close();
console.log('done');
