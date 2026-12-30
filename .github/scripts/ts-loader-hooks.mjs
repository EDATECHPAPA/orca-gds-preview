import { existsSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const ORCA_TESTING_URL = 'orca-ci:testing'

const ORCA_TESTING_SOURCE = `
import assert from 'node:assert/strict'
import { test, describe, beforeEach, afterEach } from 'node:test'

export { assert, test, describe, beforeEach, afterEach }

function toArrayBuffer(data) {
  if (data instanceof ArrayBuffer) return data.slice(0)
  if (ArrayBuffer.isView(data)) {
    return data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength)
  }
  throw new Error('Expected ArrayBuffer or TypedArray')
}

export function mockEditorHost(file, options = {}) {
  let version = 1
  let currentBytes = file && 'bytes' in file ? new Uint8Array(toArrayBuffer(file.bytes)) : undefined
  let currentText = file && 'text' in file ? file.text : undefined
  const edits = []
  const sessions = new Set()

  const currentContent = () =>
    currentBytes !== undefined
      ? { kind: 'bytes', bytes: toArrayBuffer(currentBytes) }
      : { kind: 'text', text: currentText ?? '' }

  const orcaApi = {
    document: {
      async get() {
        return {
          version,
          content: currentContent(),
          ...(options.fileType !== undefined ? { fileType: options.fileType } : {}),
        }
      },
      async session({ decode }) {
        const listeners = new Set()
        const state = {
          value: decode(currentContent()),
          onReplace(fn) {
            listeners.add(fn)
            return () => listeners.delete(fn)
          },
          dispose() {
            listeners.clear()
            sessions.delete(entry)
          },
        }
        const entry = {
          apply(content) {
            state.value = decode(content)
            for (const fn of listeners) fn(state.value)
          },
        }
        sessions.add(entry)
        return state
      },
    },
  }

  globalThis.orca = orcaApi

  return {
    orca: orcaApi,
    get text() { return currentText },
    get bytes() { return currentBytes },
    get version() { return version },
    edits,
    replace(next) {
      version += 1
      if (typeof next === 'string') {
        currentText = next
        currentBytes = undefined
      } else {
        currentBytes = new Uint8Array(toArrayBuffer(next))
        currentText = undefined
      }
      const content = currentContent()
      for (const entry of sessions) entry.apply(content)
    },
    async flush() {},
    setTheme() {},
    dispose() {
      sessions.clear()
      if (globalThis.orca === orcaApi) delete globalThis.orca
    },
  }
}
`

export async function resolve(specifier, context, nextResolve) {
  if (specifier === 'orca/testing') {
    return { shortCircuit: true, url: ORCA_TESTING_URL }
  }
  if ((specifier.startsWith('./') || specifier.startsWith('../')) && context.parentURL) {
    const hasKnownExt = /\.(?:[cm]?js|[cm]?ts|tsx|jsx|json|wasm)$/.test(specifier)
    if (!hasKnownExt) {
      const candidate = new URL(`${specifier}.ts`, context.parentURL)
      if (existsSync(fileURLToPath(candidate))) {
        return nextResolve(candidate.href, context)
      }
    }
  }
  return nextResolve(specifier, context)
}

export async function load(url, context, nextLoad) {
  if (url === ORCA_TESTING_URL) {
    return {
      shortCircuit: true,
      format: 'module',
      source: ORCA_TESTING_SOURCE,
    }
  }
  return nextLoad(url, context)
}
