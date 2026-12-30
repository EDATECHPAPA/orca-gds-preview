import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'

// When invoked directly, spawn Node with TypeScript stripping and our ESM hook
// so editor/gds.test.ts runs cleanly under Node 22+ in CI without the Orca binary.
const here = dirname(fileURLToPath(import.meta.url))
const repoRoot = dirname(dirname(here))
const registerUrl = new URL('./ts-loader-register.mjs', import.meta.url).href

execFileSync(
  process.execPath,
  [
    '--experimental-strip-types',
    '--import',
    registerUrl,
    '--test',
    join(repoRoot, 'editor/gds.test.ts'),
  ],
  { cwd: repoRoot, stdio: 'inherit' },
)
