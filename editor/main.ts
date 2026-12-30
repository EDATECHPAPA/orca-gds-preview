import { bounds, shapes, type Layout, type Shape } from './gds'
import { start, type Preview } from './sync'
import { drawShape, layerColors, resizeBacking, frameScheduler, fitView, primaryButton } from './render'

document.body.style.cssText='margin:0;background:var(--orca-background,#181818);color:var(--orca-foreground,#eee);font:13px system-ui,sans-serif;display:flex;flex-direction:column;height:100vh'
document.body.innerHTML=`<style>button,select{font:inherit}button,select{background:var(--orca-background,#222);color:inherit;border:1px solid #777;border-radius:3px;padding:4px}#bar{display:flex;gap:8px;align-items:center;padding:8px;flex-wrap:wrap}#content{display:flex;flex:1;min-height:0}#layers{width:180px;overflow:auto;padding:8px;border-right:1px solid #555;flex-shrink:0}#layers label{display:block;margin:6px 0}.swatch{display:inline-block;width:12px;height:12px;margin:0 6px}canvas{width:100%;height:100%;touch-action:none;cursor:grab}#view{position:relative;flex:1;min-width:0}#message{position:absolute;top:12px;left:12px;pointer-events:none}</style><div id="bar"><label>Cell <select id="cell"></select></label><button id="fit">Zoom to fit</button><button id="on">All on</button><button id="off">All off</button></div><div id="content"><aside id="layers" aria-label="Layers"></aside><div id="view"><canvas aria-label="GDS layout"></canvas><div id="message"></div></div></div>`
const select=document.querySelector('select')!, canvas=document.querySelector('canvas')!, ctx=canvas.getContext('2d')!, layers=document.querySelector<HTMLElement>('#layers')!, message=document.querySelector<HTMLElement>('#message')!
let layout:Layout|undefined, items:Shape[]=[], visible=new Set<string>(), scale=1, ox=0, oy=0
let colors=new Map<string,string>(), pendingFit=false
function color(key:string) { return colors.get(key) ?? '#fff' }
const scheduleDraw=frameScheduler(cb=>requestAnimationFrame(cb),draw)
function draw() {
 const ratio=window.devicePixelRatio||1, rect=canvas.getBoundingClientRect(), width=Math.max(1,Math.round(rect.width*ratio)), height=Math.max(1,Math.round(rect.height*ratio))
 resizeBacking(canvas,width,height)
 ctx.setTransform(ratio,0,0,ratio,0,0); ctx.clearRect(0,0,rect.width,rect.height)
 for(const item of items) { const key=`${item.element.layer}:${item.element.datatype}`; if(visible.has(key)) drawShape(ctx,item,color(key),scale,ox,oy) }
}
function fit() { const b=bounds(items), r=canvas.getBoundingClientRect(); if(!b){pendingFit=false;message.textContent='This cell has no drawable geometry.';scheduleDraw();return} const view=fitView(b,r.width,r.height); if(!view){pendingFit=true;return} pendingFit=false; message.textContent=''; ({scale,ox,oy}=view);scheduleDraw() }
function setCell() { try {items=layout?shapes(layout,select.value):[];fit()} catch(e) {items=[];message.textContent=e instanceof Error?e.message:String(e);scheduleDraw()} }
function show(value:Preview) { layout=value.layout; colors=layerColors(layout?.layers ?? []); select.replaceChildren(); layers.replaceChildren(); items=[]; if(!layout){message.textContent=value.error||'Unable to read GDS.';scheduleDraw();return} message.textContent=''; for(const name of layout.cells.keys()){const opt=document.createElement('option');opt.value=name;opt.textContent=name;select.append(opt)} select.value=layout.top;visible=new Set(layout.layers); for(const key of layout.layers){const label=document.createElement('label'), input=document.createElement('input'), swatch=document.createElement('span');input.type='checkbox';input.checked=true;input.dataset.key=key;swatch.className='swatch';swatch.style.background=color(key);label.append(input,swatch,document.createTextNode(key));layers.append(label);input.onchange=()=>{input.checked?visible.add(key):visible.delete(key);scheduleDraw()}} setCell() }
select.onchange=setCell; document.querySelector<HTMLButtonElement>('#fit')!.onclick=fit
for(const [id,on] of [['on',true],['off',false]] as const) document.querySelector<HTMLButtonElement>('#'+id)!.onclick=()=>{layers.querySelectorAll('input').forEach(input=>{input.checked=on;on?visible.add(input.dataset.key!):visible.delete(input.dataset.key!)});scheduleDraw()}
canvas.addEventListener('wheel',e=>{e.preventDefault();const r=canvas.getBoundingClientRect(),x=e.clientX-r.left,y=e.clientY-r.top, next=Math.max(1e-12,Math.min(1e9,scale*Math.exp(-e.deltaY*.001)));ox=x-(x-ox)*next/scale;oy=y-(y-oy)*next/scale;scale=next;scheduleDraw()},{passive:false})
let drag:{x:number;y:number}|null=null;canvas.onpointerdown=e=>{if(!primaryButton(e.button))return;drag={x:e.clientX,y:e.clientY};canvas.setPointerCapture(e.pointerId);canvas.style.cursor='grabbing'};canvas.onpointermove=e=>{if(drag){ox+=e.clientX-drag.x;oy+=e.clientY-drag.y;drag={x:e.clientX,y:e.clientY};scheduleDraw()}};canvas.onpointerup=canvas.onpointercancel=()=>{drag=null;canvas.style.cursor='grab'}
new ResizeObserver(()=>{if(pendingFit) fit(); else scheduleDraw()}).observe(canvas)
try {const doc=await start();show(doc.value);doc.onReplace(show)} catch(e) {message.textContent=e instanceof Error?e.message:String(e)}
