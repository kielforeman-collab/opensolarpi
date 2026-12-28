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
    '--ignoreConfig',
    'src/lib/onboarding.ts',
    'src/lib/detection.ts',
    'src/lib/homestead.ts',
    'src/lib/voice.ts',
    'src/lib/settingsGroups.ts',
    'src/lib/mobileNav.ts',
    'src/lib/firstBoot.ts',
    'src/lib/requestGate.ts',
    'src/lib/themes/index.ts',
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

// tsc preserves extensionless relative imports, which Node ESM cannot
// resolve — point the compiled output at the compiled files.
// Same extensionless-import fix for every compiled file (themes/index.js
// imports './lcars' etc.): append .js to relative specifiers that lack it.
function fixExtensionlessImports(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) fixExtensionlessImports(full);
    else if (entry.name.endsWith('.js')) {
      fs.writeFileSync(
        full,
        fs
          .readFileSync(full, 'utf8')
          .replace(/from '(\.[^']*?)'/g, (m, spec) =>
            spec.endsWith('.js') ? m : `from '${spec}.js'`
          )
      );
    }
  }
}
fixExtensionlessImports(path.join(testsDir, '.compiled'));

const res = spawnSync('node', ['--test', 'tests/onboarding.test.mjs', 'tests/detection.test.mjs', 'tests/homestead.test.mjs', 'tests/voice.test.mjs', 'tests/connection.test.mjs', 'tests/settings-groups.test.mjs', 'tests/mobile-nav.test.mjs', 'tests/first-boot.test.mjs', 'tests/layout-chrome.test.mjs', 'tests/perf.test.mjs', 'tests/audit-verif-b.test.mjs'], {
  cwd: webDir,
  stdio: 'inherit'
});
process.exit(res.status ?? 1);
