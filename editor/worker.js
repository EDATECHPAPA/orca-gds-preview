import init, { compile_layout_scene } from './pkg/gds_preview_wasm.js'

let ready = null
function ensureWasm() {
  if (!ready) ready = init()
  return ready
}

self.onmessage = async (event) => {
  const { id, bytes, fileType } = event.data
  try {
    await ensureWasm()
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    self.postMessage({ id, ok: false, kind: 'initialization', error: message })
    return
  }
  try {
    const packed = compile_layout_scene(new Uint8Array(bytes), fileType)
    const buffer = packed.buffer.slice(packed.byteOffset, packed.byteOffset + packed.byteLength)
    self.postMessage({ id, ok: true, buffer }, [buffer])
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    self.postMessage({ id, ok: false, kind: 'parse', error: message })
  }
}
