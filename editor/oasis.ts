import type { Element, Layout, Point } from './gds'

// OASIS records are decoded into the same layout representation as GDSII.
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
  let placement:Point=[0,0], textPos:Point=[0,0], textLayer=0, textType=0, placementRef:string|number|null=null, textRef:string|number|null=null
  let polygon:Point[]=[], path:Point[]=[], halfWidth=0, beginExt:number|'half'=0, endExt:number|'half'=0, ctype=0, radius=0
  const add=(a:Point,b:Point):Point=> { const x=a[0]+b[0], y=a[1]+b[1]; if(!Number.isSafeInteger(x)||!Number.isSafeInteger(y)) throw new Error('OASIS coordinate overflow.'); return [x,y] }
  const delta=(bits:number):Point=> { const n=uint(), base=2**bits, dir=n%base, v=Math.floor(n/base); const dirs:Point[]=[[1,0],[0,1],[-1,0],[0,-1],[1,1],[-1,1],[-1,-1],[1,-1]]; return [dirs[dir][0]*v,dirs[dir][1]*v] }
  const gdelta=():Point=> { if(p>=bytes.length) throw new Error('Truncated OASIS delta.'); if(!(bytes[p]&1)) {const n=uint(),dir=Math.floor((n%16)/2),v=Math.floor(n/16),dirs:Point[]=[[1,0],[0,1],[-1,0],[0,-1],[1,1],[-1,1],[-1,-1],[1,-1]];return [dirs[dir][0]*v,dirs[dir][1]*v]} const n=uint(),v=Math.floor(n/4);return [(n&2)?-v:v,sint()] }
  const pointList=(closed:boolean):Point[]=> { const type=byte(), count=uint(); if(count>1000000) throw new Error('OASIS point list too large.'); let pos:Point=[0,0], previous:Point=[0,0]; const points:Point[]=[pos]; for(let i=0;i<count;i++) {let d:Point; if(type===0||type===1) {const n=sint(); d=((i%2===0)===(type===0))?[n,0]:[0,n]} else if(type===2||type===3) d=delta(type); else if(type===4||type===5) {d=gdelta();if(type===5){previous=add(previous,d);d=previous}} else throw new Error('Invalid OASIS point list type.');pos=add(pos,d);points.push(pos)} if(closed&&(type===0||type===1)) points.push(((count%2===0)===(type===0))?[0,pos[1]]:[pos[0],0]); return points }
  let modalRep:Point[]|null=null
  const repetition=():Point[]=> { const type=byte(); if(type===0) {if(!modalRep) throw new Error('Missing OASIS modal repetition.');return modalRep} let offsets:Point[]=[[0,0]]; if(type===1||type===2||type===3||type===8||type===9) {let cols=1,rows=1,a:Point=[0,0],b:Point=[0,0]; if(type===1||type===8){cols=uint()+2;rows=uint()+2}else if(type===2||type===9) cols=uint()+2; else rows=uint()+2; if(type===1){a=[uint(),0];b=[0,uint()]} else if(type===2)a=[uint(),0];else if(type===3)b=[0,uint()];else {a=gdelta();if(type===8)b=gdelta()} if(cols*rows>100000)throw new Error('OASIS repetition too large.'); offsets=[];for(let j=0;j<rows;j++)for(let i=0;i<cols;i++)offsets.push(add([a[0]*i,a[1]*i],[b[0]*j,b[1]*j])) } else if(type>=4&&type<=7||type===10||type===11) {const count=uint()+1, grid=(type===5||type===7||type===11)?uint():1;if(count>99999)throw new Error('OASIS repetition too large.');let pos:Point=[0,0];for(let i=0;i<count;i++){let d:Point;if(type===4||type===5)d=[uint(),0];else if(type===6||type===7)d=[0,uint()];else d=gdelta();pos=add(pos,[d[0]*grid,d[1]*grid]);offsets.push(pos)}}else throw new Error('Invalid OASIS repetition type.');modalRep=offsets;return offsets }
  const put=(e:Element,points:Point[],offsets:Point[])=> { if(!cell)throw new Error('OASIS geometry outside cell.');for(const offset of offsets){const xy=points.map(point=>add(point,offset));cell.push({...e,xy})} }
  const boundary=(points:Point[],offsets:Point[])=> {const uniq=points.filter((pt,i)=>!i||pt[0]!==points[i-1][0]||pt[1]!==points[i-1][1]);if(uniq.length>1&&uniq[0][0]===uniq[uniq.length-1][0]&&uniq[0][1]===uniq[uniq.length-1][1])uniq.pop();if(uniq.length<3)throw new Error('Invalid OASIS polygon.');const e=elem('boundary');e.layer=layer;e.datatype=datatype;put(e,[...uniq,uniq[0]],offsets)}
  const origin=(info:number,pos:Point):Point=> {let [x,y]=pos;if(info&16){const n=sint();x=absolute?n:x+n}if(info&8){const n=sint();y=absolute?n:y+n}return add([x,y],[0,0])}
  const geomInfo=(info:number)=>{if(info&1)layer=uint();if(info&2)datatype=uint();if(layer>32767||datatype>32767)throw new Error('OASIS layer or datatype out of range.')}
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
    if(id===13||id===14) { cell=[]; x=0;y=0;placement=[0,0];textPos=[0,0];absolute=true; if(id===13) cellRefs.push({id:uint(),elements:cell}); else {const name=string(); if(cells.has(name)) throw new Error('Duplicate OASIS cell.'); cells.set(name,cell)} continue }
    if(id===15||id===16) {absolute=id===15;continue}
    if(id>=7&&id<=10) {string();if(id%2===0)uint();continue}
    if(id===11||id===12) {string();for(let i=0;i<2;i++){const t=byte();if(t>4)throw new Error('Invalid OASIS interval.');if(t)uint();if(t===4)uint()}continue}
    if(id===28) {const info=byte();if(info&4){if(info&2)uint();else string()}if(!(info&8)){let count=info>>4;if(count===15)count=uint();if(count>1000000)throw new Error('OASIS property too large.');for(let i=0;i<count;i++){const t=byte();if(t<=7){p--;real()}else if(t===8||t>=13&&t<=15)uint();else if(t===9)sint();else if(t>=10&&t<=12)string();else throw new Error('Invalid OASIS property value.')}}continue}
    if(id===29) continue
    if(id===30||id===31) {uint();string();if(id===31)uint();continue}
    if(id===32) {uint();string();continue}
    if(id===33) {const info=byte();uint();geomInfo(info);string();[x,y]=origin(info,[x,y]);if(info&4)repetition();continue}
    if(id===34) throw new Error('OASIS CBLOCK compression is not supported by the offline decoder.')
    if(!cell) throw new Error('OASIS geometry outside cell.')
    if(id===17||id===18) {
      const info=byte();if(info&128) placementRef=info&64?uint():string();if(placementRef===null)throw new Error('Missing OASIS placement cell.')
      const mag=id===18&&(info&4)?real():1, angle=id===18?(info&2?real():0):((info&6)/2)*90
      if(!Number.isFinite(mag)||mag<=0||!Number.isFinite(angle))throw new Error('Invalid OASIS placement transform.')
      {let [px,py]=placement;if(info&32){const n=sint();px=absolute?n:px+n}if(info&16){const n=sint();py=absolute?n:py+n}placement=add([px,py],[0,0])}const offsets=info&8?repetition():[[0,0] as Point]
      for(const off of offsets){const e=elem('sref');e.xy=[add(placement,off)];e.mag=mag;e.angle=angle;e.reflect=!!(info&1);if(typeof placementRef==='number') refs.push({e,id:placementRef,text:false});else e.name=placementRef;cell.push(e)}continue
    }
    if(id===19) {
      const info=byte();if(info&64)textRef=info&32?uint():string();if(textRef===null)throw new Error('Missing OASIS text string.')
      if(info&1)textLayer=uint();if(info&2)textType=uint();textPos=origin(info,textPos);const offsets=info&4?repetition():[[0,0] as Point]
      for(const off of offsets){const e=elem('text');e.layer=textLayer;e.datatype=textType;e.xy=[add(textPos,off)];if(typeof textRef==='number')refs.push({e,id:textRef,text:true});else e.text=textRef;cell.push(e)}continue
    }
    if(id>=20&&id<=27) {
      const info=byte();geomInfo(info);let a=0,b=0
      if(id===20||id>=23&&id<=26) {if(id===26&&(info&128))ctype=byte();if(info&64)w=uint();if(info&32)h=uint()}
      if(id===21&&(info&32))polygon=pointList(true)
      if(id===22) {if(info&64)halfWidth=uint();if(info&128){const ext=byte();const start=(ext>>2)&3,end=ext&3;if(start)beginExt=start===1?0:start===2?'half':sint();if(end)endExt=end===1?0:end===2?'half':sint()}if(info&32)path=pointList(false)}
      if(id===23||id===24)a=sint();if(id===23||id===25)b=sint()
      if(id===27&&(info&32))radius=uint()
      ;[x,y]=origin(info,[x,y]);const offsets=info&4?repetition():[[0,0] as Point]
      if(id===20) {const height=info&128?w:h;if(!w||!height)throw new Error('Invalid OASIS rectangle.');boundary([[x,y],[x+w,y],[x+w,y+height],[x,y+height]],offsets)}
      else if(id===21){if(polygon.length<3)throw new Error('Missing OASIS polygon points.');boundary(polygon.map(q=>add(q,[x,y])),offsets)}
      else if(id===22){if(path.length<2)throw new Error('Missing OASIS path points.');const e=elem('path');e.layer=layer;e.datatype=datatype;e.width=halfWidth*2;e.beginExt=beginExt==='half'?halfWidth:beginExt;e.endExt=endExt==='half'?halfWidth:endExt;e.pathType=e.beginExt===0&&e.endExt===0?0:e.beginExt===halfWidth&&e.endExt===halfWidth?2:4;put(e,path.map(q=>add(q,[x,y])),offsets)}
      else if(id>=23&&id<=25) {let pts:Point[];if(info&128){const py=a<0?y:y+a,ry=a<0?y-a:y,sy=b<0?y+h:y+h-b,qy=b<0?y+h+b:y+h;pts=[[x+w,ry],[x+w,sy],[x,qy],[x,py]]}else{const px=a<0?x:x+a,rx=a<0?x-a:x,sx=b<0?x+w:x+w-b,qx=b<0?x+w+b:x+w;pts=[[rx,y],[sx,y],[qx,y+h],[px,y+h]]}boundary(pts,offsets)}
      else if(id===26){let pts:Point[]=[[x,y],[x+w,y],[x+w,y+h],[x,y+h]];if(ctype<16){const edits:[number,number,number][][]=[[[2,0,-1]],[[1,0,-1]],[[3,0,1]],[[0,0,1]],[[2,0,-1],[3,0,1]],[[0,0,1],[1,0,-1]],[[1,0,-1],[3,0,1]],[[0,0,1],[2,0,-1]],[[2,1,-1]],[[3,1,-1]],[[1,1,1]],[[0,1,1]],[[1,1,1],[2,1,-1]],[[0,1,1],[3,1,-1]],[[1,1,1],[3,1,-1]],[[0,1,1],[2,1,-1]]];for(const [vertex,axis,sign] of edits[ctype])pts[vertex][axis]+=sign*(axis===0?h:w)}else if(ctype<=19){h=w;const box:Point[]=[[x,y],[x+w,y],[x+w,y+w],[x,y+w]];pts=ctype===16?[box[0],box[1],box[3]]:ctype===17?[box[0],box[2],box[3]]:ctype===18?[box[0],box[1],box[2]]:[box[1],box[2],box[3]]}else if(ctype===20){w=2*h;pts=[[x,y],[x+w,y],[x+h,y+h]]}else if(ctype===21){w=2*h;pts=[[x+h,y],[x+w,y+h],[x,y+h]]}else if(ctype===22){h=2*w;pts=[[x,y],[x+w,y+w],[x,y+h]]}else if(ctype===23){h=2*w;pts=[[x+w,y],[x+w,y+h],[x,y+w]]}else if(ctype===25){h=w;pts=[[x,y],[x+w,y],[x+w,y+h],[x,y+h]]}else if(ctype!==24)throw new Error('Invalid OASIS CTRAPEZOID type.');boundary(pts,offsets)}
      else {if(!radius)throw new Error('Invalid OASIS circle radius.');const pts:Point[]=[];for(let i=0;i<32;i++){const t=2*Math.PI*i/32;pts.push([Math.round(x+radius*Math.cos(t)),Math.round(y+radius*Math.sin(t))])}boundary(pts,offsets)}continue
    }
    throw new Error(`Unsupported OASIS record ${id}.`)
  }
  if(!ended) throw new Error('Missing OASIS END.')
  for(const c of cellRefs) {const name=names.get(c.id);if(!name||cells.has(name)) throw new Error('Unresolved or duplicate OASIS cell.'); cells.set(name,c.elements)}
  for(const ref of refs) {const name=(ref.text?texts:names).get(ref.id);if(name===undefined) throw new Error('Unresolved OASIS reference.');if(ref.text) ref.e.text=name; else ref.e.name=name}
  if(!cells.size) throw new Error('OASIS has no cells.')
  const layers=new Set<string>(), used=new Set<string>(); for(const list of cells.values()) for(const e of list) {if(e.kind==='sref')used.add(e.name);else layers.add(`${e.layer}:${e.datatype}`)}
  return {cells,layers:[...layers].sort((a,b)=>{const [x,y]=a.split(':').map(Number),[u,v]=b.split(':').map(Number);return x-u||y-v}),top:[...cells.keys()].find(name=>!used.has(name)) ?? cells.keys().next().value!,units:[1/unit,1e-6/unit]}
}
