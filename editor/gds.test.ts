import { assert, test, mockEditorHost } from 'orca/testing'
import { layerColors, palette, pathPoints, drawShape, resizeBacking, frameScheduler, fitView, primaryButton } from './render'
import { parseGds, shapes, bounds } from './gds'
import { start } from './sync'
import { readFileSync } from 'node:fs'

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
  assert.deepEqual(manifest.contributes.customEditors[0].extensions,['.gds','.gds2','.gdsii'])
  const main=readFileSync('editor/main.ts','utf8')
  assert.ok(main.includes('#content{display:flex;flex:1;min-height:0}'))
  assert.ok(main.includes('if(pendingFit) fit()'))
})
