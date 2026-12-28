const encoder = new TextEncoder()
const decoder = new TextDecoder('utf-8', { fatal: true })

export const INVALID_RECORD = Symbol('invalid record')

export class Link {
  constructor(port) {
    this.port = port
    this.reader = port.readable.getReader()
    this.writer = port.writable.getWriter()
  }

  async close() {
    if (this.closed) return
    this.closed = true
    await Promise.allSettled([this.reader.cancel(), this.writer.abort()])
    this.reader.releaseLock()
    this.writer.releaseLock()
    await this.port.close()
  }

  async request(...fields) {
    if (this.closed || this.busy) throw Error('Link unavailable')
    const data = encoder.encode(['IP1', ...fields].join('\t') + '\n')
    if (data.length > 769 || fields.some(f => /[\t\r\n]/.test(f))) throw Error('Invalid field')
    this.busy = true
    let timer
    try {
      const result = await Promise.race([
        this.exchange(data, fields[0]),
        new Promise((_, reject) => {
          timer = setTimeout(() => reject(Error('Device timed out. Reconnect and verify settings.')), 5000)
        })
      ])
      return result
    } catch (error) {
      await this.close()
      throw error
    } finally {
      clearTimeout(timer)
      this.busy = false
    }
  }

  async exchange(data, command) {
    await this.writer.write(data)
    const line = []
    for (;;) {
      const { value, done } = await this.reader.read()
      if (done) throw Error('USB disconnected')
      for (const byte of value) {
        if (byte !== 10) {
          if (line.length >= 768) throw Error('Response too long')
          line.push(byte)
          continue
        }
        // Ignore reset chatter before a protocol response.
        if (line[0] !== 73 || line[1] !== 80 || line[2] !== 49 || line[3] !== 9) {
          line.length = 0
          continue
        }
        const [, kind, ...fields] = decoder.decode(Uint8Array.from(line)).split('\t')
        if (kind === 'ERR') {
          if (command === 'READ' && fields.length === 1 && fields[0] === 'RECORD') return [INVALID_RECORD]
          const code = ['FRAME','FLASH','FUTURE','RECORD','INVALID','LOCKED','VERSION','COMMAND'].includes(fields[0]) ? fields[0] : 'UNKNOWN'
          throw Error('Device rejected request (' + code + ')')
        }
        return [kind, ...fields]
      }
    }
  }

  async enter() {
    const [ok, name, version, capabilities] = await this.request('ENTER')
    if (ok !== 'OK' || name !== 'Inkpanel' || !/^\d+\.\d+\.\d+$/.test(version) ||
        capabilities !== 'READ,SAVE,UPDATE,RESET,EXIT') throw Error('Unsupported device')
    return version
  }

  async read() {
    const [kind, ...fields] = await this.request('READ')
    if (kind === INVALID_RECORD) return INVALID_RECORD
    if (kind === 'EMPTY' && !fields.length) return null
    if (kind !== 'DATA' || fields.length !== (fields[5] === '2' ? 9 : 8)) throw Error('Invalid settings response')
    return fields
  }

  async ack(...fields) {
    const response = await this.request(...fields)
    if (response.length !== 1 || response[0] !== 'OK') throw Error('Missing acknowledgement')
  }

  async save(fields, action, password) {
    await this.ack('SAVE', ...fields, action, action === 'replace' ? password : '')
    const saved = await this.read()
    if (!saved || saved.length !== fields.length || !fields.every((v,i) => saved[i] === v)) throw Error('Readback mismatch')
  }
}
