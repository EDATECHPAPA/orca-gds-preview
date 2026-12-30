import { computeCellLocalBounds, type Layout } from './gds'
import { worldToScreen } from './inspect'

export type ChildRef = {
  name: string
  count: number
}

export type CellHierarchyEntry = {
  name: string
  elementCount: number
  children: ChildRef[]
}

export type CellHierarchyGraph = {
  top: string
  roots: string[]
  entries: Map<string, CellHierarchyEntry>
  order: string[]
}

export type HierarchyNode = {
  name: string
  instances: number
  depth: number
  path: string
  elementCount: number
  cyclic?: boolean
  missing?: boolean
  children: HierarchyNode[]
}

export type FilteredHierarchyNode = {
  node: HierarchyNode
  matched: boolean
  hasMatchingDescendant: boolean
  children: FilteredHierarchyNode[]
}

export type CellHighlight = {
  cellName: string
  bounds: [number, number, number, number] | null
  boxes: [number, number, number, number][]
  count: number
}

export type CollapsedBoxLabel = {
  cellName: string
  minX: number
  minY: number
  maxX: number
  maxY: number
  depth: number
}

const MAX_TREE_DEPTH = 128

function computeRoots(top: string, order: string[], entries: Map<string, CellHierarchyEntry>): string[] {
  const referenced = new Set<string>()
  for (const entry of entries.values()) {
    for (const child of entry.children) referenced.add(child.name)
  }

  const roots: string[] = []
  if (top && !referenced.has(top) && entries.has(top)) {
    roots.push(top)
  }
  for (const name of order) {
    if (!referenced.has(name) && !roots.includes(name)) {
      roots.push(name)
    }
  }
  if (!roots.length) {
    if (top && entries.has(top)) roots.push(top)
    else if (order.length) roots.push(order[0])
  }
  return roots
}

/** Builds a parent -> child hierarchy graph from a parsed 2D `Layout`. */
export function buildHierarchyFromLayout(layout: Layout): CellHierarchyGraph {
  const entries = new Map<string, CellHierarchyEntry>()
  const order: string[] = []

  for (const [name, elements] of layout.cells) {
    order.push(name)
    let elementCount = 0
    const children: ChildRef[] = []
    const childIndex = new Map<string, number>()

    for (const e of elements) {
      if (e.kind === 'sref' || e.kind === 'aref') {
        const n = e.kind === 'aref' ? Math.max(1, e.cols) * Math.max(1, e.rows) : 1
        const existing = childIndex.get(e.name)
        if (existing !== undefined) {
          children[existing].count += n
        } else {
          childIndex.set(e.name, children.length)
          children.push({ name: e.name, count: n })
        }
      } else {
        elementCount++
      }
    }
    entries.set(name, { name, elementCount, children })
  }

  const roots = computeRoots(layout.top, order, entries)
  return { top: layout.top, roots, entries, order }
}

/** Builds a `CellHierarchyGraph` from WASM `GpuLayoutMeta.hierarchy`. */
export function buildHierarchyFromMeta(
  top: string,
  rawEntries: CellHierarchyEntry[],
  rawRoots?: string[],
): CellHierarchyGraph {
  const entries = new Map<string, CellHierarchyEntry>()
  const order: string[] = []
  for (const entry of rawEntries) {
    order.push(entry.name)
    entries.set(entry.name, {
      name: entry.name,
      elementCount: entry.elementCount,
      children: entry.children.map(c => ({ name: c.name, count: c.count })),
    })
  }
  const roots = rawRoots && rawRoots.length ? [...rawRoots] : computeRoots(top, order, entries)
  return { top, roots, entries, order }
}

/** Computes the maximum non-cyclic hierarchy depth reachable from `rootName` (0 = leaf/flat cell). */
export function maxHierarchyDepth(graph: CellHierarchyGraph, rootName: string): number {
  const ancestors = new Set<string>()
  function dfs(name: string, depth: number): number {
    if (depth >= MAX_TREE_DEPTH) return depth
    const entry = graph.entries.get(name)
    if (!entry || !entry.children.length) return depth
    if (ancestors.has(name)) return Math.max(0, depth - 1)
    ancestors.add(name)
    let deepest = depth
    for (const child of entry.children) {
      if (graph.entries.has(child.name) && !ancestors.has(child.name)) {
        deepest = Math.max(deepest, dfs(child.name, depth + 1))
      }
    }
    ancestors.delete(name)
    return deepest
  }
  return dfs(rootName, 0)
}

/** Builds a cycle-safe tree forest for all roots (or for a single `rootName` if given). */
export function buildHierarchyTree(graph: CellHierarchyGraph, rootName?: string): HierarchyNode[] {
  const ancestors = new Set<string>()
  const visitedGlobal = new Set<string>()

  function expand(name: string, instances: number, depth: number, parentPath: string): HierarchyNode {
    const path = parentPath ? `${parentPath}/${name}` : name
    const entry = graph.entries.get(name)
    if (!entry) {
      return { name, instances, depth, path, elementCount: 0, missing: true, children: [] }
    }
    if (ancestors.has(name)) {
      return {
        name: entry.name,
        instances,
        depth,
        path,
        elementCount: entry.elementCount,
        cyclic: true,
        children: [],
      }
    }

    visitedGlobal.add(entry.name)
    const children: HierarchyNode[] = []
    if (depth < MAX_TREE_DEPTH) {
      ancestors.add(entry.name)
      for (const child of entry.children) {
        children.push(expand(child.name, child.count, depth + 1, path))
      }
      ancestors.delete(entry.name)
    }

    return {
      name: entry.name,
      instances,
      depth,
      path,
      elementCount: entry.elementCount,
      children,
    }
  }

  if (rootName !== undefined) {
    return [expand(rootName, 1, 0, '')]
  }

  const forest: HierarchyNode[] = []
  for (const root of graph.roots) {
    forest.push(expand(root, 1, 0, ''))
  }
  // Include any isolated cyclic components so no cell is hidden from search/navigation.
  for (const name of graph.order) {
    if (!visitedGlobal.has(name)) {
      forest.push(expand(name, 1, 0, ''))
    }
  }
  return forest
}

/**
 * Filters a hierarchy tree by case-insensitive substring match while preserving
 * ancestor paths to all matching descendants.
 */
export function filterHierarchyTree(
  nodes: HierarchyNode[],
  query: string,
): { nodes: FilteredHierarchyNode[]; matchCount: number } {
  const q = query.trim().toLowerCase()
  let matchCount = 0

  function visit(node: HierarchyNode): FilteredHierarchyNode | null {
    const filteredChildren: FilteredHierarchyNode[] = []
    for (const child of node.children) {
      const fc = visit(child)
      if (fc) filteredChildren.push(fc)
    }

    if (!q) {
      return { node, matched: false, hasMatchingDescendant: false, children: filteredChildren }
    }

    const matched = node.name.toLowerCase().includes(q)
    const hasMatchingDescendant = filteredChildren.length > 0
    if (matched) matchCount++
    if (matched || hasMatchingDescendant) {
      return { node, matched, hasMatchingDescendant, children: filteredChildren }
    }
    return null
  }

  const out: FilteredHierarchyNode[] = []
  for (const node of nodes) {
    const fn = visit(node)
    if (fn) out.push(fn)
  }
  return { nodes: out, matchCount }
}

/** Finds all world-space bounding boxes of `targetCell` placed inside `rootName` (Canvas 2D fallback). */
export function findCellInstances2d(
  layout: Layout,
  rootName: string,
  targetCell: string,
  maxBoxes = 256,
): CellHighlight {
  const fullBounds = computeCellLocalBounds(layout)
  const boxes: [number, number, number, number][] = []
  let totalBounds: [number, number, number, number] | null = null
  let count = 0
  let visits = 0

  function union(
    a: [number, number, number, number] | null,
    b: [number, number, number, number],
  ): [number, number, number, number] {
    if (!a) return b
    return [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[2], b[2]), Math.max(a[3], b[3])]
  }

  function transformBox(
    m: [number, number, number, number, number, number],
    aabb: [number, number, number, number],
  ): [number, number, number, number] {
    const corners: [number, number][] = [
      [aabb[0], aabb[1]],
      [aabb[2], aabb[1]],
      [aabb[2], aabb[3]],
      [aabb[0], aabb[3]],
    ]
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity
    for (const [cx, cy] of corners) {
      const tx = m[0] * cx + m[2] * cy + m[4]
      const ty = m[1] * cx + m[3] * cy + m[5]
      minX = Math.min(minX, tx); minY = Math.min(minY, ty)
      maxX = Math.max(maxX, tx); maxY = Math.max(maxY, ty)
    }
    return [minX, minY, maxX, maxY]
  }

  function walk(name: string, m: [number, number, number, number, number, number], stack: Set<string>) {
    if (++visits > 100000 || stack.size >= MAX_TREE_DEPTH) return
    if (stack.has(name)) return
    const elements = layout.cells.get(name)
    if (!elements) return

    if (name === targetCell) {
      const local = fullBounds.get(name)
      const wb: [number, number, number, number] = local
        ? transformBox(m, local)
        : [m[4], m[5], m[4], m[5]]
      totalBounds = union(totalBounds, wb)
      count++
      if (boxes.length < maxBoxes) boxes.push(wb)
      return
    }

    const parentScale = Math.hypot(m[0], m[1])
    if (!Number.isFinite(parentScale) || parentScale <= 0) return
    const parentAngle = Math.atan2(m[1], m[0])
    const parentReflect = (m[0] / parentScale * m[3] / parentScale - m[1] / parentScale * m[2] / parentScale) < 0

    const next = new Set(stack)
    next.add(name)
    for (const e of elements) {
      if (e.kind !== 'sref' && e.kind !== 'aref') continue
      const angle = e.absoluteAngle
        ? e.angle * Math.PI / 180
        : parentAngle + (parentReflect ? -1 : 1) * e.angle * Math.PI / 180
      const mag = e.absoluteMag ? e.mag : parentScale * e.mag
      if (!Number.isFinite(mag) || mag <= 0 || !Number.isFinite(angle)) continue
      const c = Math.cos(angle) * mag, s = Math.sin(angle) * mag, f = parentReflect !== e.reflect ? -1 : 1
      const cols = Math.max(1, e.cols), rows = Math.max(1, e.rows)
      if (cols * rows > 100000 || !e.xy.length) continue
      const origin = e.xy[0]
      for (let row = 0; row < rows; row++) {
        for (let col = 0; col < cols; col++) {
          const x = origin[0] + ((e.xy[1]?.[0] ?? origin[0]) - origin[0]) * col / cols + ((e.xy[2]?.[0] ?? origin[0]) - origin[0]) * row / rows
          const y = origin[1] + ((e.xy[1]?.[1] ?? origin[1]) - origin[1]) * col / cols + ((e.xy[2]?.[1] ?? origin[1]) - origin[1]) * row / rows
          const tx = m[0] * x + m[2] * y + m[4]
          const ty = m[1] * x + m[3] * y + m[5]
          if (!Number.isFinite(tx) || !Number.isFinite(ty)) continue
          walk(e.name, [c, s, -s * f, c * f, tx, ty], next)
        }
      }
    }
  }

  walk(rootName, [1, 0, 0, 1, 0, 0], new Set())
  return { cellName: targetCell, bounds: totalBounds, boxes, count }
}

/** Draws centered cell name labels inside visible collapsed bounding boxes (used on 2D overlay in wgpu mode). */
export function drawCollapsedBoxLabels(
  ctx: CanvasRenderingContext2D,
  boxes: CollapsedBoxLabel[],
  scale: number,
  ox: number,
  oy: number,
) {
  if (!boxes.length) return
  ctx.save()
  ctx.font = '11px ui-monospace, SFMono-Regular, Menlo, monospace'
  ctx.textAlign = 'center'
  ctx.textBaseline = 'middle'
  for (const box of boxes) {
    const [x0, y0] = worldToScreen(box.minX, box.maxY, scale, ox, oy)
    const [x1, y1] = worldToScreen(box.maxX, box.minY, scale, ox, oy)
    const w = x1 - x0
    const h = y1 - y0
    if (w < 36 || h < 16) continue
    const cx = (x0 + x1) / 2
    const cy = (y0 + y1) / 2
    const maxChars = Math.max(3, Math.floor((w - 8) / 6.8))
    const label = box.cellName.length > maxChars
      ? box.cellName.slice(0, maxChars - 1) + '…'
      : box.cellName
    const textW = typeof ctx.measureText === 'function' ? ctx.measureText(label).width : label.length * 6.5
    const pillW = Math.min(w - 4, textW + 8)
    ctx.fillStyle = 'rgba(18, 24, 34, 0.78)'
    ctx.fillRect(cx - pillW / 2, cy - 8, pillW, 16)
    ctx.fillStyle = '#bfe0ff'
    ctx.fillText(label, cx, cy)
  }
  ctx.restore()
}

/** Draws bright highlight frames around selected cell instances from the Cell Hierarchy Tree. */
export function drawCellHighlight(
  ctx: CanvasRenderingContext2D,
  highlight: CellHighlight,
  scale: number,
  ox: number,
  oy: number,
) {
  if (!highlight.boxes.length) return
  ctx.save()
  ctx.font = '11px ui-monospace, SFMono-Regular, Menlo, monospace'
  for (const [minX, minY, maxX, maxY] of highlight.boxes) {
    const [x0, y0] = worldToScreen(minX, maxY, scale, ox, oy)
    const [x1, y1] = worldToScreen(maxX, minY, scale, ox, oy)
    const w = Math.max(2, x1 - x0)
    const h = Math.max(2, y1 - y0)
    ctx.fillStyle = 'rgba(255, 110, 199, 0.14)'
    ctx.fillRect(x0, y0, w, h)
    ctx.strokeStyle = '#ff6ec7'
    ctx.lineWidth = 2
    if (typeof ctx.setLineDash === 'function') ctx.setLineDash([6, 3])
    ctx.strokeRect(x0, y0, w, h)
    if (typeof ctx.setLineDash === 'function') ctx.setLineDash([])
  }

  // Draw a crisp label badge at the top of the union bounding box
  if (highlight.bounds) {
    const [minX, , maxX, maxY] = highlight.bounds
    const [x0, y0] = worldToScreen(minX, maxY, scale, ox, oy)
    const [x1] = worldToScreen(maxX, maxY, scale, ox, oy)
    const label = highlight.count > 1
      ? `${highlight.cellName} (×${highlight.count})`
      : highlight.cellName
    const textW = typeof ctx.measureText === 'function' ? ctx.measureText(label).width : label.length * 6.5
    const bw = textW + 12
    const bh = 18
    const bx = (x0 + x1) / 2 - bw / 2
    const by = y0 - bh - 6
    ctx.fillStyle = 'rgba(28, 16, 26, 0.92)'
    ctx.strokeStyle = '#ff6ec7'
    ctx.lineWidth = 1
    ctx.fillRect(bx, by, bw, bh)
    ctx.strokeRect(bx, by, bw, bh)
    ctx.fillStyle = '#ffd1ef'
    ctx.fillText(label, bx + 6, by + 13)
  }
  ctx.restore()
}
