import type { Point, Shape } from './gds'
import type { LayerStyle } from './styles'

export const palette=['#59c3ff','#ffbf69','#ec6fa6','#9be564','#c39bff','#ff8066','#70ddd0','#eee36a']
export function layerColors(layers:string[]): Map<string,string> { return new Map(layers.map((key,i)=>[key,palette[i%palette.length]])) }
export function pathPoints(points:Point[], type:number, begin:number, end:number, factor:number): Point[] {
  if (type !== 4 || points.length < 2) return points
  const result=points.map(([x,y]):Point=>[x,y])
  for(const [index,neighbor,distance] of [[0,1,begin],[points.length-1,points.length-2,end]]) {
    const a=points[index], b=points[neighbor], length=Math.hypot(a[0]-b[0],a[1]-b[1])
    if(length) { result[index][0]+=(a[0]-b[0])*distance*factor/length; result[index][1]+=(a[1]-b[1])*distance*factor/length }
  }
  return result
}
export function drawShape(ctx:CanvasRenderingContext2D, shape:Shape, colorOrStyle:string|LayerStyle, scale:number, ox:number, oy:number) {
  const {element:e,scale:factor}=shape
  const points=e.kind==='path'?pathPoints(shape.points,e.pathType,e.beginExt,e.endExt,factor):shape.points
  if(!points.length) return
  const fillColor=typeof colorOrStyle==='string'?colorOrStyle:colorOrStyle.fillColor
  const outlineColor=typeof colorOrStyle==='string'?colorOrStyle:colorOrStyle.outlineColor
  const fillOpacity=typeof colorOrStyle==='string'?.35:colorOrStyle.fillOpacity
  const outlineOpacity=typeof colorOrStyle==='string'?1:colorOrStyle.outlineOpacity
  ctx.strokeStyle=outlineColor; ctx.fillStyle=fillColor
  ctx.lineWidth=Math.max(1,Math.abs(e.width)*(e.width<0?1:factor)*scale)
  ctx.lineCap=e.pathType===1?'round':e.pathType===2?'square':'butt'
  if(e.kind==='cell_box') {
    ctx.save()
    ctx.beginPath()
    points.forEach(([x,y],i)=>i?ctx.lineTo(ox+x*scale,oy-y*scale):ctx.moveTo(ox+x*scale,oy-y*scale))
    ctx.closePath()
    ctx.fillStyle='rgba(120, 183, 255, 0.12)'
    ctx.fill()
    ctx.strokeStyle='rgba(120, 183, 255, 0.92)'
    ctx.lineWidth=1.25
    if(typeof ctx.setLineDash==='function') ctx.setLineDash([5, 3])
    ctx.stroke()
    if(typeof ctx.setLineDash==='function') ctx.setLineDash([])
    let minSx=Infinity, minSy=Infinity, maxSx=-Infinity, maxSy=-Infinity
    for(const [x,y] of points) {
      const sx=ox+x*scale, sy=oy-y*scale
      minSx=Math.min(minSx,sx); minSy=Math.min(minSy,sy)
      maxSx=Math.max(maxSx,sx); maxSy=Math.max(maxSy,sy)
    }
    const bw=maxSx-minSx, bh=maxSy-minSy
    if(e.name && bw>=36 && bh>=16) {
      const cx=(minSx+maxSx)/2, cy=(minSy+maxSy)/2
      ctx.font='11px ui-monospace, SFMono-Regular, Menlo, monospace'
      ctx.textAlign='center'
      ctx.textBaseline='middle'
      const maxChars=Math.max(3, Math.floor((bw-8)/6.8))
      const label=e.name.length>maxChars ? e.name.slice(0, maxChars-1)+'…' : e.name
      const textW=typeof ctx.measureText==='function' ? ctx.measureText(label).width : label.length*6.5
      const pillW=Math.min(bw-4, textW+8)
      ctx.fillStyle='rgba(18, 24, 34, 0.78)'
      ctx.fillRect(cx-pillW/2, cy-8, pillW, 16)
      ctx.fillStyle='#bfe0ff'
      ctx.fillText(label, cx, cy)
    }
    ctx.restore()
    return
  }
  if(e.kind==='text') {
    ctx.save(); ctx.globalAlpha=Math.max(fillOpacity,outlineOpacity); ctx.translate(ox+points[0][0]*scale,oy-points[0][1]*scale); ctx.rotate(-shape.angle); ctx.scale(1,shape.reflect?-1:1); ctx.font=`${12*factor}px system-ui`; ctx.fillText(e.text,0,0); ctx.restore(); return
  }
  ctx.beginPath()
  if(e.kind==='node' && points.length===1) {
    const x=ox+points[0][0]*scale, y=oy-points[0][1]*scale
    ctx.globalAlpha=outlineOpacity; ctx.lineWidth=1; ctx.moveTo(x-3,y); ctx.lineTo(x+3,y); ctx.moveTo(x,y-3); ctx.lineTo(x,y+3); ctx.stroke(); ctx.globalAlpha=1; return
  }
  points.forEach(([x,y],i)=>i?ctx.lineTo(ox+x*scale,oy-y*scale):ctx.moveTo(ox+x*scale,oy-y*scale))
  if(e.kind==='boundary'||e.kind==='box'){
    ctx.closePath()
    if(fillOpacity>0){ctx.globalAlpha=fillOpacity;ctx.fill()}
    if(outlineOpacity>0){ctx.globalAlpha=outlineOpacity;ctx.lineWidth=1;ctx.stroke()}
    ctx.globalAlpha=1
  } else {
    ctx.strokeStyle=fillColor
    ctx.globalAlpha=Math.max(fillOpacity>0?Math.min(1,fillOpacity*2):0,outlineOpacity)
    ctx.stroke()
    ctx.globalAlpha=1
  }
}

export type OverlayItem = { isText:boolean; layerIdx:number; x:number; y:number; scale:number; angle:number; reflect:boolean; text:string }
export function drawOverlayItem(ctx:CanvasRenderingContext2D, item:OverlayItem, color:string, scale:number, ox:number, oy:number) {
  ctx.strokeStyle=color; ctx.fillStyle=color
  const x=ox+item.x*scale, y=oy-item.y*scale
  if(item.isText) {
    ctx.save(); ctx.translate(x,y); ctx.rotate(-item.angle); ctx.scale(1,item.reflect?-1:1); ctx.font=`${12*item.scale}px system-ui`; ctx.fillText(item.text,0,0); ctx.restore(); return
  }
  ctx.beginPath(); ctx.lineWidth=1; ctx.moveTo(x-3,y); ctx.lineTo(x+3,y); ctx.moveTo(x,y-3); ctx.lineTo(x,y+3); ctx.stroke()
}

export function resizeBacking(canvas:HTMLCanvasElement, width:number, height:number) {
  if(canvas.width!==width) canvas.width=width
  if(canvas.height!==height) canvas.height=height
}
export function frameScheduler(request:(callback:FrameRequestCallback)=>number, draw:()=>void):()=>void {
  let pending=false
  return ()=>{ if(!pending) { pending=true; request(()=>{pending=false;draw()}) } }
}
export function fitView(b:[number,number,number,number], width:number, height:number): {scale:number;ox:number;oy:number}|null {
  if(!width || !height) return null
  const scale=Math.min(Math.max(1,width-40)/Math.max(1,b[2]-b[0]),Math.max(1,height-40)/Math.max(1,b[3]-b[1]))
  return {scale,ox:width/2-(b[0]+b[2])*scale/2,oy:height/2+(b[1]+b[3])*scale/2}
}
export function primaryButton(button:number):boolean { return button===0 }
