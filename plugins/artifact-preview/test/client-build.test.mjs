import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'

test('client injection declares the verified DSH Web connection contract', async () => {
  const manifest = JSON.parse(await readFile(new URL('../package.json', import.meta.url), 'utf8'))
  assert.deepEqual(manifest.dsh.client.inject, [
    '@deepseek-ai/dsh-client-connection',
    '@deepseek-ai/dsh-client-ui-conversation',
    '@deepseek-ai/dsh-client-ui-deliverables',
  ])
  assert.equal(manifest.dshCompatibility.version, '0.2.1-rc.2 || 0.2.2-rc.5 || 0.3.0-rc.4 || 0.3.0-rc.5 || 0.4.0-rc.1')
  assert.equal(manifest.engines.dsh, manifest.dshCompatibility.version)
  const supportedVersions = manifest.engines.dsh.split(' || ')
  assert.equal(supportedVersions.includes('0.2.1-rc.2'), true)
  assert.equal(supportedVersions.includes('0.2.2-rc.5'), true)
  assert.equal(supportedVersions.includes('0.4.0-rc.1'), true)
  assert.equal(supportedVersions.includes('0.4.0-rc.2'), false)
  assert.equal(supportedVersions.includes('0.1.7-rc.2'), false)
  assert.equal(manifest.dsh.manifestVersion, 1)
})

test('generated client is marker-gated and shadows only the produced-files chain', async () => {
  const source = await readFile(new URL('../client.js', import.meta.url), 'utf8')
  assert.match(source, /dsh_tunnel_preview/u)
  assert.match(source, /url\.hash\.slice\(1\)/u)
  assert.match(source, /priority: -100/u)
  assert.match(source, /ProducedFiles/u)
  assert.match(source, /isLoopback: false/u)
})

test('generated client keeps native files on the original opener and preview failures closed', async () => {
  const source = await readFile(new URL('../client.js', import.meta.url), 'utf8')
  assert.match(source, /nativeOpen\(producedPath\)/u)
  assert.match(source, /if \(policy\.disposition === 'reject'\)[\s\S]+?openPreviewPage/u)
  assert.match(source, /openPreviewPage\(\{ kind: 'preview', sessionId, producedPath \}\)/u)
  assert.match(source, /window\.open\(previewUrl\(request\), '_blank', 'noopener,noreferrer'\)/u)
  assert.match(source, /dsh_artifact_preview/u)
  assert.match(source, /sandbox', 'allow-scripts'/u)
  assert.match(source, /connect-src 'none'/u)
  assert.match(source, /img-src data: blob:/u)
  assert.match(source, /artifact\.encoding === 'base64'/u)
  assert.match(source, /artifact\.mediaType/u)
  assert.match(source, /chatFileMentions/u)
  assert.match(source, /artifact-preview: prose file mentions/u)
})
