import { bounds, parseLayout, shapes, type Layout, type Shape } from './gds'
import { start, type Preview } from './sync'
import { drawOverlayItem, drawShape, layerColors, resizeBacking, frameScheduler, fitView, primaryButton } from './render'
import { ensureWasmInit, GdsGpuController } from './gpu'
import {
  parseLayerStyleFile,
  resolveLayerStyle,
  type LayerStyle,
  type ParsedStyleSheet,
} from './styles'
import {
  centerViewOn,
  drawGoToMarker,
  drawInspectHighlight,
  drawRulers,
  formatNum,
  parseXyInput,
  pickShape2d,
  screenToWorld,
  unitInfoFromGds,
  type InspectResult,
  type Ruler,
  type UnitInfo,
  type WorldPoint,
} from './inspect'
import {
  buildHierarchyFromLayout,
  buildHierarchyFromMeta,
  buildHierarchyTree,
  drawCellHighlight,
  drawCollapsedBoxLabels,
  filterHierarchyTree,
  findCellInstances2d,
  maxHierarchyDepth,
  type CellHierarchyGraph,
  type CellHighlight,
  type FilteredHierarchyNode,
  type HierarchyNode,
} from './hierarchy'

document.body.style.cssText='margin:0;background:var(--orca-background,#181818);color:var(--orca-foreground,#eee);font:13px system-ui,sans-serif;display:flex;flex-direction:column;height:100vh'
document.body.innerHTML=`<style>button,select,input{font:inherit}button,select,input{background:var(--orca-background,#222);color:inherit;border:1px solid #777;border-radius:3px;padding:4px 6px}button{cursor:pointer}button.active{background:#2d5a88;border-color:#78b7ff;color:#fff}#bar{display:flex;gap:6px;align-items:center;padding:8px;flex-wrap:wrap;border-bottom:1px solid #444}#goto-form{display:inline-flex;gap:4px;align-items:center}#goto-xy{width:128px}#status-right{margin-left:auto;display:inline-flex;gap:10px;align-items:center;font-size:12px}#coords{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;opacity:.85}#backend{opacity:.7;font-size:12px}#content{display:flex;flex:1;min-height:0}#sidebar{width:244px;display:flex;flex-direction:column;border-right:1px solid #555;flex-shrink:0;min-height:0}#cells-panel{display:flex;flex-direction:column;flex:1 1 52%;min-height:0;border-bottom:1px solid #444}#cells-panel.collapsed,#layers-panel.collapsed{flex:0 0 auto}#cells-panel.hidden{display:none}#layers-panel{display:flex;flex-direction:column;flex:1 1 48%;min-height:0}.panel-hdr{display:flex;align-items:center;gap:4px;padding:5px 8px;background:rgba(255,255,255,.04);border-bottom:1px solid #3c3c3c;font-size:12px;font-weight:600;user-select:none}.panel-toggle{border:none;background:transparent;padding:0 3px;font-size:11px;opacity:.8}.panel-count{opacity:.65;font-weight:400;font-size:11px}.panel-actions{margin-left:auto;display:inline-flex;gap:3px}.panel-actions button{font-size:11px;padding:1px 5px;border-color:#555}#cell-search-wrap{display:flex;align-items:center;gap:4px;padding:6px 8px 4px}#cell-search{flex:1;min-width:0;font-size:12px;padding:3px 6px}#cell-search-meta{font-size:11px;opacity:.7;padding:0 8px 4px;display:none}#cell-tree{flex:1;overflow:auto;padding:2px 4px 6px;font-size:12px}.tree-row{display:flex;align-items:center;gap:3px;padding:2px 4px;border-radius:3px;cursor:pointer;white-space:nowrap;user-select:none}.tree-row:hover{background:rgba(255,255,255,.08)}.tree-row.is-root{background:rgba(45,90,136,.35)}.tree-row.is-highlighted{outline:1px solid #ff6ec7;background:rgba(255,110,199,.16)}.tree-toggle{width:14px;height:16px;padding:0;border:none;background:transparent;font-size:10px;opacity:.8;flex-shrink:0;display:inline-flex;align-items:center;justify-content:center}.tree-spacer{width:14px;flex-shrink:0;display:inline-block}.tree-name{overflow:hidden;text-overflow:ellipsis;flex:1;min-width:0;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px}.tree-name mark{background:#ffd166;color:#111;border-radius:2px;padding:0 1px}.tree-count{font-size:10px;opacity:.7;flex-shrink:0}.tree-tag{font-size:10px;padding:0 4px;border-radius:2px;background:#5a2d2d;color:#ffb4b4;flex-shrink:0}.tree-root-btn{border:none;background:transparent;padding:0 3px;font-size:11px;opacity:.55;flex-shrink:0}.tree-row:hover .tree-root-btn{opacity:1}.tree-empty{opacity:.6;padding:8px;font-size:12px}#layers{flex:1;overflow:auto;padding:6px 8px}#layers label{display:flex;align-items:center;margin:5px 0;gap:4px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.swatch{display:inline-block;width:12px;height:12px;flex-shrink:0;box-sizing:border-box;border-radius:2px}#view{position:relative;flex:1;min-width:0}#view canvas{position:absolute;inset:0;width:100%;height:100%;touch-action:none}#gpu{cursor:grab}#overlay{pointer-events:none}#message{position:absolute;top:12px;left:12px;pointer-events:none}#toast{position:absolute;top:12px;right:12px;background:rgba(24,24,28,.9);border:1px solid #666;border-radius:4px;padding:5px 9px;font-size:12px;pointer-events:none;display:none}#inspector{position:absolute;bottom:12px;left:12px;min-width:240px;max-width:360px;background:rgba(20,20,24,.94);border:1px solid #666;border-radius:5px;padding:8px 10px;font-size:12px;box-shadow:0 4px 16px rgba(0,0,0,.45);display:none}#inspector .hdr{display:flex;align-items:center;gap:6px;margin-bottom:6px;font-weight:600}#inspector .kind{background:#2d5a88;color:#fff;padding:1px 6px;border-radius:3px;font-size:11px;text-transform:uppercase}#inspector .close{margin-left:auto;border:none;background:transparent;padding:0 4px;font-size:14px;opacity:.75}#inspector .close:hover{opacity:1}#inspector table{width:100%;border-collapse:collapse}#inspector th{text-align:left;font-weight:500;opacity:.7;padding:2px 8px 2px 0;white-space:nowrap}#inspector td{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;padding:2px 0;word-break:break-all}</style><div id="bar"><label>Cell <select id="cell"></select></label><label title="Maximum hierarchy display depth (0 = root cell only)">Depth <select id="depth"><option value="all">All</option></select></label><button id="box-mode" class="active" aria-pressed="true" title="Render bounding boxes for subcells deeper than Max Depth">Box mode</button><button id="toggle-cells" class="active" aria-pressed="true" title="Show or hide Cell Hierarchy Tree">Cells</button><button id="fit">Zoom to fit</button><button id="on">All on</button><button id="off">All off</button><button id="ruler" title="Toggle ruler / measure tool (K)" aria-pressed="false">Ruler (K)</button><button id="clear-rulers" title="Clear all rulers (Esc)">Clear rulers</button><button id="load-style" title="Import KLayout .lyp (XML) or JSON layer styles">Load style</button><input id="style-file" type="file" accept=".lyp,.xml,.json" hidden><button id="reset-style" title="Reset layer styles to default" hidden>Reset style</button><form id="goto-form"><input id="goto-xy" type="text" placeholder="x, y (μm)" aria-label="Go to XY"><button type="submit">Go</button></form><span id="status-right"><span id="coords"></span><span id="backend"></span></span></div><div id="content"><div id="sidebar"><section id="cells-panel" aria-label="Cell hierarchy panel"><div class="panel-hdr"><button id="cells-collapse" class="panel-toggle" type="button" title="Collapse/expand Cells panel">▾</button><span>Cells</span><span id="cell-count" class="panel-count"></span><span class="panel-actions"><button id="tree-expand" type="button" title="Expand all cells">+</button><button id="tree-collapse" type="button" title="Collapse all cells">−</button></span></div><div id="cell-search-wrap"><input id="cell-search" type="search" placeholder="Search cells..." aria-label="Search cells"></div><div id="cell-search-meta"></div><div id="cell-tree" role="tree" aria-label="Cell hierarchy"></div></section><section id="layers-panel" aria-label="Layers panel"><div class="panel-hdr"><button id="layers-collapse" class="panel-toggle" type="button" title="Collapse/expand Layers panel">▾</button><span>Layers</span><span id="layer-count" class="panel-count"></span></div><aside id="layers" aria-label="Layers"></aside></section></div><div id="view"><canvas id="gpu" aria-label="GDS layout"></canvas><canvas id="overlay" aria-hidden="true"></canvas><div id="message"></div><div id="toast"></div><div id="inspector" role="region" aria-label="Element inspector"></div></div></div>`

const select=document.querySelector<HTMLSelectElement>('#cell')!
const depthSelect=document.querySelector<HTMLSelectElement>('#depth')!
const boxModeBtn=document.querySelector<HTMLButtonElement>('#box-mode')!
const toggleCellsBtn=document.querySelector<HTMLButtonElement>('#toggle-cells')!
const cellsPanel=document.querySelector<HTMLElement>('#cells-panel')!
const layersPanel=document.querySelector<HTMLElement>('#layers-panel')!
const cellsCollapseBtn=document.querySelector<HTMLButtonElement>('#cells-collapse')!
const layersCollapseBtn=document.querySelector<HTMLButtonElement>('#layers-collapse')!
const cellCountEl=document.querySelector<HTMLElement>('#cell-count')!
const layerCountEl=document.querySelector<HTMLElement>('#layer-count')!
const treeExpandBtn=document.querySelector<HTMLButtonElement>('#tree-expand')!
const treeCollapseBtn=document.querySelector<HTMLButtonElement>('#tree-collapse')!
const cellSearchInput=document.querySelector<HTMLInputElement>('#cell-search')!
const cellSearchMeta=document.querySelector<HTMLElement>('#cell-search-meta')!
const cellTreeEl=document.querySelector<HTMLElement>('#cell-tree')!
const gpuCanvas=document.querySelector<HTMLCanvasElement>('#gpu')!
const overlayCanvas=document.querySelector<HTMLCanvasElement>('#overlay')!
const overlayCtx=overlayCanvas.getContext('2d')!
const layersEl=document.querySelector<HTMLElement>('#layers')!
const message=document.querySelector<HTMLElement>('#message')!
const toastEl=document.querySelector<HTMLElement>('#toast')!
const inspectorEl=document.querySelector<HTMLElement>('#inspector')!
const coordsEl=document.querySelector<HTMLElement>('#coords')!
const backendEl=document.querySelector<HTMLElement>('#backend')!
const rulerBtn=document.querySelector<HTMLButtonElement>('#ruler')!
const clearRulersBtn=document.querySelector<HTMLButtonElement>('#clear-rulers')!
const loadStyleBtn=document.querySelector<HTMLButtonElement>('#load-style')!
const styleFileInput=document.querySelector<HTMLInputElement>('#style-file')!
const resetStyleBtn=document.querySelector<HTMLButtonElement>('#reset-style')!
const gotoForm=document.querySelector<HTMLFormElement>('#goto-form')!
const gotoInput=document.querySelector<HTMLInputElement>('#goto-xy')!

let gpu:GdsGpuController|null=null
let layout:Layout|undefined, items:Shape[]=[]
let layerList:string[]=[], layerIndex=new Map<string,number>(), visible=new Set<string>()
let defaultColors=new Map<string,string>()
let styles=new Map<string,LayerStyle>()
let activeStyleSheet:ParsedStyleSheet|null=null
let unitInfo:UnitInfo=unitInfoFromGds()
let cellBounds:[number,number,number,number]|null=null
let scale=1, ox=0, oy=0, pendingFit=false, loadSeq=0

let hierarchyGraph:CellHierarchyGraph|null=null
let hierarchyTree:HierarchyNode[]=[]
let expandedPaths=new Set<string>()
let cellSearchQuery=''
let maxDisplayDepth:number|null=null
let boxMode=true
let highlightedCell:CellHighlight|null=null

let rulerMode=false
let rulers:Ruler[]=[]
let activeRulerStart:WorldPoint|null=null
let hoverWorld:WorldPoint|null=null
let goToMarker:WorldPoint|null=null
let inspected:InspectResult|null=null
let toastTimer:number|null=null

function layerStyle(key:string):LayerStyle {
  return styles.get(key) ?? resolveLayerStyle(key, defaultColors.get(key) ?? '#ffffff', activeStyleSheet)
}

function showToast(text:string) {
  toastEl.textContent=text
  toastEl.style.display='block'
  if(toastTimer!==null) window.clearTimeout(toastTimer)
  toastTimer=window.setTimeout(()=>{toastEl.style.display='none'; toastTimer=null}, 3500)
}

function updateCursor(dragging=false) {
  gpuCanvas.style.cursor=dragging?'grabbing':rulerMode?'crosshair':'grab'
}

function setRulerMode(on:boolean) {
  rulerMode=on
  if(!on) activeRulerStart=null
  rulerBtn.classList.toggle('active', on)
  rulerBtn.setAttribute('aria-pressed', String(on))
  updateCursor(false)
  scheduleDraw()
}

function setBoxMode(on:boolean) {
  boxMode=on
  boxModeBtn.classList.toggle('active', on)
  boxModeBtn.setAttribute('aria-pressed', String(on))
  if(on && maxDisplayDepth===null && hierarchyGraph && select.value && maxHierarchyDepth(hierarchyGraph, select.value) > 0) {
    showToast('Box mode enabled — pick a Max Depth (e.g. 0) to collapse deep subcells into boxes')
  }
  applyHierarchyDisplay()
}

function populateDepthOptions(cellName:string) {
  const maxD=hierarchyGraph && cellName ? maxHierarchyDepth(hierarchyGraph, cellName) : 0
  depthSelect.replaceChildren()
  const allOpt=document.createElement('option')
  allOpt.value='all'
  allOpt.textContent=maxD>0 ? `All (${maxD})` : 'All'
  depthSelect.append(allOpt)
  for(let d=0; d<=maxD; d++) {
    const opt=document.createElement('option')
    opt.value=String(d)
    opt.textContent=String(d)
    depthSelect.append(opt)
  }
  if(maxDisplayDepth!==null && maxDisplayDepth>maxD) {
    maxDisplayDepth=maxD
  }
  depthSelect.value=maxDisplayDepth===null ? 'all' : String(maxDisplayDepth)
}

function collectDefaultExpanded(nodes:HierarchyNode[], maxAuto=160) {
  expandedPaths=new Set()
  let count=0
  const walk=(list:HierarchyNode[])=>{
    for(const n of list) {
      if(count>=maxAuto) return
      count++
      if(n.children.length && n.depth<2) {
        expandedPaths.add(n.path)
        walk(n.children)
      }
    }
  }
  walk(nodes)
}

function collectAllExpandable(nodes:HierarchyNode[], out:Set<string>) {
  for(const n of nodes) {
    if(n.children.length) {
      out.add(n.path)
      collectAllExpandable(n.children, out)
    }
  }
}

function appendHighlightedText(parent:HTMLElement, text:string, query:string) {
  const q=query.trim().toLowerCase()
  if(!q) {
    parent.textContent=text
    return
  }
  const lower=text.toLowerCase()
  let pos=0
  let idx=lower.indexOf(q, pos)
  while(idx!==-1) {
    if(idx>pos) parent.append(document.createTextNode(text.slice(pos, idx)))
    const mark=document.createElement('mark')
    mark.textContent=text.slice(idx, idx+q.length)
    parent.append(mark)
    pos=idx+q.length
    idx=lower.indexOf(q, pos)
  }
  if(pos<text.length) parent.append(document.createTextNode(text.slice(pos)))
}

function focusCellFromTree(cellName:string) {
  const activeRoot=select.value
  if(!activeRoot) return

  if(cellName===activeRoot) {
    highlightedCell=null
    renderCellTree()
    fit()
    return
  }

  let found:CellHighlight|null=null
  try {
    if(gpu) {
      found=gpu.findCellInstances(activeRoot, cellName, 256)
    } else if(layout) {
      found=findCellInstances2d(layout, activeRoot, cellName, 256)
    }
  } catch {
    found=null
  }

  if(found && found.count>0 && found.bounds) {
    highlightedCell=found
    const rect=gpuCanvas.getBoundingClientRect()
    const [minX, minY, maxX, maxY]=found.bounds
    if(Math.abs(maxX-minX)<1e-9 && Math.abs(maxY-minY)<1e-9) {
      const centered=centerViewOn(minX, minY, scale, rect.width, rect.height)
      ox=centered.ox; oy=centered.oy
    } else {
      const view=fitView(found.bounds, rect.width, rect.height)
      if(view) ({scale, ox, oy}=view)
    }
    renderCellTree()
    scheduleDraw()
    showToast(`Focused ${cellName} (${found.count} ${found.count===1?'instance':'instances'}) — double-click to open as root`)
  } else {
    // Cell is not instantiated inside the active root; switch root directly.
    switchRootCell(cellName)
  }
}

function switchRootCell(cellName:string) {
  if(!cellName) return
  select.value=cellName
  setCell()
}

function renderCellTree() {
  cellTreeEl.replaceChildren()
  if(!hierarchyTree.length) {
    cellSearchMeta.style.display='none'
    return
  }

  const trimmed=cellSearchQuery.trim()
  const { nodes: filtered, matchCount }=filterHierarchyTree(hierarchyTree, trimmed)
  if(trimmed) {
    cellSearchMeta.textContent=`${matchCount} ${matchCount===1?'match':'matches'}`
    cellSearchMeta.style.display='block'
  } else {
    cellSearchMeta.style.display='none'
  }

  if(!filtered.length) {
    const empty=document.createElement('div')
    empty.className='tree-empty'
    empty.textContent=trimmed ? `No cells matching "${trimmed}".` : 'No cells.'
    cellTreeEl.append(empty)
    return
  }

  const frag=document.createDocumentFragment()
  const activeRoot=select.value
  const activeHighlight=highlightedCell?.cellName ?? null

  const renderNodes=(list:FilteredHierarchyNode[])=>{
    for(const item of list) {
      const n=item.node
      const hasChildren=item.children.length>0
      const isExpanded=trimmed
        ? (item.hasMatchingDescendant || expandedPaths.has(n.path))
        : expandedPaths.has(n.path)

      const row=document.createElement('div')
      row.className='tree-row'
      row.setAttribute('role', 'treeitem')
      row.setAttribute('aria-level', String(n.depth+1))
      if(hasChildren) row.setAttribute('aria-expanded', String(isExpanded))
      if(n.name===activeRoot) row.classList.add('is-root')
      if(activeHighlight && n.name===activeHighlight) row.classList.add('is-highlighted')
      row.style.paddingLeft=`${4 + n.depth * 14}px`
      row.dataset.cell=n.name
      row.title=`${n.name} (${n.elementCount} local elements) — click to locate, double-click to open as root`

      if(hasChildren) {
        const toggle=document.createElement('button')
        toggle.type='button'
        toggle.className='tree-toggle'
        toggle.textContent=isExpanded ? '▾' : '▸'
        toggle.title=isExpanded ? 'Collapse' : 'Expand'
        toggle.onclick=e=>{
          e.stopPropagation()
          if(expandedPaths.has(n.path)) expandedPaths.delete(n.path)
          else expandedPaths.add(n.path)
          renderCellTree()
        }
        row.append(toggle)
      } else {
        const spacer=document.createElement('span')
        spacer.className='tree-spacer'
        row.append(spacer)
      }

      const nameEl=document.createElement('span')
      nameEl.className='tree-name'
      appendHighlightedText(nameEl, n.name, trimmed)
      row.append(nameEl)

      if(n.cyclic) {
        const tag=document.createElement('span')
        tag.className='tree-tag'
        tag.textContent='cycle'
        row.append(tag)
      } else if(n.missing) {
        const tag=document.createElement('span')
        tag.className='tree-tag'
        tag.textContent='missing'
        row.append(tag)
      } else if(n.depth>0) {
        const badge=document.createElement('span')
        badge.className='tree-count'
        badge.textContent=`×${n.instances}`
        row.append(badge)
      }

      if(!n.missing) {
        const rootBtn=document.createElement('button')
        rootBtn.type='button'
        rootBtn.className='tree-root-btn'
        rootBtn.textContent='↗'
        rootBtn.title=`Open ${n.name} as root cell`
        rootBtn.onclick=e=>{
          e.stopPropagation()
          switchRootCell(n.name)
        }
        row.append(rootBtn)
      }

      row.onclick=()=>{
        if(n.missing) return
        focusCellFromTree(n.name)
      }
      row.ondblclick=e=>{
        e.stopPropagation()
        if(n.missing) return
        switchRootCell(n.name)
      }

      frag.append(row)
      if(hasChildren && isExpanded) {
        renderNodes(item.children)
      }
    }
  }

  renderNodes(filtered)
  cellTreeEl.append(frag)
}

function renderInspector() {
  if(!inspected) {
    inspectorEl.style.display='none'
    inspectorEl.replaceChildren()
    return
  }
  const isCellBox=inspected.kind==='cell_box'
  const st=isCellBox ? null : layerStyle(inspected.layer)
  const s=unitInfo.scale, u=unitInfo.label
  const [minX,minY,maxX,maxY]=inspected.bbox

  inspectorEl.replaceChildren()
  const hdr=document.createElement('div')
  hdr.className='hdr'
  const title=document.createElement('span')
  title.textContent='Inspect'
  const badge=document.createElement('span')
  badge.className='kind'
  badge.textContent=isCellBox ? 'cell box' : inspected.kind
  const close=document.createElement('button')
  close.className='close'
  close.type='button'
  close.title='Close (Esc)'
  close.textContent='×'
  close.onclick=()=>{ inspected=null; renderInspector(); scheduleDraw() }
  hdr.append(title, badge, close)

  const table=document.createElement('table')
  const addRow=(label:string, value:string, swatchStyle?:LayerStyle|null)=>{
    const tr=document.createElement('tr')
    const th=document.createElement('th')
    th.textContent=label
    const td=document.createElement('td')
    if(swatchStyle) {
      const sw=document.createElement('span')
      sw.className='swatch'
      sw.style.verticalAlign='middle'
      sw.style.marginRight='6px'
      applySwatchStyle(sw, swatchStyle)
      td.append(sw)
    }
    td.append(document.createTextNode(value))
    tr.append(th, td)
    table.append(tr)
  }

  addRow('Cell', inspected.cell || select.value || '-')
  addRow('Kind', isCellBox ? 'collapsed cell box' : inspected.kind)
  if(isCellBox) {
    addRow('Layer', 'Hierarchy frame')
  } else if(st) {
    addRow('Layer', st.name ? `${inspected.layer} (${st.name})` : inspected.layer, st)
  }
  addRow('BBox', `(${formatNum(minX*s)}, ${formatNum(minY*s)}) → (${formatNum(maxX*s)}, ${formatNum(maxY*s)}) ${u}`)
  addRow('Dimensions', `${formatNum(inspected.width*s)} × ${formatNum(inspected.height*s)} ${u}`)
  if(inspected.pathWidth!==undefined) addRow('Path width', `${formatNum(inspected.pathWidth*s)} ${u}`)
  if(inspected.text) addRow('Text', inspected.text)
  if(inspected.vertexCount!==undefined) addRow('Vertices', String(inspected.vertexCount))

  inspectorEl.append(hdr, table)
  inspectorEl.style.display='block'
}

function applySwatchStyle(swatch:HTMLElement, st:LayerStyle) {
  swatch.style.background=st.fillOpacity>0 ? st.fillColor : 'transparent'
  swatch.style.opacity=String(st.fillOpacity>0 ? Math.max(0.35, st.fillOpacity) : 1)
  swatch.style.border=st.outlineOpacity>0 ? `2px solid ${st.outlineColor}` : '1px dashed #666'
}

function applyLayerStyles(syncVisibility=false) {
  styles=new Map()
  const rows=layersEl.querySelectorAll<HTMLLabelElement>('label')
  layerList.forEach((key, idx) => {
    const st=resolveLayerStyle(key, defaultColors.get(key) ?? '#ffffff', activeStyleSheet)
    styles.set(key, st)
    if(gpu) gpu.setLayerStyle(idx, st)
    const row=rows[idx]
    if(row) {
      const input=row.querySelector<HTMLInputElement>('input')
      const swatch=row.querySelector<HTMLElement>('.swatch')
      const textSpan=row.querySelector<HTMLElement>('.layer-label')
      if(swatch) applySwatchStyle(swatch, st)
      if(textSpan) textSpan.textContent=st.name ? `${key} ${st.name}` : key
      row.title=st.name ? `${key} — ${st.name}` : key
      if(syncVisibility && st.visible!==undefined && input) {
        input.checked=st.visible
        if(st.visible) visible.add(key); else visible.delete(key)
        if(gpu) gpu.setLayerVisible(idx, st.visible)
      }
    }
  })
  resetStyleBtn.hidden=!activeStyleSheet
  if(inspected) renderInspector()
  scheduleDraw()
}

const scheduleDraw=frameScheduler(cb=>requestAnimationFrame(cb),draw)

function draw() {
  const ratio=window.devicePixelRatio||1, rect=gpuCanvas.getBoundingClientRect()
  const width=Math.max(1,Math.round(rect.width*ratio)), height=Math.max(1,Math.round(rect.height*ratio))
  resizeBacking(overlayCanvas,width,height)
  overlayCtx.setTransform(ratio,0,0,ratio,0,0)
  overlayCtx.clearRect(0,0,rect.width,rect.height)

  if(gpu) {
    resizeBacking(gpuCanvas,width,height)
    gpu.resize(width,height)
    try {
      gpu.render(scale,ox,oy,rect.width,rect.height)
      const overlays=gpu.queryOverlays(scale,ox,oy,rect.width,rect.height)
      for(const ov of overlays) {
        const key=layerList[ov.layerIdx]
        if(!key || !visible.has(key)) continue
        const st=layerStyle(key)
        drawOverlayItem(overlayCtx,ov,st.outlineColor,scale,ox,oy)
      }
      const boxLabels=gpu.queryBoxLabels(scale,ox,oy,rect.width,rect.height)
      if(boxLabels.length) drawCollapsedBoxLabels(overlayCtx,boxLabels,scale,ox,oy)
    } catch(e) {
      message.textContent=e instanceof Error?e.message:String(e)
    }
  } else {
    for(const item of items) {
      if(item.element.kind==='cell_box') {
        drawShape(overlayCtx,item,'#78b7ff',scale,ox,oy)
      } else {
        const key=`${item.element.layer}:${item.element.datatype}`
        if(visible.has(key)) drawShape(overlayCtx,item,layerStyle(key),scale,ox,oy)
      }
    }
  }

  // Interactive inspection & hierarchy overlays (always rendered crisp on top)
  if(highlightedCell) drawCellHighlight(overlayCtx, highlightedCell, scale, ox, oy)
  if(inspected) drawInspectHighlight(overlayCtx, inspected, scale, ox, oy)
  if(goToMarker) drawGoToMarker(overlayCtx, goToMarker, scale, ox, oy)
  const preview:Ruler|null=activeRulerStart && hoverWorld ? { p1: activeRulerStart, p2: hoverWorld } : null
  if(rulers.length || preview) drawRulers(overlayCtx, rulers, preview, unitInfo, scale, ox, oy)
}

function fit() {
  const b=gpu ? cellBounds : bounds(items), r=gpuCanvas.getBoundingClientRect()
  if(!b){pendingFit=false;message.textContent='This cell has no drawable geometry.';scheduleDraw();return}
  const view=fitView(b,r.width,r.height)
  if(!view){pendingFit=true;return}
  pendingFit=false; message.textContent=''; ({scale,ox,oy}=view); scheduleDraw()
}

function clearInteractiveState() {
  rulers=[]
  activeRulerStart=null
  goToMarker=null
  inspected=null
  highlightedCell=null
  renderInspector()
}

function applyHierarchyDisplay() {
  if(!select.value) return
  inspected=null
  renderInspector()
  const hadBounds=!!(gpu ? cellBounds : bounds(items))
  try {
    if(gpu) {
      cellBounds=gpu.setHierarchyDisplay(maxDisplayDepth, boxMode)
    } else {
      items=layout ? shapes(layout, select.value, { maxDepth: maxDisplayDepth, boxMode }) : []
    }
    const nowBounds=gpu ? cellBounds : bounds(items)
    if(!nowBounds) {
      message.textContent=maxDisplayDepth!==null && !boxMode
        ? 'No geometry at this display depth (enable Box mode to show collapsed subcells).'
        : 'This cell has no drawable geometry.'
      scheduleDraw()
    } else {
      message.textContent=''
      if(!hadBounds) fit()
      else scheduleDraw()
    }
  } catch(e) {
    items=[]; cellBounds=null
    message.textContent=e instanceof Error?e.message:String(e)
    scheduleDraw()
  }
}

function setCell() {
  clearInteractiveState()
  populateDepthOptions(select.value)
  renderCellTree()
  try {
    if(gpu) {
      cellBounds=select.value ? gpu.selectCell(select.value, { maxDepth: maxDisplayDepth, boxMode }) : null
    } else {
      items=layout ? shapes(layout, select.value, { maxDepth: maxDisplayDepth, boxMode }) : []
    }
    fit()
  } catch(e) {
    items=[]; cellBounds=null
    message.textContent=e instanceof Error?e.message:String(e)
    scheduleDraw()
  }
}

function populateUi(
  cells:string[],
  top:string,
  layers:string[],
  units?:number[],
  graph?:CellHierarchyGraph|null,
) {
  unitInfo=unitInfoFromGds(units)
  gotoInput.placeholder=`x, y (${unitInfo.label})`
  layerList=layers
  layerIndex=new Map(layers.map((k,i)=>[k,i]))
  defaultColors=layerColors(layers)
  select.replaceChildren()
  layersEl.replaceChildren()
  for(const name of cells) {
    const opt=document.createElement('option')
    opt.value=name; opt.textContent=name; select.append(opt)
  }
  select.value=top
  cellCountEl.textContent=`(${cells.length})`
  layerCountEl.textContent=`(${layers.length})`

  hierarchyGraph=graph ?? null
  hierarchyTree=hierarchyGraph ? buildHierarchyTree(hierarchyGraph) : []
  cellSearchQuery=''
  cellSearchInput.value=''
  maxDisplayDepth=null
  collectDefaultExpanded(hierarchyTree)
  populateDepthOptions(top)
  renderCellTree()

  visible=new Set(layers)
  layers.forEach((key, idx) => {
    const st=resolveLayerStyle(key, defaultColors.get(key) ?? '#ffffff', activeStyleSheet)
    styles.set(key, st)
    const isVis=st.visible ?? true
    if(!isVis) visible.delete(key)
    if(gpu) { gpu.setLayerStyle(idx, st); gpu.setLayerVisible(idx, isVis) }
    const label=document.createElement('label')
    const input=document.createElement('input')
    const swatch=document.createElement('span')
    const textSpan=document.createElement('span')
    input.type='checkbox'; input.checked=isVis; input.dataset.key=key
    swatch.className='swatch'; applySwatchStyle(swatch, st)
    textSpan.className='layer-label'; textSpan.textContent=st.name ? `${key} ${st.name}` : key
    label.title=st.name ? `${key} — ${st.name}` : key
    label.append(input,swatch,textSpan)
    layersEl.append(label)
    input.onchange=()=>{
      if(input.checked) visible.add(key); else visible.delete(key)
      if(gpu) gpu.setLayerVisible(idx, input.checked)
      scheduleDraw()
    }
  })
}

async function show(value:Preview) {
  const seq=++loadSeq
  layout=undefined; items=[]; cellBounds=null
  hierarchyGraph=null; hierarchyTree=[]; expandedPaths=new Set()
  clearInteractiveState()
  select.replaceChildren(); layersEl.replaceChildren(); cellTreeEl.replaceChildren()
  depthSelect.replaceChildren(); cellCountEl.textContent=''; layerCountEl.textContent=''

  if(value.error) {
    if(gpu) gpu.clear()
    message.textContent=value.error
    scheduleDraw()
    return
  }

  if(gpu && value.bytes) {
    message.textContent='Loading layout...'
    try {
      const meta=await gpu.loadBytes(value.bytes, value.fileType)
      if(seq!==loadSeq) return
      message.textContent=''
      const graph=buildHierarchyFromMeta(meta.top, meta.hierarchy, meta.roots)
      populateUi(meta.cells, meta.top, meta.layers, meta.units, graph)
      setCell()
      return
    } catch(e) {
      if(seq!==loadSeq) return
      gpu.clear()
      message.textContent=e instanceof Error?e.message:String(e)
      scheduleDraw()
      return
    }
  }

  // Canvas 2D fallback when GPU / WASM is unavailable.
  try {
    layout=value.layout ?? (value.bytes ? parseLayout(value.bytes, value.fileType) : undefined)
  } catch(e) {
    message.textContent=e instanceof Error?e.message:String(e)
    scheduleDraw()
    return
  }
  if(!layout) {
    message.textContent=value.error||'Unable to read layout.'
    scheduleDraw()
    return
  }
  message.textContent=''
  const graph=buildHierarchyFromLayout(layout)
  populateUi([...layout.cells.keys()], layout.top, layout.layers, layout.units, graph)
  setCell()
}

select.onchange=setCell
depthSelect.onchange=()=>{
  maxDisplayDepth=depthSelect.value==='all' ? null : Number(depthSelect.value)
  applyHierarchyDisplay()
}
boxModeBtn.onclick=()=>setBoxMode(!boxMode)
toggleCellsBtn.onclick=()=>{
  const nextHidden=!cellsPanel.classList.contains('hidden')
  cellsPanel.classList.toggle('hidden', nextHidden)
  toggleCellsBtn.classList.toggle('active', !nextHidden)
  toggleCellsBtn.setAttribute('aria-pressed', String(!nextHidden))
}
cellsCollapseBtn.onclick=()=>{
  const collapsed=cellsPanel.classList.toggle('collapsed')
  cellsCollapseBtn.textContent=collapsed ? '▸' : '▾'
  cellSearchInput.parentElement!.style.display=collapsed ? 'none' : ''
  cellSearchMeta.style.display=collapsed || !cellSearchQuery.trim() ? 'none' : 'block'
  cellTreeEl.style.display=collapsed ? 'none' : ''
}
layersCollapseBtn.onclick=()=>{
  const collapsed=layersPanel.classList.toggle('collapsed')
  layersCollapseBtn.textContent=collapsed ? '▸' : '▾'
  layersEl.style.display=collapsed ? 'none' : ''
}
treeExpandBtn.onclick=()=>{
  collectAllExpandable(hierarchyTree, expandedPaths)
  renderCellTree()
}
treeCollapseBtn.onclick=()=>{
  expandedPaths.clear()
  renderCellTree()
}
cellSearchInput.oninput=()=>{
  cellSearchQuery=cellSearchInput.value
  renderCellTree()
}

document.querySelector<HTMLButtonElement>('#fit')!.onclick=fit
for(const [id,on] of [['on',true],['off',false]] as const) {
  document.querySelector<HTMLButtonElement>('#'+id)!.onclick=()=>{
    layersEl.querySelectorAll('input').forEach(input=>{
      input.checked=on
      const key=input.dataset.key!
      if(on) visible.add(key); else visible.delete(key)
      if(gpu) { const idx=layerIndex.get(key); if(idx!==undefined) gpu.setLayerVisible(idx, on) }
    })
    if(gpu) gpu.setAllLayersVisible(on)
    scheduleDraw()
  }
}

rulerBtn.onclick=()=>setRulerMode(!rulerMode)
clearRulersBtn.onclick=()=>{ rulers=[]; activeRulerStart=null; scheduleDraw() }

loadStyleBtn.onclick=()=>styleFileInput.click()
styleFileInput.onchange=async ()=>{
  const file=styleFileInput.files?.[0]
  styleFileInput.value=''
  if(!file) return
  try {
    const text=await file.text()
    const sheet=parseLayerStyleFile(text, file.name)
    activeStyleSheet=sheet
    applyLayerStyles(true)
    showToast(`Applied ${sheet.count} ${sheet.format.toUpperCase()} layer styles from ${file.name}`)
  } catch(e) {
    showToast(e instanceof Error ? e.message : String(e))
  }
}
resetStyleBtn.onclick=()=>{
  activeStyleSheet=null
  applyLayerStyles(false)
  showToast('Reset layer styles to default palette')
}

gotoForm.onsubmit=e=>{
  e.preventDefault()
  const pt=parseXyInput(gotoInput.value)
  if(!pt) { showToast(`Enter coordinates as "x, y" (${unitInfo.label})`); return }
  const rect=gpuCanvas.getBoundingClientRect()
  const wx=pt.x/unitInfo.scale, wy=pt.y/unitInfo.scale
  const centered=centerViewOn(wx, wy, scale, rect.width, rect.height)
  ox=centered.ox; oy=centered.oy
  goToMarker={ x: wx, y: wy }
  scheduleDraw()
}

window.addEventListener('keydown', e=>{
  const target=e.target as HTMLElement|null
  const editing=!!(target && (target.tagName==='INPUT' || target.tagName==='TEXTAREA' || target.tagName==='SELECT' || target.isContentEditable))
  if(e.key==='Escape') {
    if(target===cellSearchInput && cellSearchInput.value) {
      cellSearchInput.value=''
      cellSearchQuery=''
      renderCellTree()
      return
    }
    if(editing && target) target.blur()
    if(activeRulerStart) {
      activeRulerStart=null
    } else if(rulers.length) {
      rulers=[]
    } else if(rulerMode) {
      setRulerMode(false)
      return
    } else if(inspected || goToMarker || highlightedCell) {
      inspected=null
      goToMarker=null
      highlightedCell=null
      renderInspector()
      renderCellTree()
    }
    scheduleDraw()
    return
  }
  if(!editing && !e.ctrlKey && !e.metaKey && !e.altKey && (e.key==='k' || e.key==='K')) {
    e.preventDefault()
    setRulerMode(!rulerMode)
  }
})

gpuCanvas.addEventListener('wheel',e=>{
  e.preventDefault()
  const r=gpuCanvas.getBoundingClientRect(), x=e.clientX-r.left, y=e.clientY-r.top
  const next=Math.max(1e-12,Math.min(1e9,scale*Math.exp(-e.deltaY*.001)))
  ox=x-(x-ox)*next/scale; oy=y-(y-oy)*next/scale; scale=next; scheduleDraw()
},{passive:false})

let pointer:{startX:number;startY:number;lastX:number;lastY:number;dragged:boolean}|null=null
gpuCanvas.onpointerdown=e=>{
  if(!primaryButton(e.button)) return
  pointer={startX:e.clientX,startY:e.clientY,lastX:e.clientX,lastY:e.clientY,dragged:false}
  gpuCanvas.setPointerCapture(e.pointerId)
}
gpuCanvas.onpointermove=e=>{
  const rect=gpuCanvas.getBoundingClientRect()
  const sx=e.clientX-rect.left, sy=e.clientY-rect.top
  hoverWorld=screenToWorld(sx, sy, scale, ox, oy)
  coordsEl.textContent=`X: ${formatNum(hoverWorld.x*unitInfo.scale)}, Y: ${formatNum(hoverWorld.y*unitInfo.scale)} ${unitInfo.label}`

  if(pointer) {
    if(!pointer.dragged && Math.hypot(e.clientX-pointer.startX, e.clientY-pointer.startY) >= 4) {
      pointer.dragged=true
      updateCursor(true)
    }
    if(pointer.dragged) {
      ox+=e.clientX-pointer.lastX
      oy+=e.clientY-pointer.lastY
      pointer.lastX=e.clientX
      pointer.lastY=e.clientY
      scheduleDraw()
    }
  } else if(rulerMode && activeRulerStart) {
    scheduleDraw()
  }
}
gpuCanvas.onpointerup=e=>{
  if(!pointer) return
  const wasDragged=pointer.dragged
  pointer=null
  updateCursor(false)
  if(wasDragged) return

  const rect=gpuCanvas.getBoundingClientRect()
  const world=screenToWorld(e.clientX-rect.left, e.clientY-rect.top, scale, ox, oy)
  if(rulerMode) {
    if(!activeRulerStart) {
      activeRulerStart=world
    } else {
      rulers.push({ p1: activeRulerStart, p2: world })
      activeRulerStart=null
    }
    scheduleDraw()
  } else {
    const tol=6/Math.max(scale, 1e-12)
    inspected=gpu ? gpu.pickAt(world.x, world.y, tol) : pickShape2d(items, visible, world.x, world.y, tol)
    renderInspector()
    scheduleDraw()
  }
}
gpuCanvas.onpointercancel=()=>{ pointer=null; updateCursor(false) }
gpuCanvas.onpointerleave=()=>{ hoverWorld=null; if(activeRulerStart) scheduleDraw() }

new ResizeObserver(()=>{if(pendingFit) fit(); else scheduleDraw()}).observe(gpuCanvas)

try {
  await ensureWasmInit()
  const ratio=window.devicePixelRatio||1, rect=gpuCanvas.getBoundingClientRect()
  const w=Math.max(1,Math.round(rect.width*ratio)), h=Math.max(1,Math.round(rect.height*ratio))
  resizeBacking(gpuCanvas,w,h)
  gpu=await GdsGpuController.create(gpuCanvas,w,h)
  backendEl.textContent=gpu.backend==='webgpu'?'WebGPU':'WebGL2'
} catch {
  gpu=null
  backendEl.textContent='2D'
}

try {
  const doc=await start({ deferParse: gpu !== null })
  void show(doc.value)
  doc.onReplace(v=>{ void show(v) })
} catch(e) {
  message.textContent=e instanceof Error?e.message:String(e)
}
