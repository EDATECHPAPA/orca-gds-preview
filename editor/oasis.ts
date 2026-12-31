import type { Element, Layout, Point } from './gds'

// Decoder for the uncompressed rectangle subset. Unsupported records fail closed.
export function parseOasis(bytes: Uint8Array): Layout {
  const magic = new TextEncoder().encode('%SEMI-OASIS\r\n')
  if (bytes.length < magic.length || magic.some((b, i) => bytes[i] !== b)) throw new Error('Invalid OASIS magic.')
  let p = magic.length
  const byte = () => { if (p >= bytes.length) throw new Error('Truncated OASIS file.'); return bytes[p++] }
  const uint = () => { let n=0, f=1, b=0; do { b=byte(); n+=(b&127)*f; f*=128; if (!Number.isSafeInteger(n) || f>2**56) throw new Error('OASIS integer overflow.') } while(b&128); return n }
  const sint = () => { const n=uint(); return (n&1 ? -1 : 1)*Math.floor(n/2) }
  const string = () => { const n=uint(); if(n>bytes.length-p) throw new Error('Truncated OASIS string.'); const v=new TextDecoder().decode(bytes.subarray(p,p+n)); p+=n; return v }
  const real = () => { const t=byte(); if(t<2) return (t ? -1:1)*uint(); if(t<4) {const d=uint(); if(!d) throw new Error('Invalid OASIS real.'); return (t===3?-1:1)/d} if(t<6) {const n=uint(), d=uint(); if(!d) throw new Error('Invalid OASIS real.'); return (t===5?-1:1)*n/d} if(t===6 || t===7) { const n=t===6?4:8; if(p+n>bytes.length) throw new Error('Truncated OASIS real.'); const v=new DataView(bytes.buffer,bytes.byteOffset+p,n); p+=n; return t===6?v.getFloat32(0,true):v.getFloat64(0,true) } throw new Error('Invalid OASIS real type.') }
  const elem = (kind:string):Element => ({kind,layer:0,datatype:0,xy:[],width:0,name:'',text:'',reflect:false,mag:1,angle:0,cols:1,rows:1,absoluteMag:false,absoluteAngle:false,pathType:0,beginExt:0,endExt:0})
  if(byte()!==1 || string()!=='1.0') throw new Error('Invalid OASIS START.')
  const unit=real(), flag=uint(); if(!Number.isFinite(unit)||unit<=0||flag>1) throw new Error('Invalid OASIS START unit or offsets.')
  const offsets=()=>{for(let i=0;i<6;i++) {if(uint()>1) throw new Error('Invalid OASIS table flag.'); uint()}}
  if(!flag) offsets()
  const cells = new Map<string,Element[]>(), names=new Map<number,string>(), texts=new Map<number,string>()
  const refs: { e:Element, id:number, text:boolean }[]=[]
  const cellRefs: { id:number, elements:Element[] }[]=[]
  let cell:Element[]|null=null, implicit=0, implicitText=0, layer=0,datatype=0,w=0,h=0,x=0,y=0,absolute=true, ended=false
  while(p<bytes.length) {
    const start=p, id=byte()
    if(id===0) continue
    if(id===2) {
      if(flag) offsets(); const padding=uint(); if(p+padding>bytes.length) throw new Error('Truncated OASIS END.'); p+=padding
      const scheme=uint(), end=p
      if(scheme===1||scheme===2) {
        if(p+4>bytes.length) throw new Error('Truncated OASIS signature.')
        const expected=new DataView(bytes.buffer,bytes.byteOffset+p,4).getUint32(0,true); p+=4
        let value=scheme===1?0xffffffff:0
        for(let i=magic.length;i<end;i++) { value=scheme===2?(value+bytes[i])>>>0:(value^bytes[i])>>>0; if(scheme===1) for(let j=0;j<8;j++) value=((value>>>1)^((value&1)?0xedb88320:0))>>>0 }
        if(scheme===1) value=(~value)>>>0
        if(value!==expected) throw new Error('OASIS signature mismatch.')
      } else if(scheme!==0) throw new Error('Invalid OASIS validation scheme.')
      if(p-start!==256||p!==bytes.length) throw new Error('Invalid OASIS END length or trailing bytes.')
      ended=true; break
    }
    if(id===3||id===4||id===5||id===6) { const s=string(), ref=(id===4||id===6)?uint():(id===3?implicit++:implicitText++); (id<=4?names:texts).set(ref,s); continue }
    if(id===13||id===14) { cell=[]; x=0;y=0;absolute=true; if(id===13) cellRefs.push({id:uint(),elements:cell}); else {const name=string(); if(cells.has(name)) throw new Error('Duplicate OASIS cell.'); cells.set(name,cell)} continue }
    if(id===15||id===16) {absolute=id===15;continue}
    if(!cell) throw new Error('OASIS geometry outside cell.')
    if(id===20) {
      const info=byte(); if(info&1) layer=uint(); if(info&2) datatype=uint(); if(info&64) w=uint(); if(info&32) h=uint(); if(info&16) {const v=sint();x=absolute?v:x+v} if(info&8) {const v=sint();y=absolute?v:y+v}
      if(info&4) throw new Error('Unsupported OASIS rectangle repetition.')
      const height=info&128?w:h; if(!w||!height) throw new Error('Invalid OASIS rectangle.')
      const e=elem('boundary'); e.layer=layer;e.datatype=datatype;e.xy=[[x,y],[x+w,y],[x+w,y+height],[x,y+height],[x,y]];cell.push(e);continue
    }
    throw new Error(`Unsupported OASIS record ${id}.`)
  }
  if(!ended) throw new Error('Missing OASIS END.')
  for(const c of cellRefs) {const name=names.get(c.id);if(!name||cells.has(name)) throw new Error('Unresolved or duplicate OASIS cell.'); cells.set(name,c.elements)}
  for(const ref of refs) {const name=(ref.text?texts:names).get(ref.id);if(name===undefined) throw new Error('Unresolved OASIS reference.');if(ref.text) ref.e.text=name; else ref.e.name=name}
  if(!cells.size) throw new Error('OASIS has no cells.')
  const layers=new Set<string>(); for(const list of cells.values()) for(const e of list) layers.add(`${e.layer}:${e.datatype}`)
  return {cells,layers:[...layers].sort((a,b)=>{const [x,y]=a.split(':').map(Number),[u,v]=b.split(':').map(Number);return x-u||y-v}),top:cells.keys().next().value!,units:[1/unit,1e-6/unit]}
}
