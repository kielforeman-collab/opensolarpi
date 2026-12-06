// Dump the power-flow nodes' DOM text (debug aid, not shipped).
import { chromium } from 'playwright';

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
await page.goto('http://localhost:4173/?layout=1', { waitUntil: 'networkidle' });
await page.waitForSelector('.layout-stage', { timeout: 10000 });
await page.waitForTimeout(800);

const nodes = await page.$$eval('.power-node', (els) =>
  els.map((el) => {
    const r = el.getBoundingClientRect();
    return {
      rect: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)],
      text: (el.textContent ?? '').replace(/\s+/g, ' | ')
    };
  })
);
console.log(JSON.stringify(nodes, null, 1));

// Also: what does the elbow label measure at?
const elbow = await page.$eval('.elbow-label', (el) => {
  const cs = getComputedStyle(el);
  return { text: el.textContent?.trim(), font: cs.fontFamily, size: cs.fontSize, width: el.getBoundingClientRect().width, scrollWidth: el.scrollWidth };
}).catch((e) => String(e));
console.log('elbow label:', JSON.stringify(elbow));

// Bar label widths.
const bar = await page.$eval('.bar-label-zone', (el) => ({
  text: (el.textContent ?? '').trim().slice(0, 40),
  width: el.getBoundingClientRect().width,
  scrollWidth: el.scrollWidth,
  fontSize: getComputedStyle(el).fontSize
})).catch((e) => String(e));
console.log('bar label:', JSON.stringify(bar));

await browser.close();
