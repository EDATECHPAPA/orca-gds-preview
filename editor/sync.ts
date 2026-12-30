import { parseGds, type Layout } from './gds'
export type Preview = { layout?: Layout; error?: string }
export function decode(content: {kind:'bytes';bytes:ArrayBuffer} | {kind:'text';text:string}): Preview {
  try { if(content.kind !== 'bytes') throw new Error('Expected a binary GDS document.'); return {layout:parseGds(content.bytes)} }
  catch(error) { return {error:error instanceof Error?error.message:String(error)} }
}
export function start() {
  return orca.document.session<Preview>({decode, encode: () => { throw new Error('GDS Preview is read-only.') }})
}
