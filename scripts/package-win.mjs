import fs from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { spawnSync } from 'node:child_process'
import { releaseEnv } from './release-env.mjs'
const root = fileURLToPath(new URL('../', import.meta.url))
const { version } = JSON.parse(await fs.readFile(path.join(root, 'package.json'), 'utf8'))
if (process.platform !== 'win32' || process.arch !== 'x64') throw new Error('Build on Windows x64')
const target = 'x86_64-pc-windows-msvc'
const release = path.join(root, 'target', target, 'release')
const dist = path.join(root, 'dist')
await fs.mkdir(dist, {recursive:true})
function cargo(...args) {
  const result = spawnSync('cargo', args, {cwd:path.join(root,'crates/dsh-tunnel-app'), env:releaseEnv(root), stdio:'inherit'})
  if (result.status !== 0) throw new Error('Windows build failed')
}
cargo('tauri','build','--target',target,'--bundles','nsis')
const installer = path.join(release, 'bundle/nsis', `DSH Tunnel_${version}_x64-setup.exe`)
await fs.copyFile(installer, path.join(dist, `DSH-Tunnel-Setup-${version}-x64.exe`))
cargo('build','--locked','--release','--features','portable','--target',target)
await fs.copyFile(path.join(release,'dsh-tunnel-app.exe'), path.join(dist,`DSH-Tunnel-Portable-${version}-x64.exe`))
