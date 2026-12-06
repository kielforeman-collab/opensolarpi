// Screenshot the web layout screens (vite preview + Playwright).
// No daemon is running in this VM, so live bindings render as `—` —
// that IS the state under test here (geometry + stale handling).
// Usage: node shots.mjs [baseUrl] [outDir]
import { chromium } from 'playwright';

const base = process.argv[2] ?? 'http://localhost:4173';
const outDir = process.argv[3] ?? '.';

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
page.on('console', (m) => {
  if (m.type() === 'error') console.log('[console.error]', m.text());
});
page.on('pageerror', (e) => console.log('[pageerror]', String(e)));

await page.goto(`${base}/?layout=1`, { waitUntil: 'networkidle' });
await page.waitForTimeout(1500);

// The layout stage must be present.
await page.waitForSelector('.layout-stage', { timeout: 10000 });

async function shot(name) {
  await page.waitForTimeout(400);
  await page.screenshot({ path: `${outDir}/web-${name}.png` });
  console.log('saved', name);
}

await shot('power-flow');

// Sidebar nav switches the layout screen (activeView drives LayoutView).
for (const [label, name] of [
  ['Energy', 'energy'],
  ['Devices', 'devices'],
  ['Controls', 'controls'],
  ['Alerts', 'alerts'],
  ['Settings', 'settings']
]) {
  await page.locator('aside .side-nav button', { hasText: label }).first().click();
  await shot(name);
}

// Settings subpage: open "Site & Polling" from the SETTINGS SECTIONS list.
await page.locator('.status-row', { hasText: 'Site & Polling' }).first().click();
await shot('settings-site-and-polling');

// Back to the menu via the LAYOUT's own SETTINGS nav item
// (the sidebar Settings button does not clear the open subpage).
await page.locator('.btn-group-item', { hasText: 'SETTINGS' }).first().click();
await page.waitForTimeout(400);
const menuRows = await page.locator('.status-row', { hasText: 'Site & Polling' }).count();
console.log('settings menu rows visible after nav back:', menuRows);

await browser.close();
console.log('done');
