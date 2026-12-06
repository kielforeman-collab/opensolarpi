// Supplementary web shot: Appearance subpage (display themes list).
// Usage: node shots-appearance.mjs [baseUrl] [outDir]
import { chromium } from 'playwright';

const base = process.argv[2] ?? 'http://localhost:4173';
const outDir = process.argv[3] ?? '.';

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
await page.goto(`${base}/?layout=1`, { waitUntil: 'networkidle' });
await page.waitForTimeout(1500);
await page.waitForSelector('.layout-stage', { timeout: 10000 });

// Go to Settings, then open "Appearance" from the SETTINGS SECTIONS list.
await page.locator('aside .side-nav button', { hasText: 'Settings' }).first().click();
await page.waitForTimeout(400);
await page.locator('.status-row', { hasText: 'Appearance' }).first().click();
await page.waitForTimeout(400);
await page.screenshot({ path: `${outDir}/web-settings-appearance.png` });
console.log('saved settings-appearance');
await browser.close();
