// Fake local CLI / system SSH. Only listens on an ephemeral test port.
const fs = require('node:fs')
const http = require('node:http')
const { spawn } = require('node:child_process')
const args = process.argv.slice(2)
const mode = args.shift()
const flag = name => args[args.indexOf(name) + 1]
if (args.includes('--version')) { console.log('0.2.2-rc.5'); process.exit(0) }
if (args.includes('--dump-config')) {
  if (mode === 'denied') { console.log('EACCES'); process.exit(1) }
  const dir = require('node:path').join(process.env.DSH_HOME, 'profiles', flag('--profile'))
  fs.mkdirSync(dir, {recursive:true})
  fs.writeFileSync(dir + '/package.json', '{}')
  process.exit(0)
}
if (mode === 'network') { console.error('npm ENOTFOUND private'); process.exit(1) }
const forward = args.includes('-L')
const port = Number(forward ? flag('-L').split(':')[1] : flag('--port'))
const value = 'fixture-only-not-a-secret-123'
if (['tree','early','crash','waiting'].includes(mode)) {
  const child = spawn(process.execPath,[__filename,mode === 'waiting' ? 'stall' : 'descendant','--port',String(port)],{stdio:'ignore'})
  fs.writeFileSync('child.pid',String(child.pid))
  process.on('SIGTERM',()=>{ if (mode==='early') process.exit(0) })
  if (mode==='crash') setTimeout(()=>process.exit(2),900)
  setInterval(()=>{},1000)
} else if (mode==='stall') {
  process.on('SIGTERM',()=>{}); setInterval(()=>{},1000)
} else if (args.at(-1)==='-') {
  let script=''
  process.stdin.on('data', chunk=>{script+=chunk})
  process.stdin.on('end',()=>{
    if (mode==='slow') return setInterval(()=>{},1000)
    const p=Number(script.match(/web-auth-(\d+)/)[1])
    if(mode==='refresh' && !fs.existsSync('read')){fs.writeFileSync('read','first');return}
    if(mode==='refresh') { fs.writeFileSync('read','second') }
    if(mode==='unavailable')return
    setTimeout(()=>console.log(JSON.stringify({version:1,port:p,url:'http://127.0.0.1:'+p+'/?token='+value})),mode==='refresh'?500:0)
  })
} else {
  const auth = ['auth','refresh','unavailable'].includes(mode)
  if (mode==='descendant'||mode==='unready') process.on('SIGTERM',()=>{})
  if (!forward && auth) console.log('dsh web: http://127.0.0.1:'+port+'/?token='+value)
  http.createServer((req,res)=>{
    if (mode==='unready'){res.writeHead(503);return res.end()}
    if (auth && req.url.includes(value)) {res.writeHead(303,{location:'./','set-cookie':'s=ok'});return res.end()}
    if (auth && req.headers.cookie!=='s=ok'){res.writeHead(401);return res.end('dsh web authentication required; reopen the URL printed by dsh web.')}
    res.end('<title>DeepSeek Harness</title>')
  }).listen(port,'127.0.0.1')
}
