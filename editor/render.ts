import type { Point, Shape } from './gds'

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
export function drawShape(ctx:CanvasRenderingContext2D, shape:Shape, color:string, scale:number, ox:number, oy:number) {
  const {element:e,scale:factor}=shape
  const points=e.kind==='path'?pathPoints(shape.points,e.pathType,e.beginExt,e.endExt,factor):shape.points
  if(!points.length) return
  ctx.strokeStyle=color; ctx.fillStyle=color
  ctx.lineWidth=Math.max(1,Math.abs(e.width)*(e.width<0?1:factor)*scale)
  ctx.lineCap=e.pathType===1?'round':e.pathType===2?'square':'butt'
  if(e.kind==='text') {
    ctx.save(); ctx.translate(ox+points[0][0]*scale,oy-points[0][1]*scale); ctx.rotate(-shape.angle); ctx.scale(1,shape.reflect?-1:1); ctx.font=`${12*factor}px system-ui`; ctx.fillText(e.text,0,0); ctx.restore(); return
  }
  ctx.beginPath()
  if(e.kind==='node' && points.length===1) {
    const x=ox+points[0][0]*scale, y=oy-points[0][1]*scale
    ctx.lineWidth=1; ctx.moveTo(x-3,y); ctx.lineTo(x+3,y); ctx.moveTo(x,y-3); ctx.lineTo(x,y+3); ctx.stroke(); return
  }
  points.forEach(([x,y],i)=>i?ctx.lineTo(ox+x*scale,oy-y*scale):ctx.moveTo(ox+x*scale,oy-y*scale))
  if(e.kind==='boundary'||e.kind==='box'){ctx.closePath();ctx.globalAlpha=.35;ctx.fill();ctx.globalAlpha=1;ctx.lineWidth=1;ctx.stroke()} else ctx.stroke()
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
