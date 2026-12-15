const test = require('node:test')
const assert = require('node:assert/strict')
const { userMessage } = require('../ui/user-message.js')

function makeRng(seed) {
  let state = BigInt(seed || 1)
  const mask = (1n << 64n) - 1n
  return {
    next() {
      state ^= (state << 13n) & mask
      state ^= state >> 7n
      state ^= (state << 17n) & mask
      return Number(state & 0xffffffffn)
    },
    int(lo, hi) {
      return lo + (this.next() % (hi - lo))
    },
    str(alphabet, len) {
      let out = ''
      for (let i = 0; i < len; i++) out += alphabet[this.int(0, alphabet.length)]
      return out
    },
  }
}

// Bug 26: Only whitelisted messages are shown to users; any other error string
// (including arbitrary Chinese text, IPC-wrapped internals, or mutated safe strings)
// is replaced by the operation's generic fallback.
test('prop_bug_26: userMessage rejects non-whitelisted strings and accepts whitelisted patterns', () => {
  const rng = makeRng(0x26262026)
  const ascii = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 _-:/.'
  const chinese = '内部错误堆栈路径密钥主机端口失败重试连接配置异常权限未知'
  const safeBase = [
    'DSH 启动失败',
    'SSH 认证失败',
    '主机标识重复',
    '本机未安装 DSH',
    '请先停止本机 DSH，再安装配套插件',
  ]

  for (let i = 0; i < 200; i++) {
    const fallback = `通用失败提示-${i}`
    let raw
    if (i % 4 === 0) {
      raw = rng.str(ascii, rng.int(1, 60))
    } else if (i % 4 === 1) {
      raw = `内部详情：${rng.str(chinese, rng.int(4, 24))}`
    } else if (i % 4 === 2) {
      const base = safeBase[i % safeBase.length]
      raw = `${base}：${rng.str(ascii, rng.int(3, 18))}`
    } else {
      raw = `Error invoking remote method 'op:${i}': ${rng.str(ascii, rng.int(5, 30))}`
    }
    assert.equal(userMessage(new Error(raw), fallback), fallback, `leaked: ${raw}`)
    assert.equal(userMessage({ message: raw }, fallback), fallback, `leaked obj: ${raw}`)
  }

  for (let i = 0; i < 100; i++) {
    const port = rng.int(1, 65536)
    const fallback = `fallback-${i}`
    for (const msg of [
      `本地端口 ${port} 已被其他程序占用`,
      `本地端口 ${port} 已被占用，请换一个端口`,
      `本地端口 ${port} 已分配给其他主机`,
    ]) {
      assert.equal(userMessage(new Error(msg), fallback), msg)
      assert.equal(
        userMessage(new Error(`Error invoking remote method 'tunnels:start': ${msg}`), fallback),
        msg,
      )
    }
  }
})
