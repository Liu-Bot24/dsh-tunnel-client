import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { createArtifactPreviewRpcHandler } from '../src/host-rpc.mjs'
import { apply } from '../index.js'

test('preview registration requires an authenticated owner before resolving a session', async () => {
  let handler
  let reads = 0
  apply({
    connection: { rpc: { handle(_channel, callback) { handler = callback } } },
    sessions: { get() { reads++ } },
    sessionPersistence: { list: async () => [] },
    effect() {},
  })
  const read = peer => handler('read', { sessionId: 'demo', producedPath: 'demo.html' }, new AbortController().signal, peer)
  for (const peer of [undefined, {}, { principal: { kind: 'guest' } }]) {
    assert.equal((await read(peer)).error.code, 'forbidden')
  }
  assert.equal(reads, 0)
  await read({ principal: { kind: 'owner' } })
  assert.equal(reads, 1)
})

async function fixture(run) {
  const root = await mkdtemp(path.join(tmpdir(), 'dsh-artifact-rpc-'))
  const header = { id: 'session-1', createdAt: 1, version: 0, cwd: root }
  const handler = createArtifactPreviewRpcHandler({
    sessions: { get: id => id === header.id ? { header } : undefined },
    sessionPersistence: { list: async () => [{ ...header }] },
  })
  try { await run({ root, handler }) } finally { await rm(root, { recursive: true, force: true }) }
}

test('returns preview content for an exact read request', async () => {
  await fixture(async ({ root, handler }) => {
    await writeFile(path.join(root, 'demo.html'), '<title>demo</title>')
    const result = await handler('read', { sessionId: 'session-1', producedPath: 'demo.html' }, new AbortController().signal)
    assert.equal(result.ok, true)
    assert.equal(result.value.content, '<title>demo</title>')
  })
})

test('returns one verified image payload for a preview request', async () => {
  await fixture(async ({ root, handler }) => {
    const bytes = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
    await writeFile(path.join(root, 'demo.png'), bytes)
    const result = await handler('read', { sessionId: 'session-1', producedPath: 'demo.png' }, new AbortController().signal)
    assert.equal(result.ok, true)
    assert.equal(result.value.encoding, 'base64')
    assert.equal(result.value.mediaType, 'image/png')
    assert.equal(result.value.content, bytes.toString('base64'))
  })
})

test('fails closed for native files and malformed payloads', async () => {
  await fixture(async ({ root, handler }) => {
    await writeFile(path.join(root, 'notes.txt'), 'notes')
    const native = await handler('read', { sessionId: 'session-1', producedPath: 'notes.txt' }, new AbortController().signal)
    assert.equal(native.ok, false)
    assert.equal(native.error.code, 'bad-request')
    assert.equal(native.error.details.issues[0].params.artifactPreviewCode, 'not-previewable')

    const malformed = await handler('read', { sessionId: 'session-1', producedPath: 'demo.html', cwd: root }, new AbortController().signal)
    assert.equal(malformed.ok, false)
    assert.equal(malformed.error.code, 'bad-request')
    assert.ok(Array.isArray(malformed.error.details.issues))
  })
})
