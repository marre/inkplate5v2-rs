import test from 'node:test'
import assert from 'node:assert/strict'
import { Link } from '../site/serial.mjs'

function mock(answer) {
  let rx
  const readable = new ReadableStream({ start(c) { rx = c } })
  const writable = new WritableStream({
    write(bytes) {
      const command = new TextDecoder().decode(bytes)
      assert.ok(command.startsWith('IP1\t') && command.endsWith('\n'))
      const reply = answer(command.slice(4,-1).split('\t'))
      for (const b of new TextEncoder().encode(reply)) rx.enqueue(Uint8Array.of(b))
    }
  })
  return { readable, writable, open() {}, close() {} }
}
test('page negotiates, verifies, clears secrets, requires reset confirmation and exits', async () => {
  const elements = {}
  const get = id => elements[id] ??= { value: '' }
  const form = { reset() {} }
  globalThis.document = { getElementById:get, querySelector:()=>form }
  globalThis.window = { addEventListener() {} }
  let saved, resets = 0, invalid = true
  const port = mock(([cmd,...values]) => {
    if (cmd === 'ENTER') return 'boot\nIP1\tOK\tInkpanel\t0.1.0\tREAD,SAVE,UPDATE,RESET,EXIT\n'
    if (cmd === 'READ' && invalid) return 'IP1\tERR\tRECORD\n'
    if (cmd === 'READ') return saved ? 'IP1\tDATA\t'+saved.join('\t')+'\n' : 'IP1\tEMPTY\n'
    if (cmd === 'SAVE') {
      saved = values.slice(0,-2)
      if (saved[5] === '2') {
        assert.deepEqual(values.slice(-2), ['keep',''])
        return 'IP1\tOK\n'
      }
      assert.deepEqual(values.slice(8), ['replace','test-only'])
    }
    if (cmd === 'RESET') { assert.deepEqual(values,['ERASE']); resets++; invalid = false; saved = null }
    return 'IP1\tOK\n'
  })
  Object.defineProperty(globalThis,'navigator',{configurable:true,value:{serial:{requestPort:()=>port,addEventListener(){}}}})
  await import('../site/app.mjs')
  await get('connect').onclick()
  assert.match(get('device').textContent,/Connected/)
  assert.equal(get('settings').disabled,true)
  assert.equal(get('reset').disabled,false)
  globalThis.confirm=()=>true
  await get('reset').onclick()
  assert.equal(get('settings').disabled,false)
  assert.equal(resets,1)
  resets=0
  for (const [id,value] of Object.entries({ssid:'house',security:'1',url:'https://example.org/a',time:'06:00',interval:'60',mode:'0',action:'replace',password:'test-only'})) get(id).value=value
  await form.onsubmit({preventDefault(){}})
  assert.equal(get('status').textContent,'Saved and verified.')
  assert.equal(get('password').value,'')
  get('mode').value='2'
  get('mode').onchange()
  assert.equal(get('times').disabled,false)
  get('times').value='07:05,07:05'
  await form.onsubmit({preventDefault(){}})
  assert.match(get('status').textContent,/distinct/)
  get('times').value='20:05, 05:05, 07:05'
  await form.onsubmit({preventDefault(){}})
  assert.equal(saved[8],'05:05,07:05,20:05')
  assert.equal(get('times').value,'05:05, 07:05, 20:05')
  assert.equal(get('status').textContent,'Saved and verified.')
  globalThis.confirm=()=>false
  await get('reset').onclick()
  assert.equal(resets,0)
  globalThis.confirm=()=>true
  await get('reset').onclick()
  assert.equal(resets,1)
  await get('disconnect').onclick()
  assert.equal(get('device').textContent,'Disconnected')
})
test('keep omits secret and rejects mismatched readback', async () => {
  const link = new Link(mock(([cmd,...values])=>{
    assert.ok(!values.includes('hidden'))
    return cmd==='SAVE'?'IP1\tOK\n':'IP1\tEMPTY\n'
  }))
  await assert.rejects(link.save(['ssid'],'keep','hidden'),/mismatch/)
  await link.close()
})
test('oversize and unexpected devices rejected',async()=>{
  for (const reply of ['x'.repeat(769),'IP1\tOK\tUnknown\n']) {
    const link=new Link(mock(()=>reply))
    await assert.rejects(link.enter())
    await link.close()
  }
})
test('future revision closes the link and cannot enter recovery',async()=>{
  const link=new Link(mock(()=>'IP1\tERR\tFUTURE\n'))
  await assert.rejects(link.read(),/FUTURE/)
  await assert.rejects(link.ack('RESET','ERASE'),/unavailable/)
})
