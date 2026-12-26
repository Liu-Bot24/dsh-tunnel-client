const React = require('react')
const { ProducedFiles, producedForClosing: legacyProducedForClosing } = require('@deepseek-ai/dsh-client-ui-deliverables/client')
const { classifyProducedPath } = __artifactPreviewPathPolicy

const h = React.createElement
const MARKER = 'dsh_tunnel_preview'
const MARKER_VALUE = 'web'
const PREVIEW_REQUEST = 'dsh_artifact_preview'
const ARTIFACT_CSP = "default-src 'none'; base-uri 'none'; connect-src 'none'; img-src data: blob:; media-src data: blob:; font-src data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; form-action 'none'; frame-src 'none'; child-src 'none'; object-src 'none'; worker-src 'none'"

// This surface opens individual files through the preview route, never a host
// folder. Supply that policy to both generations of the upstream component;
// neither a removed Connection store nor a host capability query is needed.
const PREVIEW_HOST_DESCRIPTION = Object.freeze({ canOpenPath: false })
const PREVIEW_ONLY_CAPABILITIES = Object.freeze({
  isLoopback: false,
  useHostDescription: select => select(PREVIEW_HOST_DESCRIPTION),
  ensureWorkspacePathOpen: () => {},
  useWorkspacePathOpen: select => select(false),
})

function isTunnelPreviewPage() {
  try {
    const url = new URL(window.location.href)
    return url.searchParams.get(MARKER) === MARKER_VALUE
      || new URLSearchParams(url.hash.slice(1)).get(MARKER) === MARKER_VALUE
  } catch {
    return false
  }
}

function translated(zh, en) {
  return /^zh(?:-|$)/iu.test(navigator.language || '') ? zh : en
}

function encodePreviewRequest(request) {
  const bytes = new TextEncoder().encode(JSON.stringify(request))
  let binary = ''
  for (const byte of bytes) binary += String.fromCharCode(byte)
  return btoa(binary).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/u, '')
}

function decodePreviewRequest(value) {
  try {
    const padded = value.replaceAll('-', '+').replaceAll('_', '/').padEnd(Math.ceil(value.length / 4) * 4, '=')
    const binary = atob(padded)
    const bytes = Uint8Array.from(binary, character => character.charCodeAt(0))
    const request = JSON.parse(new TextDecoder().decode(bytes))
    if (!request || typeof request !== 'object' || Array.isArray(request)) return null
    if (request.kind === 'error' && typeof request.message === 'string') return request
    if (request.kind !== 'preview') return null
    if (typeof request.sessionId !== 'string' || typeof request.producedPath !== 'string') return null
    return request
  } catch {
    return null
  }
}

function requestedPreview() {
  const url = new URL(window.location.href)
  const encoded = url.searchParams.get(PREVIEW_REQUEST)
    ?? new URLSearchParams(url.hash.slice(1)).get(PREVIEW_REQUEST)
  return encoded ? decodePreviewRequest(encoded) : null
}

function previewUrl(request) {
  const url = new URL(window.location.href)
  url.searchParams.set(MARKER, MARKER_VALUE)
  url.searchParams.set(PREVIEW_REQUEST, encodePreviewRequest(request))
  url.hash = ''
  return url.toString()
}

function previewFailure(code) {
  switch (code) {
    case 'file-too-large':
      return translated('文件过大，无法预览。', 'The file is too large to preview.')
    case 'invalid-utf8':
      return translated('文件不是有效的 UTF-8 文本。', 'The file is not valid UTF-8 text.')
    case 'invalid-image':
      return translated('图片内容与文件类型不匹配。', 'The image content does not match its file type.')
    case 'session-not-found':
    case 'session-root-unavailable':
      return translated('找不到这个会话的文件目录。', 'The session file directory is unavailable.')
    case 'file-unavailable':
      return translated('文件不存在或已无法读取。', 'The file is missing or unavailable.')
    case 'outside-session-root':
    case 'linked-path':
    case 'linked-file':
    case 'invalid-path':
    case 'not-previewable':
      return translated('这个文件无法安全预览。', 'This file cannot be previewed safely.')
    default:
      return translated('预览失败，请重试。', 'Preview failed. Try again.')
  }
}

function clearDocument(targetWindow, title) {
  const doc = targetWindow.document
  const charset = doc.createElement('meta')
  charset.charset = 'utf-8'
  const titleNode = doc.createElement('title')
  titleNode.textContent = title
  const style = doc.createElement('style')
  style.textContent = `
    :root { color-scheme: light dark; font-family: system-ui, -apple-system, "Segoe UI", sans-serif; }
    html, body { width: 100%; height: 100%; margin: 0; }
    body { background: Canvas; color: CanvasText; }
    main { min-height: 100%; display: grid; place-items: center; padding: 24px; box-sizing: border-box; }
    .message { max-width: 560px; line-height: 1.6; text-align: center; }
    iframe { width: 100%; height: 100%; border: 0; background: white; }
    .image-preview { display: block; width: 100%; height: 100%; object-fit: contain; }
  `
  doc.head.replaceChildren(charset, titleNode, style)
  doc.body.replaceChildren()
  doc.documentElement.lang = /^zh(?:-|$)/iu.test(navigator.language || '') ? 'zh-CN' : 'en'
  return doc
}

function showMessage(targetWindow, title, message) {
  const doc = clearDocument(targetWindow, title)
  const main = doc.createElement('main')
  const text = doc.createElement('div')
  text.className = 'message'
  text.textContent = message
  main.append(text)
  doc.body.append(main)
}

function artifactDocument(content) {
  const escapedCsp = ARTIFACT_CSP.replaceAll('&', '&amp;').replaceAll('"', '&quot;')
  return `<meta http-equiv="Content-Security-Policy" content="${escapedCsp}"><meta charset="utf-8">${content}`
}

function showArtifact(targetWindow, artifact) {
  const doc = clearDocument(targetWindow, artifact.name)
  if (artifact.encoding === 'base64' && /^image\/(?:png|jpeg|webp|gif|avif)$/u.test(artifact.mediaType)) {
    const image = doc.createElement('img')
    image.className = 'image-preview'
    image.alt = artifact.name
    image.src = `data:${artifact.mediaType};base64,${artifact.content}`
    doc.body.append(image)
    return
  }
  const iframe = doc.createElement('iframe')
  iframe.setAttribute('sandbox', 'allow-scripts')
  iframe.setAttribute('referrerpolicy', 'no-referrer')
  iframe.title = artifact.name
  iframe.srcdoc = artifactDocument(artifact.content)
  doc.body.append(iframe)
}

function openPreviewPage(request) {
  window.open(previewUrl(request), '_blank', 'noopener,noreferrer')
}

function openProducedPath(producedPath, nativeOpen, sessionId) {
  const policy = classifyProducedPath(producedPath)
  if (policy.disposition === 'native') {
    nativeOpen(producedPath)
    return
  }
  if (policy.disposition === 'reject') {
    openPreviewPage({
      kind: 'error',
      message: translated('这个文件路径无法安全打开。', 'This file path cannot be opened safely.'),
    })
    return
  }
  if (!sessionId) {
    openPreviewPage({
      kind: 'error',
      message: translated('找不到当前会话，无法预览。', 'The current session is unavailable for preview.'),
    })
    return
  }
  openPreviewPage({ kind: 'preview', sessionId, producedPath })
}

function basename(value) {
  const index = Math.max(value.lastIndexOf('/'), value.lastIndexOf('\\'))
  return index < 0 ? value : value.slice(index + 1)
}

function slashPath(value) {
  return value.replaceAll('\\', '/').replace(/^\.\//u, '')
}

function mentionResolver(paths, openFile) {
  return { resolve(value) {
    let producedPath
    if (paths.includes(value)) {
      producedPath = value
    } else {
      const normalizedValue = slashPath(value)
      const matches = paths.filter(path => {
        if (basename(path) === value) return true
        const normalizedPath = slashPath(path)
        return normalizedPath === normalizedValue || normalizedPath.endsWith(`/${normalizedValue}`)
      })
      if (matches.length === 1) producedPath = matches[0]
    }
    if (!producedPath) return undefined
    return {
      open: () => openFile(producedPath),
      label: translated(`打开 ${producedPath}`, `Open ${producedPath}`),
      title: producedPath,
    }
  } }
}

function renderPreviewPage(connection, request) {
  if (request.kind === 'error') {
    showMessage(window, translated('无法预览', 'Cannot preview'), request.message)
    return
  }

  showMessage(window, request.producedPath, translated('正在载入预览…', 'Loading preview…'))
  connection.rpc.call('/artifact-preview', 'read', {
    sessionId: request.sessionId,
    producedPath: request.producedPath,
  })
      .then(result => {
        if (!result.ok) {
          const code = result.error?.details?.issues?.[0]?.params?.artifactPreviewCode ?? result.error?.code
          showMessage(window, translated('无法预览', 'Cannot preview'), previewFailure(code))
          return
        }
        showArtifact(window, result.value)
      })
      .catch(() => {
        showMessage(
          window,
          translated('无法预览', 'Cannot preview'),
          previewFailure('transport'),
        )
      })
}

function hasPresentedFiles(owner) {
  return (owner.turn?.data?.get('deliverables')?.presented ?? []).some(file => file.seq <= owner.seq)
}

function selectProduced(owner) {
  if (typeof legacyProducedForClosing === 'function' && hasPresentedFiles(owner)) return null
  const data = owner.turn?.data?.get('deliverables')
  const paths = typeof legacyProducedForClosing === 'function'
    ? legacyProducedForClosing(data, owner.seq)
    : [...new Set([
      ...(data?.produced ?? []).filter(file => file.seq <= owner.seq),
      ...(data?.presented ?? []).filter(file => file.seq < owner.seq),
    ].map(file => file.path))]
  return paths.length > 0 ? paths : null
}

function apply(ctx) {
  if (!isTunnelPreviewPage()) return
  const connection = ctx.get('connection')
  const fileMentions = ctx.get('chatFileMentions')
  const sessionIdsByTurn = new WeakMap()
  let nativePreview = null
  ctx.inject(['sidebarRight', 'sidebarRightTabs', 'documentPreviews', 'remote', 'remote.workspaceFiles'], nativeCtx => {
    const right = nativeCtx.get('sidebarRight')
    const tabs = nativeCtx.get('sidebarRightTabs')
    const documents = nativeCtx.get('documentPreviews')
    const remote = nativeCtx.get('remote')
    const canPreview = path => {
      const type = tabs.get('text')
      return typeof right.openResource === 'function'
        && type?.id === '@deepseek-ai/dsh-client-ui-sidebar-documentpreview'
        && (typeof remote.workspaceFiles?.readBytes === 'function' || typeof remote.workspaceFiles?.readAll === 'function')
        && documents.candidates(path).some(renderer => renderer.loading === 'bytes-complete')
    }
    nativePreview = canPreview
    nativeCtx.effect(() => () => {
      if (nativePreview === canPreview) nativePreview = null
    }, 'artifact-preview: native capability')
  })
  const useNative = path => classifyProducedPath(path).disposition === 'native' || nativePreview?.(path) === true
  const selectFallback = owner => {
    const paths = selectProduced(owner)
    return paths?.some(path => !useNative(path)) ? paths : null
  }
  const request = requestedPreview()
  if (request) {
    renderPreviewPage(connection, request)
    return
  }

  function TunnelProducedFiles(props) {
    if (props.turn && typeof props.turn === 'object') {
      sessionIdsByTurn.set(props.turn, props.sessionId)
    }
    const openFile = producedPath => useNative(producedPath)
      ? props.openFile(producedPath)
      : openProducedPath(producedPath, props.openFile, props.sessionId)
    if (typeof ProducedFiles === 'function') {
      return h(ProducedFiles, { ...props, ...PREVIEW_ONLY_CAPABILITIES, openFile })
    }
    // DSH 0.2 no longer exports ProducedFiles, and turnTail is now a list.
    // Contribute only unavailable native formats; leave delivery cards, change
    // review and all native preview actions owned by DSH.
    const paths = (selectProduced(props) ?? []).filter(path => !useNative(path))
    if (!paths.length) return null
    return h('div', {
      'aria-label': translated('兼容预览', 'Compatibility previews'),
      style: { display: 'flex', flexWrap: 'wrap', gap: 6 },
    },
      ...paths.map(path => h('button', {
        key: path, type: 'button', title: path, onClick: () => openFile(path),
        style: { font: 'inherit', fontSize: 12, color: 'var(--dsw-alias-link, #4265cc)',
          background: 'transparent', border: '1px solid var(--dsw-alias-border-l2, #ccd1dc)',
          borderRadius: 8, padding: '5px 10px', cursor: 'pointer' },
      }, translated(`预览 ${basename(path)}`, `Preview ${basename(path)}`))))
  }

  ctx.slots.inject('conversation.chat.turnTail', () => ctx.slots.register({
    name: 'conversation.chat.turnTail',
    id: 'artifact-preview-fallback',
    priority: -100,
    select: selectFallback,
    locale: 'deliverables',
  }, TunnelProducedFiles))

  const nativeForClosing = fileMentions.forClosing.bind(fileMentions)
  const remoteForClosing = (owner, sessionId, ...args) => {
    const paths = selectFallback(owner)
    if (paths === null) return nativeForClosing(owner, sessionId, ...args)
    const openFile = producedPath => {
      if (useNative(producedPath)) owner.openFile(producedPath)
      else openProducedPath(producedPath, owner.openFile, sessionId ?? sessionIdsByTurn.get(owner.turn))
    }
    const fallback = mentionResolver(paths, openFile)
    // Preserve upstream aliases (including mutation argumentPath), labels and
    // ambiguity checks. Only change how a confirmed unsupported file opens.
    const native = nativeForClosing({ ...owner, openFile }, sessionId, ...args)
    return { resolve(value) {
      const match = native?.resolve(value)
      if (match) return paths.includes(match.title) && !useNative(match.title)
        ? { ...match, label: translated(`兼容预览 ${match.title}`, `Compatibility preview ${match.title}`) } : match
      const operations = owner.turn?.data?.get('deliverables')?.produced ?? []
      if (operations.some(file => file.seq <= owner.seq && file.argumentPath === value)) return undefined
      return fallback.resolve(value)
    } }
  }
  fileMentions.forClosing = remoteForClosing
  ctx.effect(() => () => {
    if (fileMentions.forClosing === remoteForClosing) fileMentions.forClosing = nativeForClosing
  }, 'artifact-preview: prose file mentions')
}

exports.inject = ['slots', 'connection', 'chatFileMentions']
exports.apply = apply
