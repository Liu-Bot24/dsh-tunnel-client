import os from 'node:os'
import path from 'node:path'

// Rust embeds source locations in panic messages even in stripped releases.
// Cargo's encoded form also works for directories containing spaces.
export function releaseEnv(project, env = process.env) {
  const home = os.homedir()
  const cargo = env.CARGO_HOME || path.join(home, '.cargo')
  const previous = env.CARGO_ENCODED_RUSTFLAGS ?? (env.RUSTFLAGS ?? '').split(/\s+/u).filter(Boolean).join('\x1f')
  const flags = [
    previous,
    `--remap-path-prefix=${home}=/build/home`,
    `--remap-path-prefix=${path.resolve(cargo)}=/build/cargo`,
    `--remap-path-prefix=${path.resolve(project)}=/build/dsh-tunnel`,
  ].filter(Boolean)
  return { ...env, CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') }
}
