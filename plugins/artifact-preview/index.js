import { createArtifactPreviewRpcHandler } from './src/host-rpc.mjs'

export const name = 'artifact-preview'
export const inject = ['connection', 'sessions', 'sessionPersistence']

export function apply(ctx) {
  const read = createArtifactPreviewRpcHandler({
    sessions: ctx.sessions,
    sessionPersistence: ctx.sessionPersistence,
  })
  // DSH supplies the authenticated peer to custom RPC channels.
  const disposeRpc = ctx.connection.rpc.handle('/artifact-preview', async (endpoint, payload, signal, peer) => {
    if (peer?.principal?.kind !== 'owner') {
      return { ok: false, error: { code: 'forbidden', message: 'Artifact preview requires the host owner.', details: {} } }
    }
    return read(endpoint, payload, signal)
  }, { authority: 'loopback' })
  ctx.effect(() => async () => {
    await disposeRpc()
  }, 'artifact-preview: loopback reader')
}
