import init, { GdsGpuEngine, parse_layout_for_2d } from './pkg/gds_preview_wasm.js'
import { layoutFromWasm, setOasisParser, type Layout, type RawWasmLayout } from './gds'
import type { OverlayItem } from './render'
import type { InspectResult } from './inspect'
import type { LayerStyle } from './styles'
import type { CellHierarchyEntry, CellHighlight, CollapsedBoxLabel } from './hierarchy'

export type GpuLayoutMeta = {
  top: string
  cells: string[]
  layers: string[]
  units: number[]
  hierarchy: CellHierarchyEntry[]
  roots: string[]
}

export type GpuBackend = 'webgpu' | 'webgl2'

type WorkerResult =
  | { id: number; ok: true; buffer: ArrayBuffer }
  | { id: number; ok: false; kind: 'initialization' | 'parse'; error: string }

let wasmInitPromise: Promise<unknown> | null = null
export function ensureWasmInit() {
  if (!wasmInitPromise) {
    wasmInitPromise = init().then(mod => {
      setOasisParser(parseLayoutViaWasm)
      return mod
    })
  }
  return wasmInitPromise
}

export function parseLayoutViaWasm(bytes: Uint8Array, fileType?: string): Layout {
  const raw = parse_layout_for_2d(bytes, fileType) as RawWasmLayout
  return layoutFromWasm(raw)
}

export class GdsGpuController {
  readonly backend: GpuBackend
  private engine: GdsGpuEngine
  private worker: Worker | null = null
  private workerFailed = false
  private nextReqId = 1
  private pending = new Map<number, { resolve: (buf: ArrayBuffer) => void; reject: (err: Error) => void }>()

  private constructor(engine: GdsGpuEngine) {
    this.engine = engine
    const b = engine.backend()
    this.backend = b === 'webgpu' ? 'webgpu' : 'webgl2'
  }

  static async create(canvas: HTMLCanvasElement, width: number, height: number): Promise<GdsGpuController> {
    await ensureWasmInit()
    const engine = await GdsGpuEngine.create(canvas, Math.max(1, width), Math.max(1, height))
    return new GdsGpuController(engine)
  }

  private getWorker(): Worker | null {
    if (this.workerFailed || typeof Worker === 'undefined') return null
    if (this.worker) return this.worker
    try {
      const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' })
      worker.onmessage = (event: MessageEvent<WorkerResult>) => {
        const msg = event.data
        const entry = this.pending.get(msg.id)
        if (!entry) return
        this.pending.delete(msg.id)
        if (msg.ok) entry.resolve(msg.buffer)
        else if (msg.kind === 'initialization') {
          this.workerFailed = true
          worker.terminate()
          this.worker = null
          entry.reject(new Error('Worker unavailable'))
          for (const pending of this.pending.values()) pending.reject(new Error('Worker unavailable'))
          this.pending.clear()
        } else entry.reject(new Error(msg.error))
      }
      worker.onerror = () => {
        this.workerFailed = true
        worker.terminate()
        this.worker = null
        for (const entry of this.pending.values()) entry.reject(new Error('Worker unavailable'))
        this.pending.clear()
      }
      this.worker = worker
      return worker
    } catch {
      this.workerFailed = true
      return null
    }
  }

  private compileInWorker(bytes: Uint8Array, fileType?: string): Promise<ArrayBuffer> {
    const worker = this.getWorker()
    if (!worker) return Promise.reject(new Error('Worker unavailable'))
    const id = this.nextReqId++
    const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)
    return new Promise<ArrayBuffer>((resolve, reject) => {
      this.pending.set(id, { resolve, reject })
      try {
        worker.postMessage({ id, bytes: copy, fileType }, [copy])
      } catch (error) {
        this.pending.delete(id)
        this.workerFailed = true
        worker.terminate()
        this.worker = null
        for (const pending of this.pending.values()) pending.reject(new Error('Worker unavailable'))
        this.pending.clear()
        reject(new Error('Worker unavailable'))
      }
    })
  }

  async loadBytes(bytes: Uint8Array, fileType?: string): Promise<GpuLayoutMeta> {
    if (!this.workerFailed && typeof Worker !== 'undefined') {
      try {
        const packed = await this.compileInWorker(bytes, fileType)
        return this.loadCompiled(new Uint8Array(packed))
      } catch (error) {
        // If worker itself failed to boot or run, fall back to main-thread WASM;
        // if it was a real GDS/OASIS parse error from Rust, rethrow immediately.
        if (!this.workerFailed && error instanceof Error && error.message !== 'Worker unavailable') {
          throw error
        }
      }
    }
    // Yield once so status message paints before synchronous main-thread fallback.
    await new Promise<void>(resolve => setTimeout(resolve, 0))
    const raw = this.engine.load_layout_bytes(bytes, fileType) as {
      top: string
      cells: string[]
      layers: string[]
      units: Float64Array
      hierarchy?: CellHierarchyEntry[]
      roots?: string[]
    }
    return {
      top: raw.top,
      cells: raw.cells,
      layers: raw.layers,
      units: Array.from(raw.units),
      hierarchy: raw.hierarchy ?? [],
      roots: raw.roots ?? [],
    }
  }

  loadCompiled(packed: Uint8Array): GpuLayoutMeta {
    const raw = this.engine.load_compiled_scene(packed) as {
      top: string
      cells: string[]
      layers: string[]
      units: Float64Array
      hierarchy?: CellHierarchyEntry[]
      roots?: string[]
    }
    return {
      top: raw.top,
      cells: raw.cells,
      layers: raw.layers,
      units: Array.from(raw.units),
      hierarchy: raw.hierarchy ?? [],
      roots: raw.roots ?? [],
    }
  }

  clear() {
    this.engine.clear_scene()
  }

  selectCell(
    cellName: string,
    options?: { maxDepth?: number | null; boxMode?: boolean },
  ): [number, number, number, number] | null {
    const res = options
      ? (this.engine.select_cell_with_options(
          cellName,
          options.maxDepth ?? undefined,
          options.boxMode ?? true,
        ) as Float64Array | null)
      : (this.engine.select_cell(cellName) as Float64Array | null)
    if (!res || res.length < 4) return null
    return [res[0], res[1], res[2], res[3]]
  }

  setHierarchyDisplay(
    maxDepth: number | null,
    boxMode: boolean,
  ): [number, number, number, number] | null {
    const res = this.engine.set_hierarchy_display(
      maxDepth ?? undefined,
      boxMode,
    ) as Float64Array | null
    if (!res || res.length < 4) return null
    return [res[0], res[1], res[2], res[3]]
  }

  findCellInstances(rootName: string, targetCell: string, maxBoxes = 256): CellHighlight {
    const raw = this.engine.find_cell_instances(rootName, targetCell, maxBoxes) as {
      bounds: Float64Array | null
      boxes: Float64Array[]
      count: number
    } | null
    if (!raw) {
      return { cellName: targetCell, bounds: null, boxes: [], count: 0 }
    }
    const b = raw.bounds && raw.bounds.length >= 4
      ? ([raw.bounds[0], raw.bounds[1], raw.bounds[2], raw.bounds[3]] as [number, number, number, number])
      : null
    const boxes: [number, number, number, number][] = (raw.boxes ?? []).map(
      arr => [arr[0], arr[1], arr[2], arr[3]],
    )
    return { cellName: targetCell, bounds: b, boxes, count: raw.count ?? 0 }
  }

  queryBoxLabels(
    scale: number,
    ox: number,
    oy: number,
    cssWidth: number,
    cssHeight: number,
  ): CollapsedBoxLabel[] {
    return this.engine.query_visible_box_labels(scale, ox, oy, cssWidth, cssHeight) as CollapsedBoxLabel[]
  }

  setLayerVisible(index: number, visible: boolean) {
    this.engine.set_layer_visible(index, visible)
  }

  setAllLayersVisible(visible: boolean) {
    this.engine.set_all_layers_visible(visible)
  }

  setLayerColor(index: number, hex: string) {
    this.engine.set_layer_color(index, hex)
  }

  setLayerStyle(index: number, style: LayerStyle) {
    this.engine.set_layer_style(
      index,
      style.fillColor,
      style.fillOpacity,
      style.outlineColor,
      style.outlineOpacity,
    )
  }

  pickAt(wx: number, wy: number, tol: number): InspectResult | null {
    const raw = this.engine.pick_at(wx, wy, tol) as {
      cell: string
      kind: string
      layer: string
      layerIdx: number
      bbox: Float64Array
      width: number
      height: number
      pathWidth?: number
      text?: string
      vertexCount?: number
    } | null
    if (!raw) return null
    return {
      cell: raw.cell,
      kind: raw.kind,
      layer: raw.layer,
      layerIdx: raw.layerIdx,
      bbox: [raw.bbox[0], raw.bbox[1], raw.bbox[2], raw.bbox[3]],
      width: raw.width,
      height: raw.height,
      ...(raw.pathWidth !== undefined ? { pathWidth: raw.pathWidth } : {}),
      ...(raw.text !== undefined ? { text: raw.text } : {}),
      ...(raw.vertexCount !== undefined ? { vertexCount: raw.vertexCount } : {}),
    }
  }

  resize(width: number, height: number) {
    this.engine.resize(Math.max(1, width), Math.max(1, height))
  }

  render(scale: number, ox: number, oy: number, cssWidth: number, cssHeight: number): number {
    return this.engine.render(scale, ox, oy, cssWidth, cssHeight)
  }

  queryOverlays(scale: number, ox: number, oy: number, cssWidth: number, cssHeight: number): OverlayItem[] {
    return this.engine.query_visible_overlays(scale, ox, oy, cssWidth, cssHeight) as OverlayItem[]
  }

  dispose() {
    if (this.worker) {
      this.worker.terminate()
      this.worker = null
    }
    this.pending.clear()
    this.engine.free()
  }
}
