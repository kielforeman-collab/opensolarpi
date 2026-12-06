// Measure web layout geometry in the live page (design coordinates).
// Usage: node measure-web.mjs [baseUrl] [subpage]
// subpage: site-and-polling | appearance | settings
import { chromium } from 'playwright';

const base = process.argv[2] ?? 'http://localhost:4173';
const sub = process.argv[3] ?? 'site-and-polling';

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
await page.goto(`${base}/?layout=1`, { waitUntil: 'networkidle' });
await page.waitForTimeout(1500);
await page.waitForSelector('.layout-stage', { timeout: 10000 });

async function gotoSettings() {
  await page.locator('aside .side-nav button', { hasText: 'Settings' }).first().click();
  await page.waitForTimeout(400);
}

if (sub === 'site-and-polling' || sub === 'appearance') {
  await gotoSettings();
  const label = sub === 'site-and-polling' ? 'Site & Polling' : 'Appearance';
  await page.locator('.status-row', { hasText: label }).first().click();
  await page.waitForTimeout(400);
} else if (sub === 'settings') {
  await gotoSettings();
}

const result = await page.evaluate(() => {
  const widgets = [...document.querySelectorAll('.layout-widget')].map((el) => {
    const s = el.style;
    return {
      left: parseFloat(s.left), top: parseFloat(s.top),
      w: parseFloat(s.width), h: parseFloat(s.height),
      text: (el.textContent || '').slice(0, 40).replace(/\s+/g, ' '),
    };
  });
  // Sections list: the widget containing 'SETTINGS SECTIONS'
  const sections = widgets.find((w) => w.text.includes('SETTINGS SECTIONS'));
  // Content pane: widgets strictly right of the sections list, in the same band
  const content = widgets.filter((w) => sections && w.left >= sections.left + sections.w - 1);
  const contentLeft = content.length ? Math.min(...content.map((w) => w.left)) : null;
  // Arrows: all .status-row-arrow spans, with their row's list context
  const arrows = [...document.querySelectorAll('.status-row-arrow')].map((el) => {
    const r = el.getBoundingClientRect();
    const row = el.closest('.status-row');
    return { right: Math.round(r.right * 10) / 10, label: (row?.textContent || '').slice(0, 30).replace(/\s+/g, ' ') };
  });
  const stage = document.querySelector('.layout-stage');
  const scale = stage ? parseFloat(getComputedStyle(stage).transform.split(',')[0].replace('matrix(', '') || '1') : null;
  return { sections, contentLeft, gap: sections && contentLeft != null ? contentLeft - (sections.left + sections.w) : null, arrows, scale, nWidgets: widgets.length };
});
console.log(JSON.stringify(result, null, 1));
await browser.close();
