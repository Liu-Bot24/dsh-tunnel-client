import { spawnSync } from 'node:child_process'
import path from 'node:path'
if (!process.argv[2]) throw new Error('usage: node scripts/verify-dsh-web-auth.mjs <dsh-executable>')
const result = spawnSync('cargo', ['run', '-p', 'dsh-tunnel-core', '--example', 'verify_dsh', '--', path.resolve(process.argv[2])], {
  stdio: 'inherit', env: { ...process.env, DSH_TELEMETRY_DISABLED: '1' },
})
process.exitCode = result.status ?? 1
