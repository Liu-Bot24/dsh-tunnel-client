const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')

const projectRoot = path.resolve(__dirname, '..')
const css = fs.readFileSync(path.join(projectRoot, 'ui/styles.css'), 'utf8')

function themeVariables(theme) {
  const block = css.match(new RegExp(`html\\[data-theme="${theme}"\\] \\{([\\s\\S]*?)\\n\\}`))?.[1]
  assert.ok(block, `missing theme: ${theme}`)
  return Object.fromEntries([...block.matchAll(/--([a-z-]+):\s*(#[0-9a-f]{6})/gi)].map((match) => [match[1], match[2]]))
}

function luminance(hex) {
  const channels = [1, 3, 5]
    .map((index) => Number.parseInt(hex.slice(index, index + 2), 16) / 255)
    .map((value) => value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4)
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2]
}

function contrast(foreground, background) {
  const first = luminance(foreground)
  const second = luminance(background)
  return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05)
}

function blend(foreground, background, alpha) {
  const channel = (hex, index) => Number.parseInt(hex.slice(index, index + 2), 16)
  const result = [1, 3, 5].map((index) => Math.round(channel(foreground, index) * alpha + channel(background, index) * (1 - alpha)))
  return `#${result.map((value) => value.toString(16).padStart(2, '0')).join('')}`
}

test('small muted text meets contrast targets on light theme sidebars', () => {
  for (const theme of ['nautical-chart', 'soft-porcelain']) {
    const variables = themeVariables(theme)
    assert.ok(contrast(variables['muted-color'], variables['sidebar-bg']) >= 4.5, `${theme} muted text is too faint`)
  }
})

test('Bauhaus sidebar metadata overrides the former low-contrast gray', () => {
  const variables = themeVariables('bauhaus-signal')
  assert.ok(contrast('#656159', variables['sidebar-bg']) < 1.1, 'negative fixture should reproduce the old failure')
  const corrected = blend('#ffffff', variables['sidebar-bg'], 0.82)
  assert.ok(contrast(corrected, variables['sidebar-bg']) >= 4.5)
  assert.match(css, /bauhaus-signal"] \.endpoint-row:not\(\[aria-selected="true"\]\) \.endpoint-row-meta \{ color: rgba\(255,255,255,\.82\); \}/)
})

test('theme font stacks include explicit Chinese fallbacks', () => {
  assert.match(css, /--app-font:[^;]*"PingFang SC"/)
  assert.match(css, /nautical-chart"] \.detail-heading h1[^\{]*\{ font-family: "New York", "Songti SC", STSong, Georgia, serif;/)
  for (const theme of ['nautical-chart', 'phosphor', 'bauhaus-signal', 'soft-porcelain']) {
    const block = css.match(new RegExp(`html\\[data-theme="${theme}"\\] \\{([\\s\\S]*?)\\n\\}`))?.[1]
    assert.match(block, /--app-font:[^;]*"PingFang SC"/)
  }
})

test('soft porcelain sidebar decoration stays inside the scroll container', () => {
  const rule = css.match(/html\[data-theme="soft-porcelain"\] \.endpoint-sidebar::after \{([\s\S]*?)\n\}/)?.[1]
  assert.ok(rule, 'missing soft porcelain sidebar decoration')
  assert.doesNotMatch(rule, /(?:left|right|top|bottom):\s*-/u)
  assert.match(rule, /left:\s*0/u)
  assert.match(rule, /bottom:\s*0/u)
})

test('localized READMEs include optimized JPEG screenshots for every theme', () => {
  const readme = fs.readFileSync(path.join(projectRoot, 'README.md'), 'utf8')
  const readmeEn = fs.readFileSync(path.join(projectRoot, 'README.en.md'), 'utf8')
  const heroPath = 'docs/images/hero.jpg'
  const hero = fs.readFileSync(path.join(projectRoot, heroPath))
  const themes = [
    'whale-song',
    'nautical-chart',
    'phosphor',
    'bauhaus-signal',
    'soft-porcelain',
    'theme-selector',
  ]

  assert.match(readme, /\[English\]\(README\.en\.md\)/)
  assert.match(readmeEn, /\[简体中文\]\(README\.md\)/)
  assert.match(readme, new RegExp(heroPath.replaceAll('.', '\\.')))
  assert.match(readmeEn, new RegExp(heroPath.replaceAll('.', '\\.')))
  assert.deepEqual(hero.subarray(0, 2), Buffer.from([0xff, 0xd8]))
  assert.ok(hero.length < 300 * 1024, 'hero image is too large')

  for (const theme of themes) {
    const relativePath = `docs/images/themes/${theme}.jpg`
    const image = fs.readFileSync(path.join(projectRoot, relativePath))
    assert.match(readme, new RegExp(relativePath.replaceAll('.', '\\.')))
    assert.match(readmeEn, new RegExp(relativePath.replaceAll('.', '\\.')))
    assert.deepEqual(image.subarray(0, 2), Buffer.from([0xff, 0xd8]))
    assert.ok(image.length < 300 * 1024, `${theme} screenshot is too large`)
  }
  assert.doesNotMatch(readme, /docs\/images\/themes\/[^\s"')]+\.png/)
})

test('whale animation moves two HTML layers without repainting SVG groups', () => {
  const html = fs.readFileSync(path.join(projectRoot, 'ui/index.html'), 'utf8')
  const decoration = html.slice(html.indexOf('class="whale-decoration"'), html.indexOf('class="compass-decoration"'))
  for (const layer of ['figure', 'bubbles']) {
    assert.match(decoration, new RegExp('<div class="whale-' + layer + '">\\s*<svg viewBox="-18 0 548 472">'))
  }
  assert.doesNotMatch(decoration, /<g\b/)
  assert.match(css, /\.whale-figure \{ animation: whale-drift 14s ease-in-out infinite; will-change: transform;/)
  assert.match(css, /\.whale-bubbles \{ animation: whale-bubbles 10s ease-in-out infinite; will-change: transform, opacity;/)
  assert.match(css, /whale-song"\] \.whale-decoration \{[^}]*opacity: \.09; transform: rotate\(-2deg\)/)
  assert.match(css, /soft-porcelain"\] \.whale-decoration \{[^}]*opacity: \.055; transform: rotate\(6deg\)/)
  assert.doesNotMatch(css, /soft-porcelain[^{}]*\{[^}]*animation:/)
  assert.match(css, /@media \(prefers-reduced-motion: reduce\) \{\s*\.whale-figure, \.whale-bubbles \{ animation: none !important; will-change: auto !important;/)
})

test('whale pivot and keyframes match the original viewBox coordinates', () => {
  // Original use bounds have center (274,236), with min-x -18.
  assert.match(css, /\.whale-figure \{ transform-origin: calc\(29200% \/ 548\) 50%;/)
  const drift = css.match(/@keyframes whale-drift \{([\s\S]*?)\n\}/)[1]
  const bubbles = css.match(/@keyframes whale-bubbles \{([\s\S]*?)\n\}/)[1]
  assert.match(drift, /0%, 100% \{ transform: translate3d\(0, 0, 0\) rotate\(0deg\)/)
  assert.ok(drift.includes('50% { transform: translate3d(calc(-1200% / 548), calc(-1200% / 472), 0) rotate(-.8deg)'))
  assert.ok(bubbles.includes('0%, 100% { opacity: .18; transform: translate3d(0, calc(1400% / 472), 0)'))
  assert.ok(bubbles.includes('50% { opacity: .88; transform: translate3d(calc(-400% / 548), calc(-2800% / 472), 0)'))
})

test('macOS package creates and verifies a drag-to-Applications DMG', () => {
  const script = fs.readFileSync(path.resolve(__dirname, '../scripts/package-mac.mjs'), 'utf8')
  assert.match(script, /DSH\.Tunnel-\$\{packageJson\.version\}-macos-\$\{architecture\}/)
  assert.match(script, /fs\.symlink\('\/Applications'/)
  assert.match(script, /'create',[\s\S]*'-fs', 'HFS\+'/)
  assert.match(script, /configureDmgWindow\(\)/)
  assert.match(script, /'convert',[\s\S]*'-format', 'UDZO'/)
  assert.match(script, /'verify', dmgPath/)
  assert.match(script, /'attach',[\s\S]*'-readonly'/)
  assert.match(script, /codesign[\s\S]*mountDirectory/)
  assert.match(script, /sha256\(dmgPath\)/)
  assert.match(script, /\.sha256/)
})


test('Safari 15 retains paint, keyboard focus and dialog controls', () => {
  const before = css.split('@supports (color: color-mix')
  assert.ok(before.length > 1)
  for (const [i, section] of before.entries()) {
    if (!i) continue
    const block = section.substring(section.indexOf('{') + 1).split('}')[0]
    const [selector, rules] = block.split('{')
    const previous = before[i-1].trim().split('}').at(-2)
    assert.ok(previous.includes(selector.trim()))
    for (const property of rules.matchAll(/([a-z-]+):[^;]*color-mix/g)) {
      assert.ok(previous.includes(property[1] + ':'))
    }
  }
  assert.equal(css.match(/-webkit-backdrop-filter:/g).length, css.match(/(?<!-)backdrop-filter:/g).length)
  assert.doesNotMatch(css, /:has\(/)
  assert.match(css, /\.theme-option\.selected/)
  const fallback = fs.readFileSync(path.join(projectRoot,'ui/dialog.js'),'utf8')
  assert.match(fallback, /dialog\.showModal =/)
  assert.match(fallback, /Escape/)
  assert.match(fallback, /shiftKey/)
})

test('WebView2 samples the original CSS easing at exact quarter cycles without a frame loop', () => {
  const script = fs.readFileSync(path.join(projectRoot, 'ui/whale-motion.js'), 'utf8')
  const run = chrome => {
    let listener
    const element = {
      addEventListener(name, cb) { assert.equal(name, 'animationstart'); listener = cb },
    }
    const context = { window: { chrome }, document: { querySelector: () => element } }
    require('node:vm').runInNewContext(script, context)
    return listener
  }
  assert.equal(run(undefined), undefined)
  const start = run({webview:{}})
  for (const [name, duration] of [['whale-drift', 14000], ['whale-bubbles', 10000]]) {
    let timing
    const effect = {
      getComputedTiming: () => ({ duration }),
      updateTiming(update) { timing = update },
    }
    const target = { getAnimations: () => [{ animationName: name, effect }] }
    start({ target, animationName: 'unrelated' })
    assert.equal(timing, undefined)
    start({ target, animationName: name })
    assert.deepEqual(Object.keys(timing).sort(), ['easing', 'iterationStart'])
    const samples = Number(timing.easing.match(/^steps\((\d+), end\)$/)[1])
    const sample = t => Math.floor((t + timing.iterationStart) * samples) / samples
    for (const t of [0, .25, .5, .75, 1]) assert.equal(sample(t), t)
    // Maximum speed of the fastest point on the bubble curve, <12 CSS px/s.
    for (let ms = 0; ms <= duration; ms += 7) {
      assert.ok(Math.abs(sample(ms / duration) * duration - ms) * .012 <= .75 + 1e-9)
    }
    start({ target: { getAnimations: () => [] }, animationName: name })
  }
})
