export type Point = [number, number]
export type Element = { kind: string; layer: number; datatype: number; xy: Point[]; width: number; name: string; text: string; reflect: boolean; mag: number; angle: number; cols: number; rows: number; absoluteMag: boolean; absoluteAngle: boolean; pathType: number; beginExt: number; endExt: number }
export type Layout = { cells: Map<string, Element[]>; layers: string[]; top: string; units: number[] }
const kinds: Record<number, string> = {8:'boundary', 9:'path', 10:'sref', 11:'aref', 12:'text', 45:'box', 21:'node'}
const fresh = (kind: string): Element => ({kind, layer:0, datatype:0, xy:[], width:0, name:'', text:'', reflect:false, mag:1, angle:0, cols:1, rows:1, absoluteMag:false, absoluteAngle:false, pathType:0, beginExt:0, endExt:0})
function real8(v: DataView, p: number): number {
  const first = v.getUint8(p); let mantissa = 0
  for (let i = 1; i < 8; i++) mantissa += v.getUint8(p+i) / 256 ** i
  return (first & 128 ? -1 : 1) * mantissa * 16 ** ((first & 127) - 64)
}
export function parseGds(input: ArrayBuffer | Uint8Array): Layout {
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(input)
  if (!bytes.length) throw new Error('The GDS file is empty.')
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const cells = new Map<string, Element[]>(), layers = new Set<string>(), refs = new Set<string>()
  let seen = new Set<number>()
  let offset=0, cell: Element[] | null=null, element: Element | null=null, name='', header=false, library=false, ended=false, structure=false, units: number[]=[]
  while (offset < bytes.length) {
    if (ended) { if (bytes.subarray(offset).some(byte => byte !== 0)) throw new Error('Data after ENDLIB.'); break }
    if (offset + 4 > bytes.length) throw new Error('Truncated record header.')
    const len=v.getUint16(offset), type=v.getUint8(offset+2), dtype=v.getUint8(offset+3), p=offset+4, n=len-4
    if (len < 4 || len % 2 || offset+len > bytes.length) throw new Error(`Invalid record length at byte ${offset}.`)
    const types: Record<number, number> = {0:2,1:2,2:6,3:5,4:0,5:2,6:6,7:0,8:0,9:0,10:0,11:0,12:0,13:2,14:2,15:3,16:3,17:0,18:6,19:2,21:0,22:2,25:6,26:1,27:5,28:5,33:2,42:2,45:0,46:2,48:3,49:3}
    if (type in types && dtype !== types[type]) throw new Error(`Invalid data type for record ${type}.`)
    const expect = (size: number) => { if (n !== size) throw new Error(`Invalid record ${type} length.`) }
    const text = () => new TextDecoder('utf-8').decode(bytes.subarray(p,p+n)).replace(/\0+$/, '')
    const i16 = () => { expect(2); return v.getInt16(p) }
    if (!header && type !== 0) throw new Error('Missing HEADER record.')
    if (ended) throw new Error('Data after ENDLIB.')
    if (type === 0) { expect(2); if (header) throw new Error('Duplicate HEADER.'); header=true }
    else if (type === 1) { if (library || structure) throw new Error('Unexpected BGNLIB.'); expect(24); library=true }
    else if (type === 3) { expect(16); units=[real8(v,p),real8(v,p+8)] }
    else if (type === 5) { if (!library || structure) throw new Error('Unexpected BGNSTR.'); expect(24); structure=true; cell=[]; name='' }
    else if (type === 6) { if (!cell || name) throw new Error('Unexpected STRNAME.'); name=text(); if (!name || cells.has(name)) throw new Error('Missing or duplicate cell name.') }
    else if (kinds[type]) { if (!cell || element) throw new Error('Unexpected element.'); expect(0); element=fresh(kinds[type]); seen = new Set() }
    else if (type === 7) { if (!cell || !name || element) throw new Error('Invalid ENDSTR.'); cells.set(name,cell); cell=null; structure=false }
    else if (type === 4) { if (!library || structure) throw new Error('Unexpected ENDLIB.'); ended=true }
    else if (type === 17) {
      if (!cell || !element) throw new Error('Unexpected ENDEL.'); expect(0)
      if (!element.xy.length || ((element.kind === 'sref' || element.kind === 'aref') && !element.name)) throw new Error('Incomplete element.')
      if (element.kind === 'aref' && (element.xy.length !== 3 || element.cols < 1 || element.rows < 1)) throw new Error('Invalid array reference.')
      const count = element.xy.length
      const closed = count > 0 && element.xy[0][0] === element.xy[count-1][0] && element.xy[0][1] === element.xy[count-1][1]
      if ((element.kind === 'boundary' && (count < 4 || !closed)) || (element.kind === 'box' && (count !== 5 || !closed)) || (element.kind === 'path' && count < 2) || ((element.kind === 'sref' || element.kind === 'text') && count !== 1) || (element.kind === 'aref' && !seen.has(19)) || (element.kind === 'text' && !seen.has(25))) throw new Error('Invalid element geometry or missing field.')
      cell.push(element); if (element.kind === 'sref' || element.kind === 'aref') refs.add(element.name); else layers.add(`${element.layer}:${element.datatype}`); element=null
    } else if (element) {
      seen.add(type)
      if (type===13) element.layer=i16()
      else if (type===14 || type===22 || type===42 || type===46) element.datatype=i16()
      else if (type===33) element.pathType=i16()
      else if (type===48 || type===49) { expect(4); if (type===48) element.beginExt=v.getInt32(p); else element.endExt=v.getInt32(p) }
      else if (type===15) { expect(4); element.width=v.getInt32(p) }
      else if (type===16) { if (n === 0 || n % 8) throw new Error('Invalid XY record.'); for(let i=0;i<n;i+=8) element.xy.push([v.getInt32(p+i),v.getInt32(p+i+4)]) }
      else if (type===18) element.name=text()
      else if (type===19) { expect(4); element.cols=v.getInt16(p); element.rows=v.getInt16(p+2) }
      else if (type===25) element.text=text()
      else if (type===26) { expect(2); const flags=v.getUint16(p); element.reflect=!!(flags&0x8000); element.absoluteMag=!!(flags&4); element.absoluteAngle=!!(flags&2) }
      else if (type===27 || type===28) { expect(8); if(type===27) element.mag=real8(v,p); else element.angle=real8(v,p) }
    }
    offset+=len
  }
  if (!ended || !cells.size) throw new Error('Incomplete GDS library or no cells.')
  const top=[...cells.keys()].find(key=>!refs.has(key)) ?? cells.keys().next().value!
  return {cells,layers:[...layers].sort((a,b)=>{const [x,y]=a.split(':').map(Number),[u,w]=b.split(':').map(Number); return x-u || y-w}),top,units}
}
type Matrix = [number,number,number,number,number,number]
export type Shape = { element: Element; points: Point[]; scale: number; angle: number; reflect: boolean }
export function shapes(layout: Layout, root: string): Shape[] {
  const result: Shape[]=[]; let visits=0, points=0
  function checked(x:number, y:number): Point { if (!Number.isFinite(x) || !Number.isFinite(y)) throw new Error('Transform overflow: coordinates are not finite.'); return [x,y] }
  function walk(name:string, m:Matrix, stack:Set<string>) {
    if (++visits > 100000) throw new Error('Layout is too large to preview.')
    if (stack.size >= 128) throw new Error('Cell hierarchy is too deep to preview.')
    if (stack.has(name)) throw new Error(`Cyclic cell reference: ${name}`)
    const elements=layout.cells.get(name); if (!elements) throw new Error(`Missing referenced cell: ${name}`)
    const next=new Set(stack); next.add(name)
    for (const e of elements) {
      if (e.kind==='sref' || e.kind==='aref') {
        const parentScale=Math.hypot(m[0],m[1]), parentAngle=Math.atan2(m[1],m[0]), parentReflect=(m[0]/parentScale*m[3]/parentScale-m[1]/parentScale*m[2]/parentScale)<0
        const angle=e.absoluteAngle ? e.angle*Math.PI/180 : parentAngle+(parentReflect?-1:1)*e.angle*Math.PI/180
        const magnification=e.absoluteMag ? e.mag : parentScale*e.mag
        if (!Number.isFinite(magnification) || magnification <= 0) throw new Error('Invalid reference magnification.')
        const c=Math.cos(angle)*magnification, s=Math.sin(angle)*magnification, f=parentReflect!==e.reflect?-1:1
        if (e.cols*e.rows > 100000) throw new Error('Array reference is too large to preview.')
        for(let row=0;row<e.rows;row++) for(let col=0;col<e.cols;col++) {
          const origin=e.xy[0], x=origin[0]+(e.xy[1]?.[0]-origin[0] || 0)*col/e.cols+(e.xy[2]?.[0]-origin[0] || 0)*row/e.rows, y=origin[1]+(e.xy[1]?.[1]-origin[1] || 0)*col/e.cols+(e.xy[2]?.[1]-origin[1] || 0)*row/e.rows
          const [tx,ty]=checked(m[0]*x+m[2]*y+m[4],m[1]*x+m[3]*y+m[5])
          walk(e.name,[c,s,-s*f,c*f,tx,ty],next)
        }
      } else {
        points += e.xy.length; if (points > 1000000) throw new Error('Layout is too large to preview.')
        const parentScale=Math.hypot(m[0],m[1]), parentAngle=Math.atan2(m[1],m[0]), parentReflect=(m[0]/parentScale*m[3]/parentScale-m[1]/parentScale*m[2]/parentScale)<0
        const textScale=e.kind==='text'?(e.absoluteMag?e.mag:parentScale*e.mag):parentScale
        const textAngle=e.kind==='text'?(e.absoluteAngle?e.angle*Math.PI/180:parentAngle+(parentReflect?-1:1)*e.angle*Math.PI/180):parentAngle
        if (!Number.isFinite(textScale) || textScale <= 0 || !Number.isFinite(textAngle)) throw new Error('Transform overflow: invalid magnification or angle.')
        result.push({element:e,points:e.xy.map(([x,y])=>checked(m[0]*x+m[2]*y+m[4],m[1]*x+m[3]*y+m[5])),scale:textScale,angle:textAngle,reflect:parentReflect !== (e.kind==='text' && e.reflect)})
        if(result.length>1000000) throw new Error('Layout is too large to preview.')
      }
    }
  }
  walk(root,[1,0,0,1,0,0],new Set()); return result
}
export function bounds(items: Shape[]): [number,number,number,number] | null {
  let minX=Infinity,minY=Infinity,maxX=-Infinity,maxY=-Infinity
  for(const {element,points,scale} of items) for(const [x,y] of points) { const pad=element.kind==='path'?(Math.abs(element.width)*(element.width<0?1:scale)/2 + (element.pathType===4?Math.max(Math.abs(element.beginExt),Math.abs(element.endExt))*scale:0)):0; minX=Math.min(minX,x-pad); minY=Math.min(minY,y-pad); maxX=Math.max(maxX,x+pad); maxY=Math.max(maxY,y+pad) }
  return Number.isFinite(minX)?[minX,minY,maxX,maxY]:null
}
