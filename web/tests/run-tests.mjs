// Run the web unit tests: compile the DOM-free helpers with tsc, then
// run node:test against them. No test framework dependency.
// Usage: npm test (from web/)
import { execFileSync, spawnSync } from 'node:child_process';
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
    'src/lib/chat.ts',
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

const res = spawnSync('node', ['--test', 'tests/onboarding.test.mjs', 'tests/detection.test.mjs', 'tests/homestead.test.mjs', 'tests/layout-config.test.mjs', 'tests/chat.test.mjs'], {
  cwd: webDir,
  stdio: 'inherit'
});
process.exit(res.status ?? 1);
