const test = require('node:test')
const assert = require('node:assert/strict')
const { userMessage } = require('../ui/user-message.js')

test('removes the Electron IPC prefix from a safe user-facing message', () => {
  const error = new Error("Error invoking remote method 'tunnels:start': 本地端口 13080 已被占用，请换一个端口")
  assert.equal(userMessage(error), '本地端口 13080 已被占用，请换一个端口')
})

test('does not expose an unknown internal error', () => {
  const error = new Error('unexpected internal detail')
  assert.equal(userMessage(error, '连接失败，请检查设置'), '连接失败，请检查设置')
})

test('does not expose an internal error merely because it is written in Chinese', () => {
  const error = new Error("Error invoking remote method 'internal': 请求来源不受信任")
  assert.equal(userMessage(error, '操作失败'), '操作失败')
})

test('preserves safe messages that begin with SSH instead of truncating them', () => {
  assert.equal(userMessage(new Error('SSH 认证失败')), 'SSH 认证失败')
  assert.equal(userMessage(new Error('SSH 用户太长')), 'SSH 用户太长')
  assert.equal(userMessage(new Error('无法解析 SSH 主机配置')), '无法解析 SSH 主机配置')
  assert.equal(userMessage(new Error('读取 SSH 主机配置超时')), '读取 SSH 主机配置超时')
})

test('covers actual local DSH and port errors with and without an IPC wrapper', () => {
  const messages = [
    '本地端口 3080 已被其他程序占用',
    'DSH 停止失败',
    'DSH Web 配置初始化失败',
    '请先断开连接，再修改连接设置',
    'DSH 下载失败，请检查网络连接',
    '未找到 npx，请先安装 Node.js',
    '请先停止本机 DSH，再修改启动命令',
    'DSH 启动命令的引号没有闭合',
    '配套插件安装包格式不正确',
  ]
  for (const message of messages) {
    assert.equal(userMessage(new Error(message)), message)
    assert.equal(
      userMessage(new Error(`Error invoking remote method 'test': Error: ${message}`)),
      message,
    )
  }
})

test('bridge message shape and public key verification guidance', () => {
  const message = '公钥已写入，但 SSH 公钥登录验证失败。Windows 管理员请检查 administrators_authorized_keys。'
  assert.equal(userMessage({ kind: 'user', message }), message)
  assert.equal(userMessage({ kind: 'internal' }, 'fallback'), 'fallback')
})
