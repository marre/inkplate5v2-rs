import { Link, INVALID_RECORD } from './serial.mjs'

const el = id => document.getElementById(id)
const form = document.querySelector('form')
const status = message => { el('status').textContent = message }
const value = id => el(id).value
let link, busy, idle, recovery = false
const supported = !!navigator.serial
if (!supported) status('Web Serial is unavailable. Use desktop Chrome or Edge over HTTPS. iOS Safari is unsupported.')

function controls() {
  el('connect').disabled = busy || !!link || !supported
  el('disconnect').disabled = el('reset').disabled = busy || !link
  el('settings').disabled = busy || !link || recovery
  el('password').disabled = value('action') !== 'replace'
  el('password').required = !el('password').disabled
  el('time').disabled = value('mode') !== '0'
  el('interval').disabled = value('mode') !== '1'
  el('timesLabel').hidden = el('times').disabled = value('mode') !== '2'
}
function clearSecret() {
  el('password').value = ''
  el('action').value = 'keep'
}
function display(fields) {
  form.reset()
  if (!fields) return
  const [ssid,security,url,tag,enabled,mode,minute,interval,times = ''] = fields
  el('times').value = times.split(',').join(', ')
  for (const [id,v] of Object.entries({ssid,security,url,tag,mode,interval})) el(id).value = v
  el('enabled').checked = enabled === '1'
  el('time').value = [Math.floor(minute/60), minute%60].map(n => String(n).padStart(2,'0')).join(':')
}
function settings() {
  const size = field => new TextEncoder().encode(value(field)).length
  const [h,m] = value('time').split(':').map(Number)
  const minutes = h * 60 + m
  const interval = Number(value('interval'))
  if (!size('ssid') || size('ssid') > 32 || size('tag') > 64 || size('url') > 160 ||
      !/^https:\/\/[a-z\d.-]+(:\d+)?\/[^\s#\\]*$/i.test(value('url')) ||
      !Number.isInteger(minutes) || minutes < 0 || minutes >= 1440 ||
      !Number.isInteger(interval) || interval < 1 || interval > 1440 ||
      (value('action') === 'replace' && !/^[ -~]{8,63}$/.test(value('password'))) ||
      (value('action') === 'clear' && value('security') !== '0')) {
    throw Error('Check network, HTTPS address, password and schedule.')
  }
  const fields = [value('ssid'),value('security'),value('url'),value('tag'),el('enabled').checked?'1':'0',value('mode'),String(minutes),String(interval)]
  if (value('mode') === '2') {
    const times = value('times').split(',').map(t => t.trim()).sort()
    if (times.length > 12 || times.some(t => !/^([01]\d|2[0-3]):[0-5]\d$/.test(t)) ||
        new Set(times).size !== times.length) throw Error('Enter 1–12 distinct times such as 05:05, 16:05.')
    fields.push(times.join(','))
  }
  return fields
}

async function disconnect() {
  clearTimeout(idle)
  clearSecret()
  form.reset()
  const old = link
  recovery = false
  link = undefined
  el('device').textContent = 'Disconnected'
  controls()
  await old?.close()
}
async function run(operation) {
  if (busy) return
  busy = true
  clearTimeout(idle)
  controls()
  status('Working…')
  try {
    status(await operation())
  } catch (error) {
    status(error.message)
    await disconnect().catch(() => {})
  } finally {
    clearSecret()
    busy = false
    controls()
    if (link) idle = setTimeout(() => run(exit), 110000)
  }
}
async function exit() {
  await link.ack('EXIT')
  await disconnect()
  return 'Session ended.'
}

el('connect').onclick = () => run(async () => {
  const port = await navigator.serial.requestPort()
  await port.open({ baudRate: 115200, flowControl: 'none' })
  link = new Link(port)
  const version = await link.enter()
  el('device').textContent = 'Inkpanel ' + version + ' · IP1 · Connected'
  const fields = await link.read()
  recovery = fields === INVALID_RECORD
  if (recovery) return 'Unreadable settings. Only a confirmed factory reset is available.'
  display(fields)
  return fields ? 'Settings loaded.' : 'No settings saved.'
})
el('disconnect').onclick = () => run(exit)
el('mode').onchange = controls
el('action').onchange = () => { el('password').value = ''; controls() }
form.onsubmit = event => {
  event.preventDefault()
  let fields
  try { fields = settings() } catch (e) { clearSecret(); controls(); status(e.message); return }
  return run(async () => {
    await link.save(fields, value('action'), value('password'))
    display(fields)
    return 'Saved and verified.'
  })
}
el('reset').onclick = () => {
  if (!confirm('Erase all saved settings and Wi-Fi credentials on this device?')) return
  return run(async () => {
    await link.ack('RESET','ERASE')
    if (await link.read() !== null) throw Error('Reset verification failed')
    recovery = false
    display(null)
    return 'Settings erased and verified.'
  })
}
el('update').onclick = () => run(async () => {
  await link.ack('UPDATE')
  await disconnect()
  return 'Update requested using saved settings. USB session ended.'
})
navigator.serial?.addEventListener('disconnect', event => {
  if (link && event.target === link.port) {
    status('USB disconnected.')
    disconnect().catch(() => {})
  }
})
window.addEventListener('pagehide', () => disconnect().catch(() => {}))
controls()
