import type { Point, Shape } from './gds'
import { pathPoints } from './render'

export type WorldPoint = { x: number; y: number }

export type UnitInfo = {
  /** Multiply DBU by `scale` to obtain user units (μm when GDS meters/DBU is present). */
  scale: number
  label: string
}

export type Ruler = {
  p1: WorldPoint
  p2: WorldPoint
}

export type RulerMeasurement = {
  dxDbu: number
  dyDbu: number
  distDbu: number
  dx: number
  dy: number
  dist: number
  unit: string
}

export type InspectResult = {
  cell: string
  kind: string
  layer: string
  layerIdx?: number
  bbox: [number, number, number, number]
  width: number
  height: number
  pathWidth?: number
  text?: string
  vertexCount?: number
}

export function unitInfoFromGds(units?: number[]): UnitInfo {
  if (units && units.length >= 2 && Number.isFinite(units[1]) && units[1] > 0) {
    return { scale: units[1] * 1e6, label: 'μm' }
  }
  if (units && units.length >= 1 && Number.isFinite(units[0]) && units[0] > 0) {
    return { scale: units[0], label: 'uu' }
  }
  return { scale: 1, label: 'DBU' }
}

export function formatNum(value: number): string {
  if (!Number.isFinite(value) || Math.abs(value) < 1e-12) return '0'
  const rounded = Number(value.toPrecision(6))
  if (Math.abs(rounded) >= 1e6 || (Math.abs(rounded) > 0 && Math.abs(rounded) < 1e-4)) {
    return rounded.toExponential(3).replace(/\.?0+e/, 'e')
  }
  return String(rounded)
}

export function formatUnit(valueDbu: number, unit: UnitInfo): string {
  return `${formatNum(valueDbu * unit.scale)} ${unit.label}`
}

export function screenToWorld(
  sx: number,
  sy: number,
  scale: number,
  ox: number,
  oy: number,
): WorldPoint {
  return { x: (sx - ox) / scale, y: (oy - sy) / scale }
}

export function worldToScreen(
  wx: number,
  wy: number,
  scale: number,
  ox: number,
  oy: number,
): [number, number] {
  return [ox + wx * scale, oy - wy * scale]
}

export function measureRuler(ruler: Ruler, unit: UnitInfo): RulerMeasurement {
  const dxDbu = ruler.p2.x - ruler.p1.x
  const dyDbu = ruler.p2.y - ruler.p1.y
  const distDbu = Math.hypot(dxDbu, dyDbu)
  return {
    dxDbu,
    dyDbu,
    distDbu,
    dx: dxDbu * unit.scale,
    dy: dyDbu * unit.scale,
    dist: distDbu * unit.scale,
    unit: unit.label,
  }
}

export function parseXyInput(raw: string): WorldPoint | null {
  const cleaned = raw
    .trim()
    .replace(/[()[\]]/g, '')
    .replace(/μm|um|uu|dbu/gi, '')
    .trim()
  if (!cleaned) return null
  const parts = cleaned.split(/[\s,;]+/).filter(Boolean)
  if (parts.length !== 2) return null
  const x = Number(parts[0])
  const y = Number(parts[1])
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null
  return { x, y }
}

export function centerViewOn(
  worldX: number,
  worldY: number,
  scale: number,
  width: number,
  height: number,
): { ox: number; oy: number } {
  return {
    ox: width / 2 - worldX * scale,
    oy: height / 2 + worldY * scale,
  }
}

function drawCrosshair(ctx: CanvasRenderingContext2D, x: number, y: number, r: number) {
  ctx.beginPath()
  ctx.moveTo(x - r, y)
  ctx.lineTo(x + r, y)
  ctx.moveTo(x, y - r)
  ctx.lineTo(x, y + r)
  ctx.stroke()
}

function drawBadge(ctx: CanvasRenderingContext2D, text: string, x: number, y: number) {
  ctx.save()
  ctx.font = '11px ui-monospace, SFMono-Regular, Menlo, monospace'
  const measured = typeof ctx.measureText === 'function' ? ctx.measureText(text).width : text.length * 6.5
  const padX = 6
  const h = 18
  const w = measured + padX * 2
  const bx = x - w / 2
  const by = y - h - 6
  ctx.fillStyle = 'rgba(18, 18, 22, 0.88)'
  ctx.strokeStyle = 'rgba(255, 209, 102, 0.85)'
  ctx.lineWidth = 1
  ctx.fillRect(bx, by, w, h)
  ctx.strokeRect(bx, by, w, h)
  ctx.fillStyle = '#ffe599'
  ctx.fillText(text, bx + padX, by + 13)
  ctx.restore()
}

function drawSingleRuler(
  ctx: CanvasRenderingContext2D,
  ruler: Ruler,
  unit: UnitInfo,
  scale: number,
  ox: number,
  oy: number,
  preview: boolean,
) {
  const [x1, y1] = worldToScreen(ruler.p1.x, ruler.p1.y, scale, ox, oy)
  const [x2, y2] = worldToScreen(ruler.p2.x, ruler.p2.y, scale, ox, oy)
  const m = measureRuler(ruler, unit)

  ctx.save()
  // Orthogonal ΔX / ΔY guide legs
  if (Math.abs(x2 - x1) > 4 && Math.abs(y2 - y1) > 4) {
    ctx.strokeStyle = preview ? 'rgba(255, 209, 102, 0.45)' : 'rgba(255, 209, 102, 0.6)'
    ctx.lineWidth = 1
    if (typeof ctx.setLineDash === 'function') ctx.setLineDash([4, 3])
    ctx.beginPath()
    ctx.moveTo(x1, y1)
    ctx.lineTo(x2, y1)
    ctx.lineTo(x2, y2)
    ctx.stroke()
    if (typeof ctx.setLineDash === 'function') ctx.setLineDash([])
  }

  // Main measurement vector
  ctx.strokeStyle = preview ? '#ffe599' : '#ffd166'
  ctx.lineWidth = 1.5
  ctx.beginPath()
  ctx.moveTo(x1, y1)
  ctx.lineTo(x2, y2)
  ctx.stroke()

  // Endpoint markers
  ctx.lineWidth = 1.25
  drawCrosshair(ctx, x1, y1, 5)
  drawCrosshair(ctx, x2, y2, 5)

  const label = `D: ${formatNum(m.dist)} ${m.unit}  ΔX: ${formatNum(m.dx)}  ΔY: ${formatNum(m.dy)}`
  drawBadge(ctx, label, (x1 + x2) / 2, (y1 + y2) / 2)
  ctx.restore()
}

export function drawRulers(
  ctx: CanvasRenderingContext2D,
  rulers: Ruler[],
  active: Ruler | null,
  unit: UnitInfo,
  scale: number,
  ox: number,
  oy: number,
) {
  for (const r of rulers) drawSingleRuler(ctx, r, unit, scale, ox, oy, false)
  if (active) drawSingleRuler(ctx, active, unit, scale, ox, oy, true)
}

export function drawGoToMarker(
  ctx: CanvasRenderingContext2D,
  target: WorldPoint,
  scale: number,
  ox: number,
  oy: number,
) {
  const [sx, sy] = worldToScreen(target.x, target.y, scale, ox, oy)
  ctx.save()
  ctx.strokeStyle = '#4de8ff'
  ctx.lineWidth = 1.5
  drawCrosshair(ctx, sx, sy, 10)
  ctx.beginPath()
  ctx.arc(sx, sy, 6, 0, Math.PI * 2)
  ctx.stroke()
  ctx.restore()
}

export function drawInspectHighlight(
  ctx: CanvasRenderingContext2D,
  inspected: InspectResult,
  scale: number,
  ox: number,
  oy: number,
) {
  const [minX, minY, maxX, maxY] = inspected.bbox
  const [x0, y0] = worldToScreen(minX, maxY, scale, ox, oy)
  const [x1, y1] = worldToScreen(maxX, minY, scale, ox, oy)
  const w = x1 - x0
  const h = y1 - y0
  ctx.save()
  ctx.strokeStyle = '#ffffff'
  ctx.lineWidth = 2
  if (w < 2 && h < 2) {
    drawCrosshair(ctx, (x0 + x1) / 2, (y0 + y1) / 2, 8)
  } else {
    ctx.strokeRect(x0, y0, w, h)
    ctx.strokeStyle = '#4de8ff'
    ctx.lineWidth = 1
    if (typeof ctx.setLineDash === 'function') ctx.setLineDash([4, 3])
    ctx.strokeRect(x0 - 2, y0 - 2, w + 4, h + 4)
    if (typeof ctx.setLineDash === 'function') ctx.setLineDash([])
  }
  ctx.restore()
}

function distToSegment(px: number, py: number, ax: number, ay: number, bx: number, by: number): number {
  const dx = bx - ax, dy = by - ay
  const lenSq = dx * dx + dy * dy
  if (lenSq <= 1e-18) return Math.hypot(px - ax, py - ay)
  const t = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / lenSq))
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy))
}

function pointInPolygon(px: number, py: number, pts: Point[]): boolean {
  if (pts.length < 3) return false
  let inside = false
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    const [xi, yi] = pts[i], [xj, yj] = pts[j]
    if ((yi > py) !== (yj > py) && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi) {
      inside = !inside
    }
  }
  return inside
}

/** Canvas 2D fallback element picker with identical semantics to Rust `CompiledView::pick_at`. */
export function pickShape2d(
  items: Shape[],
  visible: Set<string>,
  wx: number,
  wy: number,
  tol: number,
): InspectResult | null {
  const t = Math.max(0, tol)
  let best: { tier: number; area: number; dist: number; result: InspectResult } | null = null

  for (const item of items) {
    const e = item.element
    const isCellBox = e.kind === 'cell_box'
    const layerKey = isCellBox ? '-' : `${e.layer}:${e.datatype}`
    if (!isCellBox && !visible.has(layerKey)) continue

    const pts = e.kind === 'path'
      ? pathPoints(item.points, e.pathType, e.beginExt, e.endExt, item.scale)
      : item.points
    if (!pts.length) continue

    const pathWidth = e.kind === 'path'
      ? Math.abs(e.width) * (e.width < 0 ? 1 : item.scale)
      : undefined
    const pad = pathWidth !== undefined ? pathWidth * 0.5 : 0

    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity
    for (const [x, y] of pts) {
      minX = Math.min(minX, x - pad)
      minY = Math.min(minY, y - pad)
      maxX = Math.max(maxX, x + pad)
      maxY = Math.max(maxY, y + pad)
    }

    const margin = t * 2
    if (wx < minX - margin || wx > maxX + margin || wy < minY - margin || wy > maxY + margin) {
      continue
    }

    let hit: { tier: number; dist: number } | null = null
    if (isCellBox) {
      if (pointInPolygon(wx, wy, pts)) {
        hit = { tier: 3, dist: 0 }
      } else {
        let minD = Infinity
        for (let i = 1; i < pts.length; i++) {
          minD = Math.min(minD, distToSegment(wx, wy, pts[i - 1][0], pts[i - 1][1], pts[i][0], pts[i][1]))
        }
        if (minD <= t) hit = { tier: 3, dist: minD }
      }
    } else if (e.kind === 'boundary' || e.kind === 'box') {
      if (pointInPolygon(wx, wy, pts)) {
        hit = { tier: 1, dist: 0 }
      } else {
        let minD = Infinity
        for (let i = 1; i < pts.length; i++) {
          minD = Math.min(minD, distToSegment(wx, wy, pts[i - 1][0], pts[i - 1][1], pts[i][0], pts[i][1]))
        }
        if (minD <= t) hit = { tier: 2, dist: minD }
      }
    } else if (e.kind === 'path') {
      let minD = Infinity
      for (let i = 1; i < pts.length; i++) {
        minD = Math.min(minD, distToSegment(wx, wy, pts[i - 1][0], pts[i - 1][1], pts[i][0], pts[i][1]))
      }
      if (pad > 0 && minD <= pad) hit = { tier: 1, dist: minD }
      else if (minD <= pad + t) hit = { tier: 2, dist: Math.max(0, minD - pad) }
    } else if (e.kind === 'node') {
      if (pts.length === 1) {
        const d = Math.hypot(wx - pts[0][0], wy - pts[0][1])
        if (d <= t * 1.5) hit = { tier: 0, dist: d }
      } else {
        let minD = Infinity
        for (let i = 1; i < pts.length; i++) {
          minD = Math.min(minD, distToSegment(wx, wy, pts[i - 1][0], pts[i - 1][1], pts[i][0], pts[i][1]))
        }
        if (minD <= t) hit = { tier: 1, dist: minD }
      }
    } else if (e.kind === 'text') {
      const d = Math.hypot(wx - pts[0][0], wy - pts[0][1])
      if (d <= t * 2) hit = { tier: 0, dist: d }
    }

    if (!hit) continue
    const width = Math.max(0, maxX - minX)
    const height = Math.max(0, maxY - minY)
    const area = width * height
    const isBetter =
      !best ||
      hit.tier < best.tier ||
      (hit.tier === best.tier &&
        (area < best.area - 1e-9 || (Math.abs(area - best.area) <= 1e-9 && hit.dist < best.dist)))

    if (isBetter) {
      best = {
        tier: hit.tier,
        area,
        dist: hit.dist,
        result: {
          cell: item.cell ?? '',
          kind: e.kind,
          layer: layerKey,
          bbox: [minX, minY, maxX, maxY],
          width,
          height,
          ...(pathWidth !== undefined ? { pathWidth } : {}),
          ...(e.text ? { text: e.text } : {}),
          vertexCount: isCellBox ? 4 : e.xy.length,
        },
      }
    }
  }

  return best ? best.result : null
}
