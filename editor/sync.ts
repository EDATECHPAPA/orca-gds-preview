import { parseLayout, type Layout } from './gds'
export type Preview = { layout?: Layout; bytes?: Uint8Array; fileType?: string; error?: string }
export function decode(content: {kind:'bytes';bytes:ArrayBuffer} | {kind:'text';text:string}, fileType?: string): Preview {
  try {
    if(content.kind !== 'bytes') throw new Error('Expected a binary GDS document.')
    const bytes = new Uint8Array(content.bytes)
    return {layout:parseLayout(bytes, fileType), bytes, ...(fileType ? { fileType } : {})}
  }
  catch(error) { return {error:error instanceof Error?error.message:String(error)} }
}
export function decodeRaw(content: {kind:'bytes';bytes:ArrayBuffer} | {kind:'text';text:string}, fileType?: string): Preview {
  if(content.kind !== 'bytes') return {error:'Expected a binary GDS document.'}
  return {bytes:new Uint8Array(content.bytes), ...(fileType ? { fileType } : {})}
}
export async function start(options?: { deferParse?: boolean }) {
  const docApi = orca.document!
  let fileType: string | undefined
  try {
    fileType = (await docApi.get()).fileType
  } catch {
    fileType = undefined
  }
  return docApi.session<Preview>({
    decode: options?.deferParse
      ? content => decodeRaw(content, fileType)
      : content => decode(content, fileType),
    encode: () => { throw new Error('GDS Preview is read-only.') }
  })
}
