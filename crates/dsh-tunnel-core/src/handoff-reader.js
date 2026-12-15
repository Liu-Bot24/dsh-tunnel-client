const fs = require('node:fs')
const path = require('node:path')
const file = path.join(require('node:os').homedir(), '.dsh-tunnel', 'web-auth-__PORT__.json')
try {
  const info = fs.lstatSync(file)
  if (!info.isFile() || info.size > 4096) process.exit(2)
  process.stdout.write(fs.readFileSync(file))
} catch (error) { process.exit(error.code === 'ENOENT' ? 0 : 1) }
