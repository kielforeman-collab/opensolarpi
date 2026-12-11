// Run the web unit tests: compile the DOM-free helpers with tsc, then
// run node:test against them. No test framework dependency.
// Usage: npm test (from web/)
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const testsDir = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(testsDir, '..');

execFileSync(
  'npx',
  [
    'tsc',
    'src/lib/onboarding.ts',
    'src/lib/detection.ts',
    'src/lib/homestead.ts',
    'src/lib/layoutConfig.ts',
    'src/lib/voice.ts',
    '--outDir',
    'tests/.compiled',
    '--module',
    'esnext',
    '--target',
    'es2022',
    '--moduleResolution',
    'bundler',
    '--skipLibCheck'
  ],
  { cwd: webDir, stdio: 'inherit' }
);

// tsc preserves voice.ts's extensionless './connection' import, which
// Node ESM cannot resolve — point the compiled output at the compiled
// file. (connection.ts has only `import type` imports, so its own
// compiled output needs no fix.)
const voiceJsPath = path.join(testsDir, '.compiled', 'voice.js');
fs.writeFileSync(
  voiceJsPath,
  fs.readFileSync(voiceJsPath, 'utf8').replace("from './connection'", "from './connection.js'")
);

const res = spawnSync('node', ['--test', 'tests/onboarding.test.mjs', 'tests/detection.test.mjs', 'tests/homestead.test.mjs', 'tests/layout-config.test.mjs', 'tests/voice.test.mjs', 'tests/connection.test.mjs', 'tests/layout-sections.test.mjs'], {
  cwd: webDir,
  stdio: 'inherit'
});
process.exit(res.status ?? 1);
