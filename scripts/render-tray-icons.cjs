const fs = require('node:fs')
const path = require('node:path')
const sharp = require('sharp')

const dir = path.resolve(__dirname, '..', 'resources')
const source = fs.readFileSync(path.join(dir, 'app-icon.svg'), 'utf8')
const whale = source.match(/<path d="([^"]+)"\/>/)?.[1]
if (!whale) throw new Error('Whale path not found in app-icon.svg')
const svg = Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 66 512 380" width="36" height="32"><path d="${whale}"/></svg>`)
Promise.all([1, 2].map(scale =>
  sharp(svg).resize(18 * scale, 16 * scale).png()
    .toFile(path.join(dir, scale === 1 ? 'trayTemplate.png' : 'trayTemplate@2x.png'))
)).catch(error => { console.error(error); process.exitCode = 1 })
