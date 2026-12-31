import { assert, test, mockEditorHost } from 'orca/testing'
import { layerColors, palette, pathPoints, drawShape, drawOverlayItem, resizeBacking, frameScheduler, fitView, primaryButton } from './render'
import { parseGds, parseLayout, isOasisBytes, isOasisFileType, detectLayoutFormat, setOasisParser, layoutFromWasm, shapes, bounds, type RawWasmLayout } from './gds'
import { start, decodeRaw } from './sync'
import { readFileSync, existsSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { deflateRawSync } from 'node:zlib'
import { initSync, compile_gds_scene, compile_layout_scene, parse_layout_for_2d, pick_in_compiled_scene, inspect_compiled_scene_hierarchy } from './pkg/gds_preview_wasm.js'
import {
  buildHierarchyFromLayout,
  buildHierarchyFromMeta,
  buildHierarchyTree,
  drawCellHighlight,
  drawCollapsedBoxLabels,
  filterHierarchyTree,
  findCellInstances2d,
  maxHierarchyDepth,
  type CellHierarchyEntry,
} from './hierarchy'
import {
  parseLayerStyleFile,
  parseLypStyles,
  parseJsonStyles,
  resolveLayerStyle,
} from './styles'
import {
  centerViewOn,
  drawGoToMarker,
  drawInspectHighlight,
  drawRulers,
  formatNum,
  measureRuler,
  parseXyInput,
  pickShape2d,
  screenToWorld,
  unitInfoFromGds,
  worldToScreen,
} from './inspect'

// Build records from big-endian bytes. Keep REAL8 vectors literal and independent of the decoder.
const pair = (n: number) => [(n >>> 8) & 255, n & 255]
const quad = (n: number) => [...pair(n >>> 16), ...pair(n)]
const record = (id: number, data: number[] = []) => [...pair(data.length + 4), ...pair(id), ...data]
const ascii = (id: number, value: string) =>
  record(id, [...Array.from(value, c => c.charCodeAt(0)), ...(value.length % 2 ? [0] : [])])
const xy = (...coords: number[]) => record(0x1003, coords.flatMap(quad))
const element = (id: number, ...fields: number[][]) => [...record(id), ...fields.flat(), ...record(0x1100)]
const cell = (name: string, ...elements: number[][]) =>
  [...record(0x0502, Array(24).fill(0)), ...ascii(0x0606, name), ...elements.flat(), ...record(0x0700)]
const header = () => [
  ...record(0x0002, pair(600)), ...record(0x0102, Array(24).fill(0)),
  ...ascii(0x0206, 'SAMPLE'),
  ...record(0x0305, [0x3e, 0x41, 0x89, 0x37, 0x4b, 0xc6, 0xa7, 0xf0, 0x39, 0x44, 0xb8, 0x2f, 0xa0, 0x9b, 0x5a, 0x54]),
]
const stream = (...cells: number[][]) => Uint8Array.from([...header(), ...cells.flat(), ...record(0x0400)])
const fixture = () => stream(
  cell('LEAF', element(0x0800, record(0x0d02, pair(1)), record(0x0e02, pair(0)),
    xy(0, 0, 1000, 0, 1000, 1000, 0, 1000, 0, 0))),
  cell('TOP', element(0x0900, record(0x0d02, pair(2)), record(0x0e02, pair(1)),
    record(0x0f03, quad(100)), xy(0, 0, 2000, 0)),
    element(0x0a00, ascii(0x1206, 'LEAF'), xy(500, 500))),
)
const layer = record(0x0d02, pair(5))
const datatype = record(0x0e02, pair(2))
const path = (width: number) => element(0x0900, layer, datatype, record(0x0f03, quad(width)), xy(0, 0, 10, 0))
const label = element(0x0c00, layer, record(0x1602, pair(3)), xy(1, 2), ascii(0x1906, 'odd'))
const sref = (name: string, ...fields: number[][]) => element(0x0a00, ascii(0x1206, name), ...fields, xy(0, 0))
const grid = (name: string, cols: number, rows: number) =>
  element(0x0b00, ascii(0x1206, name), record(0x1302, [...pair(cols), ...pair(rows)]), xy(0, 0, cols, 0, 0, rows))
const strans = (flags: number) => record(0x1a01, pair(flags))
const mag2 = record(0x1b05, [0x41, 0x20, 0, 0, 0, 0, 0, 0])
const rotate90 = record(0x1c05, [0x42, 0x5a, 0, 0, 0, 0, 0, 0])

test('parses the sample, including both REAL8 units and a padded cell name', () => {
  const layout = parseGds(fixture())
  assert.equal(layout.top, 'TOP')
  assert.deepEqual(layout.units, [1e-3, 1e-9])
  assert.deepEqual([...layout.cells.keys()], ['LEAF', 'TOP'])
  assert.deepEqual(layout.layers, ['1:0', '2:1'])
  assert.deepEqual(bounds(shapes(layout, 'TOP')), [-50, -50, 2050, 1500])
  assert.equal(shapes(layout, 'LEAF').length, 1)
})

test('reads signed integer limits and closed BOX geometry from an offset byte view', () => {
  const box = element(0x2d00, record(0x0d02, pair(-32768)), record(0x2e02, pair(32767)),
    xy(-2147483648, -2, 2147483647, -2, 2147483647, 2, -2147483648, 2, -2147483648, -2))
  const bytes = stream(cell('BOX', box))
  const layout = parseGds(Uint8Array.from([1, ...bytes, 1]).subarray(1, -1))
  assert.deepEqual(layout.layers, ['-32768:32767'])
  const items = shapes(layout, 'BOX')
  assert.equal(items[0].element.kind, 'box')
  assert.deepEqual(bounds(items), [-2147483648, -2, 2147483647, 2])
})

test('uses AREF endpoints in parent space and reflects before rotating each member', () => {
  // Two columns along +Y and three rows along +X, under a second rotated reference.
  const array = element(0x0b00, ascii(0x1206, 'VIA'), strans(0x8000), mag2, rotate90,
    record(0x1302, [0, 2, 0, 3]), xy(20, 20, 20, 86, 110, 20))
  const parent = element(0x0a00, ascii(0x1206, 'MID'), strans(0),
    record(0x1b05, [0x41, 0x18, 0, 0, 0, 0, 0, 0]),
    record(0x1c05, [0xc2, 0x5a, 0, 0, 0, 0, 0, 0]), xy(-10, -1))
  const layout = parseGds(stream(cell('TOP', parent), cell('VIA', label), cell('MID', array)))
  assert.deepEqual(layout.layers, ['5:3'])
  const items = shapes(layout, 'TOP')
  assert.equal(items[0].element.text, 'odd')
  assert.equal(items[0].scale, 3)
  const expected = [[23, -37], [72.5, -37], [23, -82], [72.5, -82], [23, -127], [72.5, -127]]
  assert.equal(items.length, expected.length)
  items.forEach(({ points: [[x, y]] }, i) => {
    assert.ok(Math.abs(x - expected[i][0]) < 1e-9 && Math.abs(y - expected[i][1]) < 1e-9)
  })
})

test('honors absolute MAG and ANGLE on a nested reference', () => {
  const layout = parseGds(stream(cell('A', sref('B', strans(0), mag2, rotate90)),
    cell('B', sref('C', strans(0x0006), mag2, record(0x1c05, Array(8).fill(0)))), cell('C', label)))
  assert.deepEqual(shapes(layout, 'A')[0].points, [[2, 4]])
})

test('magnifies coordinates and relative widths, keeping negative WIDTH absolute', () => {
  const layout = parseGds(stream(cell('A', sref('B', strans(0), mag2)), cell('B', path(-4), path(4))))
  const [absolute, relative] = shapes(layout, 'A')
  assert.deepEqual(bounds([absolute]), [-2, -2, 22, 2])
  assert.deepEqual(bounds([relative]), [-4, -4, 24, 4])
})

test('rejects malformed record lengths, data types and trailing data', () => {
  const valid = stream(cell('A'))
  for (const bytes of [new Uint8Array(), new Uint8Array([0,4,0]), new Uint8Array([0,2,0,0]),
    new Uint8Array([0,5,0,2,0]), fixture().subarray(0,20), valid.subarray(0, -4),
    Uint8Array.from([...valid, 1]), stream(cell('A', record(0x0800, [0,0]), layer, datatype,
      xy(0, 0, 4, 0, 2, 2, 0, 0), record(0x1100)))]) {
    assert.throws(() => parseGds(bytes))
  }
  for (const offset of [3, 47, 95, valid.length - 1]) {
    const wrongType = valid.slice()
    wrongType[offset] ^= 1
    assert.throws(() => parseGds(wrongType), /data type/i)
  }
})

test('rejects incomplete elements, bad XY counts, open polygons and invalid arrays', () => {
  const bad = [
    element(0x0900, layer, datatype, xy(0, 0)),
    element(0x0900, layer, datatype, record(0x1003, quad(42))),
    element(0x0800, layer, datatype, xy(0, 0, 1, 0, 0, 1, 2, 1)),
    element(0x2d00, layer, record(0x2e02, pair(3)), xy(0, 0, 1, 0, 0, 1, 0, 0)),
    element(0x0c00, layer, record(0x1602, pair(3)), xy(0, 0)),
    element(0x0a00, ascii(0x1206, 'A'), xy(0, 0, 0, 0)),
    element(0x0b00, ascii(0x1206, 'A'), xy(0, 0, 0, 1, 1, 0)),
    element(0x0b00, ascii(0x1206, 'A'), record(0x1302, [0, 1, 0, 2]), xy(0, 0)),
    grid('A', 0, 1), grid('A', 2, -1),
  ]
  for (const item of bad) assert.throws(() => parseGds(stream(cell('TOP', item))))
})

test('rejects missing cells and cycles while allowing repeated references', () => {
  const top = cell('A', sref('B'), sref('B'))
  assert.throws(() => shapes(parseGds(stream(top)), 'A'), /Missing referenced cell/)
  assert.throws(() => shapes(parseGds(stream(top, cell('B', sref('A')))), 'A'), /Cyclic/)
  assert.equal(shapes(parseGds(stream(top, cell('B', label))), 'A').length, 2)
})

test('limits deep chains and cumulative work even when arrays contain no shapes', () => {
  const chain = Array.from({length: 200}, (_, i) => cell(String(i), sref(String(i + 1))))
  assert.throws(() => shapes(parseGds(stream(...chain, cell('200'))), '0'), /deep/)
  assert.throws(() => shapes(parseGds(stream(cell('A', grid('B', 32767, 4)), cell('B'))), 'A'), /too large/)
  const empty = parseGds(stream(cell('A', grid('B', 100, 100)), cell('B', grid('C', 100, 100)), cell('C')))
  assert.throws(() => shapes(empty, 'A'), /too large/)
})

test('host refreshes bytes after a malformed replacement and never writes edits', async () => {
  const host = mockEditorHost({bytes: Uint8Array.from(fixture())})
  const doc = await start()
  try {
    assert.equal(doc.value.layout?.top, 'TOP')
    const updates: string[] = []
    doc.onReplace(value => updates.push(value.layout?.top ?? value.error ?? ''))
    host.replace(new Uint8Array())
    await host.flush()
    host.replace(stream(cell('NEW', label)))
    await host.flush()
    assert.deepEqual(updates, ['The GDS file is empty.', 'NEW'])
    assert.equal(host.edits.length, 0)
  } finally {
    doc.dispose()
    host.dispose()
  }
})

test('accepts zero tape padding and rejects any nonzero trailing byte', () => {
  const padded=new Uint8Array(2048); padded.set(fixture())
  assert.equal(parseGds(padded).top,'TOP')
  padded[2047]=1
  assert.throws(()=>parseGds(padded), /Data after ENDLIB/)
  assert.throws(()=>parseGds(Uint8Array.from([...fixture(),1])), /Data after ENDLIB/)
})

test('reads NODETYPE and UTF-8 names and labels', () => {
  const utf=(id:number, value:string) => { const b=Array.from(new TextEncoder().encode(value)); return record(id,[...b,...(b.length%2?[0]:[])]) }
  const node=element(0x1500,layer,record(0x2a02,pair(7)),xy(10,20))
  const text=element(0x0c00,layer,xy(1,2),utf(0x1906,'文字'))
  const structure=[...record(0x0502,Array(24).fill(0)),...utf(0x0606,'单元'),...node,...text,...record(0x0700)]
  const layout=parseGds(stream(structure))
  assert.equal(layout.top,'单元'); assert.deepEqual(layout.layers,['5:0','5:7'])
  assert.equal(layout.cells.get('单元')![1].text,'文字')
  assert.throws(()=>parseGds(stream(cell('A',element(0x1500,layer,record(0x2a03,pair(7)),xy(1,2))))),/data type/i)
  assert.throws(()=>parseGds(stream(cell('A',element(0x1500,layer,record(0x2a02,[0,1,0,2]),xy(1,2))))),/length/i)
})

test('rejects overflow of transformed finite coordinates', () => {
  const huge=record(0x1b05,[0x7f,0xff,0xff,0xff,0xff,0xff,0xff,0xff])
  const layout=parseGds(stream(cell('A',sref('B',huge)),cell('B',sref('C',huge)),cell('C',sref('D',huge)),cell('D',sref('E',huge)),cell('E',element(0x1500,layer,xy(2147483647,2147483647)))))
  assert.throws(()=>shapes(layout,'A'),/overflow|magnification/i)
})

test('supports path extensions, caps, text transforms and layer colors', () => {
  const extended=element(0x0900,layer,record(0x2102,pair(4)),record(0x3003,quad(3)),record(0x3103,quad(5)),xy(0,0,10,0))
  const text=element(0x0c00,layer,strans(0x8000),mag2,rotate90,xy(0,0),ascii(0x1906,'T'))
  const layout=parseGds(stream(cell('A',extended,text)))
  const [p,t]=shapes(layout,'A')
  assert.equal(p.element.pathType,4); assert.equal(p.element.beginExt,3); assert.equal(p.element.endExt,5)
  assert.deepEqual(pathPoints(p.points,4,3,5,1),[[-3,0],[15,0]])
  assert.equal(t.scale,2); assert.equal(t.reflect,true); assert.ok(Math.abs(t.angle-Math.PI/2)<1e-10)
  assert.equal(layerColors(['5:0','5:1']).get('5:1'),palette[1])
})


test('draws a single NODE marker and text transforms with path caps', () => {
  const node=element(0x1500,layer,xy(10,20))
  const text=element(0x0c00,layer,strans(0x8000),mag2,rotate90,xy(0,0),ascii(0x1906,'T'))
  const p=element(0x0900,layer,record(0x2102,pair(1)),xy(0,0,10,0))
  const items=shapes(parseGds(stream(cell('A',node,text,p))),'A')
  const calls:string[]=[]
  const ctx=new Proxy({} as CanvasRenderingContext2D,{get(target,key) { if(key in target) return target[key as keyof CanvasRenderingContext2D]; return (...args:unknown[])=>calls.push(`${String(key)}:${args.join(',')}`) },set(target,key,value) { Reflect.set(target,key,value); return true }})
  drawShape(ctx,items[0],'red',1,0,0)
  assert.ok(calls.includes('lineTo:13,-20')); assert.ok(calls.includes('lineTo:10,-17'))
  drawShape(ctx,items[1],'red',1,0,0)
  assert.ok(calls.includes(`rotate:${-Math.PI/2}`)); assert.ok(calls.includes('scale:1,-1')); assert.equal(ctx.font,'24px system-ui')
  drawShape(ctx,items[2],'red',1,0,0); assert.equal(ctx.lineCap,'round')
})


test('coalesces redraws, avoids backing reallocations and defers zero-size fit', () => {
  let width=10,height=20,writes=0
  const canvas={get width(){return width},set width(v:number){width=v;writes++},get height(){return height},set height(v:number){height=v;writes++}} as HTMLCanvasElement
  resizeBacking(canvas,10,20); assert.equal(writes,0)
  resizeBacking(canvas,11,20); assert.equal(writes,1)
  let callback:FrameRequestCallback=()=>{}, requests=0, draws=0
  const schedule=frameScheduler(cb=>{callback=cb;requests++;return requests},()=>draws++)
  schedule(); schedule(); assert.equal(requests,1); callback(0); assert.equal(draws,1); schedule(); assert.equal(requests,2)
  assert.equal(fitView([0,0,100,100],0,0),null)
  assert.deepEqual(fitView([0,0,100,100],140,140),{scale:1,ox:20,oy:120})
  assert.equal(primaryButton(0),true); assert.equal(primaryButton(2),false)
})

test('registers all requested extensions and uses a flexible toolbar layout', () => {
  const manifest=JSON.parse(readFileSync('orca-plugin.json','utf8'))
  assert.deepEqual(manifest.contributes.customEditors[0].extensions,['.gds','.gds2','.gdsii','.oas','.oasis'])
  const main=readFileSync('editor/main.ts','utf8')
  assert.ok(main.includes('#content{display:flex;flex:1;min-height:0}'))
  assert.ok(main.includes('if(pendingFit) fit()'))
})

if (existsSync('editor/pkg/gds_preview_wasm_bg.wasm')) test('Rust WASM binary compiles GDS scenes and enforces strict validation parity', () => {
  const wasmBytes = readFileSync('editor/pkg/gds_preview_wasm_bg.wasm')
  initSync({ module: wasmBytes })

  const packed = compile_gds_scene(fixture())
  assert.ok(packed instanceof Uint8Array && packed.byteLength > 16)
  // Binary header magic "GDS2"
  assert.equal(String.fromCharCode(packed[0], packed[1], packed[2], packed[3]), 'GDS2')

  // Rejects empty & malformed GDS streams with matching messages
  assert.throws(() => compile_gds_scene(new Uint8Array()), /empty/i)
  assert.throws(() => compile_gds_scene(Uint8Array.from([...fixture(), 1])), /ENDLIB/)

  // WASM click-to-inspect picking on the compiled binary scene (SREF'd LEAF + TOP path)
  const hitLeaf = pick_in_compiled_scene(packed, 'TOP', 900, 900, 10) as {
    cell: string; kind: string; layer: string; bbox: Float64Array; width: number; height: number
  } | null
  assert.ok(hitLeaf)
  assert.equal(hitLeaf.cell, 'LEAF')
  assert.equal(hitLeaf.kind, 'boundary')
  assert.equal(hitLeaf.layer, '1:0')
  assert.deepEqual(Array.from(hitLeaf.bbox), [500, 500, 1500, 1500])
  assert.equal(hitLeaf.width, 1000)
  assert.equal(hitLeaf.height, 1000)

  const hitPath = pick_in_compiled_scene(packed, 'TOP', 200, 10, 5) as {
    cell: string; kind: string; layer: string; pathWidth: number
  } | null
  assert.ok(hitPath)
  assert.equal(hitPath.cell, 'TOP')
  assert.equal(hitPath.kind, 'path')
  assert.equal(hitPath.layer, '2:1')
  assert.equal(hitPath.pathWidth, 100)

  assert.equal(pick_in_compiled_scene(packed, 'TOP', -500, -500, 10), null)
})

test('sync deferParse preserves raw bytes and overlay draws crisp text and node markers', async () => {
  const raw = decodeRaw({ kind: 'bytes', bytes: fixture().buffer })
  assert.ok(raw.bytes instanceof Uint8Array && raw.bytes.length === fixture().length)
  assert.equal(decodeRaw({ kind: 'text', text: 'bad' }).error, 'Expected a binary GDS document.')

  const host = mockEditorHost({ bytes: Uint8Array.from(fixture()) })
  const doc = await start({ deferParse: true })
  try {
    assert.ok(doc.value.bytes instanceof Uint8Array && doc.value.bytes.length === fixture().length)
    assert.equal(doc.value.layout, undefined)
  } finally {
    doc.dispose()
    host.dispose()
  }

  const calls: string[] = []
  const ctx = new Proxy({} as CanvasRenderingContext2D, {
    get(target, key) {
      if (key in target) return target[key as keyof CanvasRenderingContext2D]
      return (...args: unknown[]) => calls.push(`${String(key)}:${args.join(',')}`)
    },
    set(target, key, value) { Reflect.set(target, key, value); return true }
  })
  drawOverlayItem(ctx, { isText: false, layerIdx: 0, x: 10, y: 20, scale: 1, angle: 0, reflect: false, text: '' }, '#59c3ff', 1, 0, 0)
  assert.ok(calls.includes('lineTo:13,-20'))
  assert.ok(calls.includes('lineTo:10,-17'))
  drawOverlayItem(ctx, { isText: true, layerIdx: 0, x: 0, y: 0, scale: 2, angle: Math.PI / 2, reflect: true, text: 'T' }, '#59c3ff', 1, 0, 0)
  assert.ok(calls.includes(`rotate:${-Math.PI / 2}`))
  assert.ok(calls.includes('scale:1,-1'))
  assert.equal(ctx.font, '24px system-ui')
})

test('ruler measures delta X, delta Y and Euclidean distance in user units and draws overlays', () => {
  const layout = parseGds(fixture())
  const unit = unitInfoFromGds(layout.units)
  assert.equal(unit.label, 'μm')
  assert.ok(Math.abs(unit.scale - 1e-3) < 1e-12)
  assert.equal(unitInfoFromGds([]).label, 'DBU')
  assert.equal(unitInfoFromGds([0.01]).label, 'uu')

  const m = measureRuler({ p1: { x: 0, y: 0 }, p2: { x: 3000, y: 4000 } }, unit)
  assert.ok(Math.abs(m.dx - 3) < 1e-9)
  assert.ok(Math.abs(m.dy - 4) < 1e-9)
  assert.ok(Math.abs(m.dist - 5) < 1e-9)
  assert.equal(m.unit, 'μm')
  assert.equal(formatNum(-0), '0')

  const calls: string[] = []
  const ctx = new Proxy({} as CanvasRenderingContext2D, {
    get(target, key) {
      if (key === 'measureText') return (t: string) => ({ width: t.length * 6 })
      if (key in target) return target[key as keyof CanvasRenderingContext2D]
      return (...args: unknown[]) => calls.push(`${String(key)}:${args.join(',')}`)
    },
    set(target, key, value) { Reflect.set(target, key, value); return true }
  })
  drawRulers(
    ctx,
    [{ p1: { x: 0, y: 0 }, p2: { x: 3000, y: 4000 } }],
    { p1: { x: 1000, y: 1000 }, p2: { x: 2000, y: 1000 } },
    unit,
    0.1,
    10,
    500,
  )
  assert.ok(calls.some(c => c.startsWith('fillText:D: 5 μm  ΔX: 3  ΔY: 4')))
  assert.ok(calls.some(c => c.startsWith('fillText:D: 1 μm  ΔX: 1  ΔY: 0')))
})

test('parses KLayout .lyp XML and JSON layer styles and resolves wildcards', () => {
  const lyp = `<?xml version="1.0" encoding="utf-8"?>
  <layer-properties>
    <!-- sample KLayout lyp -->
    <properties>
      <frame-color>#ff0000</frame-color>
      <fill-color>#ff6666</fill-color>
      <dither-pattern>I0</dither-pattern>
      <visible>true</visible>
      <name>M1 &amp; Power</name>
      <source>1/0@1</source>
    </properties>
    <properties>
      <group-members>
        <properties>
          <frame-color>#00ff88</frame-color>
          <fill-color>#00ff88</fill-color>
          <dither-pattern>I1</dither-pattern>
          <visible>false</visible>
          <name>Via</name>
          <source>2/*@1</source>
        </properties>
        <properties>
          <frame-color>#80112233</frame-color>
          <fill-color>#112233</fill-color>
          <width>0</width>
          <transparent>true</transparent>
          <source>3/0-1</source>
        </properties>
      </group-members>
    </properties>
  </layer-properties>`

  const parsedLyp = parseLayerStyleFile(lyp, 'tech.lyp')
  assert.equal(parsedLyp.format, 'lyp')
  const s1 = resolveLayerStyle('1:0', '#ffffff', parsedLyp)
  assert.equal(s1.name, 'M1 & Power')
  assert.equal(s1.fillColor, '#ff6666')
  assert.equal(s1.outlineColor, '#ff0000')
  assert.equal(s1.fillOpacity, 0.65)
  assert.equal(s1.outlineOpacity, 1)
  assert.equal(s1.visible, true)

  const s2 = resolveLayerStyle('2:9', '#ffffff', parsedLyp)
  assert.equal(s2.name, 'Via')
  assert.equal(s2.fillOpacity, 0) // I1 hollow
  assert.equal(s2.outlineColor, '#00ff88')
  assert.equal(s2.visible, false)

  const s3 = resolveLayerStyle('3:1', '#ffffff', parsedLyp)
  assert.equal(s3.outlineOpacity, 0) // width=0
  assert.ok(s3.fillOpacity <= 0.25)

  assert.throws(() => parseLypStyles('<not-lyp/>'), /Invalid KLayout/)

  const jsonMap = JSON.stringify({
    '1:0': '#abcdef',
    '2/1': { name: 'Poly', fillColor: '#e040fb', outlineColor: '#ffffff', opacity: 0.75, outline: false },
    '5/*': { color: '#0f0', opacity: 0.2, outlineOpacity: 0.8 },
  })
  const parsedJson = parseLayerStyleFile(jsonMap, 'layers.json')
  assert.equal(parsedJson.format, 'json')
  assert.equal(resolveLayerStyle('1:0', '#000000', parsedJson).fillColor, '#abcdef')
  const poly = resolveLayerStyle('2:1', '#000000', parsedJson)
  assert.equal(poly.name, 'Poly')
  assert.equal(poly.fillOpacity, 0.75)
  assert.equal(poly.outlineOpacity, 0)
  assert.equal(resolveLayerStyle('5:42', '#000000', parsedJson).fillColor, '#00ff00')

  const jsonArr = parseJsonStyles(JSON.stringify({
    layers: [{ layer: 10, datatype: 2, color: '#123456', opacity: 0.5, outline: true }],
  }))
  assert.equal(resolveLayerStyle('10:2', '#000000', jsonArr).fillColor, '#123456')
  assert.throws(() => parseJsonStyles('{bad'), /Invalid JSON/)

  // Verify 2D fallback honors hollow & no-outline styles
  const items = shapes(parseGds(fixture()), 'LEAF')
  const calls: string[] = []
  const ctx = new Proxy({} as CanvasRenderingContext2D, {
    get(target, key) {
      if (key in target) return target[key as keyof CanvasRenderingContext2D]
      return (...args: unknown[]) => calls.push(`${String(key)}:${args.join(',')}`)
    },
    set(target, key, value) { Reflect.set(target, key, value); return true }
  })
  drawShape(ctx, items[0], { fillColor: '#ff0000', outlineColor: '#00ff00', fillOpacity: 0, outlineOpacity: 1 }, 1, 0, 0)
  assert.ok(!calls.some(c => c.startsWith('fill:')))
  assert.ok(calls.some(c => c.startsWith('stroke:')))
})

test('Go-to-XY parsing, camera centering and 2D click-to-inspect picking work accurately', () => {
  assert.deepEqual(parseXyInput('12.5, -3.25'), { x: 12.5, y: -3.25 })
  assert.deepEqual(parseXyInput(' (1.5  2.5) μm '), { x: 1.5, y: 2.5 })
  assert.equal(parseXyInput('bad'), null)
  assert.equal(parseXyInput('1, 2, 3'), null)

  const centered = centerViewOn(1000, 500, 2, 800, 600)
  assert.deepEqual(worldToScreen(1000, 500, 2, centered.ox, centered.oy), [400, 300])
  const back = screenToWorld(400, 300, 2, centered.ox, centered.oy)
  assert.ok(Math.abs(back.x - 1000) < 1e-9 && Math.abs(back.y - 500) < 1e-9)

  const layout = parseGds(fixture())
  const items = shapes(layout, 'TOP')
  const allVisible = new Set(layout.layers)

  // Picks SREF'd LEAF rectangle with defining cell name
  const hitLeaf = pickShape2d(items, allVisible, 900, 900, 10)
  assert.ok(hitLeaf)
  assert.equal(hitLeaf.cell, 'LEAF')
  assert.equal(hitLeaf.kind, 'boundary')
  assert.equal(hitLeaf.layer, '1:0')
  assert.deepEqual(hitLeaf.bbox, [500, 500, 1500, 1500])
  assert.equal(hitLeaf.width, 1000)
  assert.equal(hitLeaf.height, 1000)

  // Picks TOP path with path width
  const hitPath = pickShape2d(items, allVisible, 200, 10, 5)
  assert.ok(hitPath)
  assert.equal(hitPath.cell, 'TOP')
  assert.equal(hitPath.kind, 'path')
  assert.equal(hitPath.layer, '2:1')
  assert.equal(hitPath.pathWidth, 100)

  // Respects layer visibility and returns null on empty space
  assert.equal(pickShape2d(items, new Set(['2:1']), 900, 900, 10), null)
  assert.equal(pickShape2d(items, allVisible, -500, -500, 10), null)

  // Draws inspect highlight and Go-to-XY marker cleanly
  const calls: string[] = []
  const ctx = new Proxy({} as CanvasRenderingContext2D, {
    get(target, key) {
      if (key in target) return target[key as keyof CanvasRenderingContext2D]
      return (...args: unknown[]) => calls.push(`${String(key)}:${args.join(',')}`)
    },
    set(target, key, value) { Reflect.set(target, key, value); return true }
  })
  drawInspectHighlight(ctx, hitLeaf, 1, 0, 0)
  drawGoToMarker(ctx, { x: 100, y: 200 }, 1, 0, 0)
  assert.ok(calls.some(c => c.startsWith('strokeRect:')))
  assert.ok(calls.some(c => c.startsWith('arc:')))

  // Main UI wires ruler shortcut, style import, Go-to-XY, and inspector
  const main = readFileSync('editor/main.ts', 'utf8')
  assert.ok(main.includes('id="ruler"') && main.includes('id="clear-rulers"'))
  assert.ok(main.includes('id="style-file"') && main.includes('id="goto-xy"'))
  assert.ok(main.includes('id="inspector"'))
})

// ---- Synthetic OASIS (SEMI P39) fixture builder for TypeScript / WASM integration tests ----
function oasUint(out: number[], v: number) {
  let n = v >>> 0
  do {
    let b = n & 0x7f
    n >>>= 7
    if (n) b |= 0x80
    out.push(b)
  } while (n)
}
function oasInt(out: number[], v: number) {
  const neg = v < 0
  let mag = Math.abs(v)
  let b = (neg ? 1 : 0) | ((mag & 0x3f) << 1)
  mag = Math.floor(mag / 64)
  if (mag) b |= 0x80
  out.push(b)
  while (mag) {
    let nb = mag & 0x7f
    mag = Math.floor(mag / 128)
    if (mag) nb |= 0x80
    out.push(nb)
  }
}
function oasGdelta(out: number[], dx: number, dy: number) {
  const xneg = dx < 0
  let xmag = Math.abs(dx)
  let b = 1 | (xneg ? 2 : 0) | ((xmag & 0x1f) << 2)
  xmag = Math.floor(xmag / 32)
  if (xmag) b |= 0x80
  out.push(b)
  while (xmag) {
    let nb = xmag & 0x7f
    xmag = Math.floor(xmag / 128)
    if (xmag) nb |= 0x80
    out.push(nb)
  }
  oasInt(out, dy)
}
function oasStr(out: number[], s: string) {
  const enc = Array.from(new TextEncoder().encode(s))
  oasUint(out, enc.length)
  out.push(...enc)
}
function oasisFixture(compressed = false): Uint8Array {
  const out: number[] = Array.from(new TextEncoder().encode('%SEMI-OASIS\r\n'))
  // START (1): version "1.0", unit 1000 DBU/um, offset-flag 1
  out.push(1)
  oasStr(out, '1.0')
  out.push(0); oasUint(out, 1000)
  oasUint(out, 1)

  // Compressed LEAF cell inside CBLOCK (34)
  const leafInner: number[] = []
  leafInner.push(13); oasUint(leafInner, 0) // CELL ref-num 0 ("LEAF")
  // RECTANGLE (20): layer=1, dt=0, w=1000, h=1000, x=0, y=0
  leafInner.push(20, 0x7b)
  oasUint(leafInner, 1); oasUint(leafInner, 0)
  oasUint(leafInner, 1000); oasUint(leafInner, 1000)
  oasInt(leafInner, 0); oasInt(leafInner, 0)
  const leafCompressed = deflateRawSync(Uint8Array.from(leafInner))
  if (compressed) {
    out.push(34)
    oasUint(out, 0)
    oasUint(out, leafInner.length)
    oasUint(out, leafCompressed.length)
    out.push(...leafCompressed)
  } else out.push(...leafInner)

  // CELL "TOP" (14)
  out.push(14); oasStr(out, 'TOP')
  // PATH (22): layer=2, dt=1, halfwidth=50 (width=100), half-width extensions (0x08|0x02), x=0, y=0 -> (2000, 0)
  out.push(22, 0xff & ~0x04)
  oasUint(out, 2); oasUint(out, 1)
  oasUint(out, 50)
  out.push(0x08 | 0x02)
  out.push(4); oasUint(out, 1); oasGdelta(out, 2000, 0)
  oasInt(out, 0); oasInt(out, 0)
  // PLACEMENT (17): LEAF ref-num 0 at (500, 500)
  out.push(17, 0x80 | 0x40 | 0x20 | 0x10)
  oasUint(out, 0)
  oasInt(out, 500); oasInt(out, 500)
  // TEXT (19): ref-num 0 ("PIN1"), layer=3, dt=0, x=100, y=200
  out.push(19, 0x40 | 0x20 | 0x10 | 0x08 | 0x02 | 0x01)
  oasUint(out, 0)
  oasUint(out, 3); oasUint(out, 0)
  oasInt(out, 100); oasInt(out, 200)

  // Deferred CELLNAME and TEXTSTRING tables before END
  out.push(3); oasStr(out, 'LEAF')
  out.push(5); oasStr(out, 'PIN1')

  // END (2)
  out.push(2)
  for (let i = 0; i < 12; i++) oasUint(out, 0)
  oasUint(out, 240)
  out.push(...Array(240).fill(0))
  oasUint(out, 0)
  return Uint8Array.from(out)
}

test('OASIS offline parsing, inspection, ruler, and styling work without WASM', async () => {
  setOasisParser(null)

  const oas = oasisFixture()
  assert.equal(isOasisBytes(oas), true)
  assert.equal(isOasisBytes(fixture()), false)
  assert.equal(isOasisFileType('oas'), true)
  assert.equal(isOasisFileType('.OAS'), true)
  assert.equal(isOasisFileType('chip.oas'), true)
  assert.equal(isOasisFileType('chip.OASIS'), true)
  assert.equal(isOasisFileType('oasis'), true)
  assert.equal(isOasisFileType('gds'), false)
  assert.equal(detectLayoutFormat(oas), 'oasis')
  assert.equal(detectLayoutFormat(new Uint8Array(), 'oas'), 'oasis')
  assert.equal(detectLayoutFormat(fixture(), 'gds'), 'gds')

  assert.throws(() => parseLayout(oasisFixture(true)), /CBLOCK.*not supported/)

  // 2D fallback + Ruler + .lyp styling + Inspect on parsed OASIS layout
  const layout = parseLayout(oas, 'oas')
  assert.equal(layout.top, 'TOP')
  assert.deepEqual(layout.layers, ['1:0', '2:1', '3:0'])
  const unit = unitInfoFromGds(layout.units)
  assert.equal(unit.label, 'μm')
  assert.ok(Math.abs(unit.scale - 1e-3) < 1e-12)
  const items = shapes(layout, 'TOP')
  assert.deepEqual(bounds(items), [-50, -50, 2050, 1500])
  const hit2d = pickShape2d(items, new Set(layout.layers), 900, 900, 10)
  assert.ok(hit2d && hit2d.cell === 'LEAF' && hit2d.layer === '1:0')

  const lyp = parseLypStyles(`<layer-properties><properties><fill-color>#123456</fill-color><source>1/0@1</source></properties></layer-properties>`)
  assert.equal(resolveLayerStyle(layout.layers[0], '#ffffff', lyp).fillColor, '#123456')

  // Host session preserves fileType='oas' in both deferParse and 2D fallback modes
  const host = mockEditorHost({ bytes: Uint8Array.from(oas) }, { fileType: 'oas' })
  const doc = await start({ deferParse: true })
  try {
    assert.equal(doc.value.fileType, 'oas')
    assert.equal(doc.value.bytes?.length, oas.length)
  } finally {
    doc.dispose()
    host.dispose()
  }

  const host2d = mockEditorHost({ bytes: Uint8Array.from(oas) }, { fileType: 'oas' })
  const doc2d = await start()
  try {
    assert.equal(doc2d.value.layout?.top, 'TOP')
    assert.equal(doc2d.value.fileType, 'oas')
  } finally {
    doc2d.dispose()
    host2d.dispose()
  }

  // Malformed .oas rejected cleanly
  assert.throws(() => parseLayout(new Uint8Array(), 'oas'), /OASIS/i)
  assert.throws(() => parseLayout(Uint8Array.from([1, 2, 3, 4]), 'oas'), /OASIS/i)
})

function rect(layerNum: number, dt: number, x0: number, y0: number, x1: number, y1: number) {
  return element(0x0800, record(0x0d02, pair(layerNum)), record(0x0e02, pair(dt)), xy(x0, y0, x1, y0, x1, y1, x0, y1, x0, y0))
}
function srefAt(name: string, x: number, y: number) {
  return element(0x0a00, ascii(0x1206, name), xy(x, y))
}
function deepHierarchyFixture(): Uint8Array {
  const arefPad = element(0x0b00, ascii(0x1206, 'PAD'), record(0x1302, [0, 2, 0, 2]), xy(200, 0, 240, 0, 200, 40))
  return stream(
    cell('LEAF_VIA', rect(1, 0, 0, 0, 30, 30), label),
    cell('PAD', rect(2, 0, 0, 0, 10, 10)),
    cell('MID', rect(3, 0, 0, 0, 20, 20), srefAt('LEAF_VIA', 40, 40), arefPad),
    cell('TOP', rect(4, 0, 0, 0, 50, 50), srefAt('MID', 100, 0), srefAt('MID', 500, 0)),
    cell('ORPHAN', rect(5, 0, 0, 0, 5, 5)),
  )
}

test('Cell hierarchy tree building, cycle handling, search filtering, and instance lookup', () => {
  const layout = parseGds(deepHierarchyFixture())
  const graph = buildHierarchyFromLayout(layout)
  assert.equal(graph.top, 'TOP')
  assert.deepEqual(graph.roots, ['TOP', 'ORPHAN'])
  assert.equal(maxHierarchyDepth(graph, 'TOP'), 2)
  assert.equal(maxHierarchyDepth(graph, 'MID'), 1)
  assert.equal(maxHierarchyDepth(graph, 'LEAF_VIA'), 0)

  const tree = buildHierarchyTree(graph)
  assert.equal(tree.length, 2)
  assert.equal(tree[0].name, 'TOP')
  assert.equal(tree[0].elementCount, 1)
  assert.equal(tree[0].children.length, 1)
  const mid = tree[0].children[0]
  assert.equal(mid.name, 'MID')
  assert.equal(mid.instances, 2)
  assert.equal(mid.depth, 1)
  assert.equal(mid.path, 'TOP/MID')
  assert.equal(mid.children[0].name, 'LEAF_VIA')
  assert.equal(mid.children[0].instances, 1)
  assert.equal(mid.children[1].name, 'PAD')
  assert.equal(mid.children[1].instances, 4)

  // Search filtering preserves ancestor paths and reports accurate match count
  const { nodes: viaMatches, matchCount } = filterHierarchyTree(tree, 'VIA')
  assert.equal(matchCount, 1)
  assert.equal(viaMatches.length, 1)
  assert.equal(viaMatches[0].node.name, 'TOP')
  assert.equal(viaMatches[0].matched, false)
  assert.equal(viaMatches[0].hasMatchingDescendant, true)
  assert.equal(viaMatches[0].children[0].node.name, 'MID')
  assert.equal(viaMatches[0].children[0].children.length, 1)
  assert.equal(viaMatches[0].children[0].children[0].node.name, 'LEAF_VIA')
  assert.equal(viaMatches[0].children[0].children[0].matched, true)

  // Empty query keeps full tree; missing query returns empty
  assert.equal(filterHierarchyTree(tree, '').nodes.length, 2)
  assert.equal(filterHierarchyTree(tree, 'does_not_exist').matchCount, 0)
  assert.equal(filterHierarchyTree(tree, 'does_not_exist').nodes.length, 0)

  // Cycle-safe and missing-ref-safe tree building
  const cyclic = parseGds(stream(cell('A', sref('B'), sref('GHOST')), cell('B', sref('A'))))
  const cyclicGraph = buildHierarchyFromLayout(cyclic)
  assert.equal(maxHierarchyDepth(cyclicGraph, 'A'), 1)
  const cyclicTree = buildHierarchyTree(cyclicGraph)
  assert.equal(cyclicTree[0].name, 'A')
  assert.equal(cyclicTree[0].children[0].children[0].cyclic, true)
  assert.equal(cyclicTree[0].children[1].name, 'GHOST')
  assert.equal(cyclicTree[0].children[1].missing, true)

  // Find all instances of LEAF_VIA inside TOP for click-to-zoom & highlight
  const highlight = findCellInstances2d(layout, 'TOP', 'LEAF_VIA')
  assert.equal(highlight.count, 2)
  assert.equal(highlight.boxes.length, 2)
  assert.deepEqual(highlight.bounds, [140, 40, 570, 70])
  assert.equal(findCellInstances2d(layout, 'MID', 'ORPHAN').count, 0)
})

test('Depth truncation and Box mode fallback work consistently across Canvas 2D and WASM/wgpu', () => {
  const bytes = deepHierarchyFixture()
  const layout = parseGds(bytes)

  // 2D fallback: Full depth
  const full2d = shapes(layout, 'TOP')
  assert.deepEqual(bounds(full2d), [0, 0, 730, 70])
  assert.ok(full2d.some(s => s.cell === 'LEAF_VIA' && s.element.kind === 'boundary'))
  assert.ok(full2d.some(s => s.cell === 'PAD'))

  // 2D fallback: Depth 0 without Box mode truncates all subcells
  const d0Trunc = shapes(layout, 'TOP', { maxDepth: 0, boxMode: false })
  assert.equal(d0Trunc.length, 1)
  assert.equal(d0Trunc[0].cell, 'TOP')
  assert.deepEqual(bounds(d0Trunc), [0, 0, 50, 50])

  // 2D fallback: Depth 0 with Box mode replaces each MID placement with its hierarchical bounding box
  const d0Box = shapes(layout, 'TOP', { maxDepth: 0, boxMode: true })
  assert.equal(d0Box.length, 3)
  const boxes = d0Box.filter(s => s.element.kind === 'cell_box')
  assert.equal(boxes.length, 2)
  assert.equal(boxes[0].element.name, 'MID')
  assert.deepEqual(bounds(d0Box), [0, 0, 730, 70])

  // 2D fallback: Depth 1 with Box mode expands MID and boxes LEAF_VIA (2) + PAD (8)
  const d1Box = shapes(layout, 'TOP', { maxDepth: 1, boxMode: true })
  assert.equal(d1Box.filter(s => s.element.kind === 'cell_box').length, 10)
  assert.equal(d1Box.filter(s => s.cell === 'MID' && s.element.kind === 'boundary').length, 2)

  // 2D picking on collapsed cell boxes works even with all GDS layers hidden
  const pickedBox = pickShape2d(d0Box, new Set(), 200, 35, 2)
  assert.ok(pickedBox)
  assert.equal(pickedBox.kind, 'cell_box')
  assert.equal(pickedBox.cell, 'MID')
  assert.deepEqual(pickedBox.bbox, [100, 0, 330, 70])

  // Canvas 2D drawing of collapsed boxes, box labels, and cell instance highlights
  const calls: string[] = []
  const ctx = new Proxy({} as CanvasRenderingContext2D, {
    get(target, key) {
      if (key === 'measureText') return (t: string) => ({ width: t.length * 6 })
      if (key in target) return target[key as keyof CanvasRenderingContext2D]
      return (...args: unknown[]) => calls.push(`${String(key)}:${args.join(',')}`)
    },
    set(target, key, value) { Reflect.set(target, key, value); return true }
  })
  drawShape(ctx, boxes[0], '#78b7ff', 1, 0, 0)
  drawCollapsedBoxLabels(ctx, [{ cellName: 'MID', minX: 100, minY: 0, maxX: 330, maxY: 70, depth: 1 }], 1, 0, 0)
  drawCellHighlight(ctx, findCellInstances2d(layout, 'TOP', 'LEAF_VIA'), 1, 0, 0)
  assert.ok(calls.some(c => c.startsWith('fillText:MID,')))
  assert.ok(calls.some(c => c.startsWith('fillText:LEAF_VIA (×2)')))

  if (existsSync('editor/pkg/gds_preview_wasm_bg.wasm')) {
  // WASM / wgpu compiled scene parity (GDSII + OASIS)
  const wasmBytes = readFileSync('editor/pkg/gds_preview_wasm_bg.wasm')
  initSync({ module: wasmBytes })
  const packed = compile_gds_scene(bytes)

  const wFull = inspect_compiled_scene_hierarchy(packed, 'TOP', null, true) as {
    hierarchy: CellHierarchyEntry[]; roots: string[]; maxHierarchyDepth: number
    instanceCount: number; collapsedBoxCount: number; bounds: Float64Array
  }
  assert.deepEqual(wFull.roots, ['TOP', 'ORPHAN'])
  assert.equal(wFull.maxHierarchyDepth, 2)
  assert.equal(wFull.instanceCount, 13)
  assert.equal(wFull.collapsedBoxCount, 0)
  assert.deepEqual(Array.from(wFull.bounds), [0, 0, 730, 70])

  const metaGraph = buildHierarchyFromMeta('TOP', wFull.hierarchy, wFull.roots)
  assert.equal(maxHierarchyDepth(metaGraph, 'TOP'), 2)
  assert.equal(buildHierarchyTree(metaGraph)[0].children[0].instances, 2)

  const wD0Trunc = inspect_compiled_scene_hierarchy(packed, 'TOP', 0, false) as {
    instanceCount: number; collapsedBoxCount: number; bounds: Float64Array
  }
  assert.equal(wD0Trunc.instanceCount, 1)
  assert.equal(wD0Trunc.collapsedBoxCount, 0)
  assert.deepEqual(Array.from(wD0Trunc.bounds), [0, 0, 50, 50])

  const wD0Box = inspect_compiled_scene_hierarchy(packed, 'TOP', 0, true) as {
    instanceCount: number; collapsedBoxCount: number; bounds: Float64Array
    collapsedBoxes: Array<{ cellName: string; depth: number; minX: number; minY: number; maxX: number; maxY: number }>
  }
  assert.equal(wD0Box.instanceCount, 3)
  assert.equal(wD0Box.collapsedBoxCount, 2)
  assert.deepEqual(Array.from(wD0Box.bounds), [0, 0, 730, 70])
  assert.equal(wD0Box.collapsedBoxes[0].cellName, 'MID')

  // OASIS scene also supports hierarchy depth & box mode seamlessly
  const packedOas = compile_layout_scene(oasisFixture(), 'oas')
  const oasD0Box = inspect_compiled_scene_hierarchy(packedOas, 'TOP', 0, true) as {
    maxHierarchyDepth: number; collapsedBoxCount: number; collapsedBoxes: Array<{ cellName: string }>
  }
  assert.equal(oasD0Box.maxHierarchyDepth, 1)
  assert.equal(oasD0Box.collapsedBoxCount, 1)
  assert.equal(oasD0Box.collapsedBoxes[0].cellName, 'LEAF')

  }

  // Main UI wires cell hierarchy tree, search, depth selector, and box mode toggle
  const main = readFileSync('editor/main.ts', 'utf8')
  assert.ok(main.includes('id="depth"') && main.includes('id="box-mode"'))
  assert.ok(main.includes('id="cell-search"') && main.includes('id="cell-tree"'))
  assert.ok(main.includes('id="toggle-cells"'))
})

test('opens an uncompressed OASIS rectangle without WASM and validates END', () => {
  setOasisParser(null)
  const out = Array.from(new TextEncoder().encode('%SEMI-OASIS\r\n'))
  out.push(1); oasStr(out, '1.0'); out.push(0); oasUint(out, 1000); out.push(1)
  out.push(14); oasStr(out, 'TOP')
  out.push(20, 0x7b); oasUint(out, 1); oasUint(out, 2); oasUint(out, 20); oasUint(out, 10); oasInt(out, 3); oasInt(out, 4)
  out.push(2, ...Array(12).fill(0)); oasUint(out, 240); out.push(...Array(240).fill(0), 0)
  const bytes=Uint8Array.from(out), layout=parseLayout(bytes)
  assert.equal(layout.top, 'TOP')
  assert.deepEqual(layout.layers, ['1:2'])
  assert.deepEqual(bounds(shapes(layout, 'TOP')), [3, 4, 23, 14])
  assert.throws(() => parseLayout(bytes.subarray(0, bytes.length-1)), /OASIS/)
  assert.throws(() => parseLayout(Uint8Array.from([...bytes, 0])), /trailing/)
})

test('worker initialization errors fall back, while parse errors propagate', async () => {
  const { GdsGpuController } = await import('./gpu')
  const previous = globalThis.Worker
  let kind: 'initialization' | 'parse' = 'initialization'
  class FakeWorker {
    onmessage: ((event: {data: unknown}) => void) | null = null
    onerror: (() => void) | null = null
    postMessage(message: {id:number}) { queueMicrotask(() => this.onmessage?.({data:{id:message.id,ok:false,kind,error:'test failure'}})) }
    terminate() {}
  }
  globalThis.Worker = FakeWorker as unknown as typeof Worker
  const make = () => Object.assign(Object.create(GdsGpuController.prototype), {
    worker: null, workerFailed: false, nextReqId: 1, pending: new Map(),
    engine: { load_layout_bytes: () => ({top:'TOP',cells:['TOP'],layers:[],units:[]}) },
  }) as GdsGpuController
  try {
    assert.equal((await make().loadBytes(new Uint8Array([1]))).top, 'TOP')
    kind='parse'
    await assert.rejects(make().loadBytes(new Uint8Array([1])), /test failure/)
  } finally { globalThis.Worker=previous }
})


test('tracked files contain no non-image binary', () => {
  const paths=execFileSync('git',['ls-files','-z']).toString().split('\0').filter(Boolean)
  const bad=paths.filter(path => {
    const mime=execFileSync('file',['-b','--mime-type','--',path]).toString().trim()
    return !/^(text\/|application\/(json|xml|javascript|x-yaml|toml|x-empty)|image\/)/.test(mime)
  })
  assert.deepEqual(bad, [])
})

test('offline OASIS decodes geometry, repetitions, modal coordinates, and deferred references', () => {
  const out=Array.from(new TextEncoder().encode('%SEMI-OASIS\r\n'))
  out.push(1); oasStr(out,'1.0'); out.push(0); oasUint(out,1000); out.push(1)
  out.push(11); oasStr(out,'M1'); out.push(3,1,0)
  out.push(13,0)
  out.push(20,0x7b,1,0,100,50); oasInt(out,0); oasInt(out,0)
  out.push(23,0x7b,2,1); oasUint(out,100); oasUint(out,40); oasInt(out,10); oasInt(out,-10); oasInt(out,0); oasInt(out,100)
  out.push(26,0xd8,16); oasUint(out,30); oasInt(out,200); oasInt(out,100)
  out.push(21,0x3b,3,0,0,4); for(const d of [20,10,-10,20])oasInt(out,d);oasInt(out,300);oasInt(out,0)
  out.push(27,0x3b,4,0,10);oasInt(out,350);oasInt(out,30)
  out.push(14);oasStr(out,'TOP')
  out.push(22,0xfb,5,2,5,15);oasInt(out,2);oasInt(out,3);out.push(4,1);oasGdelta(out,40,0);oasInt(out,0);oasInt(out,0)
  out.push(19,0x7b,0,6,0);oasInt(out,10);oasInt(out,20)
  out.push(17,0xf8,0);oasInt(out,500);oasInt(out,500);out.push(1,0,0,50,60)
  out.push(3);oasStr(out,'LEAF');out.push(5);oasStr(out,'PIN')
  out.push(28,0x14);oasStr(out,'property');out.push(10);oasStr(out,'value');out.push(29)
  out.push(2,...Array(12).fill(0));oasUint(out,240);out.push(...Array(240).fill(0),0)
  const layout=parseLayout(Uint8Array.from(out)); assert.equal(layout.top,'TOP')
  assert.deepEqual(layout.layers,['1:0','2:1','3:0','4:0','5:2','6:0'])
  assert.equal(layout.cells.get('LEAF')?.length,5)
  const top=layout.cells.get('TOP')!;assert.equal(top.length,6);assert.equal(top[0].kind,'path');assert.equal(top[0].beginExt,2);assert.equal(top[0].endExt,3);assert.equal(top[1].text,'PIN')
  assert.deepEqual(top.slice(2).map(e=>e.xy[0]),[[500,500],[550,500],[500,560],[550,560]])
  assert.equal(shapes(layout,'TOP').length,22)
})


test('offline OASIS validates both signature schemes and rejects tampering', () => {
  for (const scheme of [1,2]) {
    const out=Array.from(new TextEncoder().encode('%SEMI-OASIS\r\n'))
    out.push(1);oasStr(out,'1.0');out.push(0,1,1,14);oasStr(out,'TOP')
    out.push(2,...Array(12).fill(0));oasUint(out,236);out.push(...Array(236).fill(0),scheme)
    let value=scheme===1?0xffffffff:0
    for (const b of out.slice(13)) { value=scheme===2?(value+b)>>>0:(value^b)>>>0; if(scheme===1) for(let i=0;i<8;i++) value=((value>>>1)^((value&1)?0xedb88320:0))>>>0 }
    if(scheme===1)value=(~value)>>>0
    out.push(value&255,(value>>>8)&255,(value>>>16)&255,value>>>24)
    assert.equal(parseLayout(Uint8Array.from(out)).top,'TOP')
    out[out.length-1]^=1
    assert.throws(()=>parseLayout(Uint8Array.from(out)),/signature/)
  }
})
