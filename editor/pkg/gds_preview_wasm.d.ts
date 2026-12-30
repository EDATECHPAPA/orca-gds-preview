/* tslint:disable */
/* eslint-disable */

/**
 * Main-thread WebGPU/WebGL2 instanced GDSII renderer with R-tree spatial culling.
 */
export class GdsGpuEngine {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    backend(): string;
    clear_scene(): void;
    /**
     * Initializes `wgpu` on `canvas` (WebGPU primary with automatic WebGL2 fallback).
     */
    static create(canvas: HTMLCanvasElement, width: number, height: number): Promise<GdsGpuEngine>;
    /**
     * Finds all world-space placements of `target_cell` inside `root_name` for tree highlight & zoom.
     */
    find_cell_instances(root_name: string, target_cell: string, max_boxes: number): any;
    /**
     * Loads a pre-compiled binary scene buffer produced by `compile_gds_scene` (e.g. from a Web Worker).
     */
    load_compiled_scene(packed: Uint8Array): any;
    /**
     * Fallback path when running without a Web Worker: parses and tessellates directly.
     */
    load_gds_bytes(raw: Uint8Array): any;
    /**
     * Fallback path supporting optional file extension/type hint for OASIS/GDSII auto-detection.
     */
    load_layout_bytes(raw: Uint8Array, file_hint?: string | null): any;
    /**
     * Click-to-inspect: picks the best visible element at world coordinates `(wx, wy)` within tolerance `tol`.
     */
    pick_at(wx: number, wy: number, tol: number): any;
    /**
     * Queries visible collapsed cell bounding boxes large enough to show a readable label.
     */
    query_visible_box_labels(scale: number, ox: number, oy: number, css_width: number, css_height: number): any;
    /**
     * Queries visible text labels and single-point node markers from the spatial R-tree.
     * Returns an Array of objects `{ isText, layerIdx, x, y, scale, angle, reflect, text }`.
     */
    query_visible_overlays(scale: number, ox: number, oy: number, css_width: number, css_height: number): any;
    render(scale: number, ox: number, oy: number, css_width: number, css_height: number): number;
    resize(width: number, height: number): void;
    /**
     * Builds the instanced hierarchy and R-tree for `cell_name` and returns `[minX, minY, maxX, maxY]` or `null`.
     */
    select_cell(cell_name: string): any;
    /**
     * Selects `cell_name` with explicit hierarchy display depth (`null`/`undefined` = All) and Box mode.
     */
    select_cell_with_options(cell_name: string, max_depth: number | null | undefined, box_mode: boolean): any;
    set_all_layers_visible(visible: boolean): void;
    set_clear_color(r: number, g: number, b: number, a: number): void;
    /**
     * Updates the maximum display depth and Box mode for the active root cell and rebuilds the view.
     */
    set_hierarchy_display(max_depth: number | null | undefined, box_mode: boolean): any;
    set_layer_color(layer_idx: number, hex: string): void;
    set_layer_style(layer_idx: number, fill_hex: string, fill_opacity: number, outline_hex: string, outline_opacity: number): void;
    set_layer_visible(layer_idx: number, visible: boolean): void;
    stats(): any;
}

/**
 * Parses raw GDSII or OASIS bytes (auto-detected by `%SEMI-OASIS` magic), validates strictly,
 * tessellates all cell-local geometry (preserving SREF/AREF/PLACEMENT instancing), and returns
 * a compact binary scene buffer suitable for zero-copy transfer from a Web Worker to
 * `GdsGpuEngine::load_compiled_scene`.
 */
export function compile_gds_scene(bytes: Uint8Array): Uint8Array;

/**
 * Parses raw GDSII or OASIS bytes with an optional filename/extension hint (e.g. `"oas"` or `"chip.oas"`).
 */
export function compile_layout_scene(bytes: Uint8Array, file_hint?: string | null): Uint8Array;

/**
 * Headless helper for testing hierarchy metadata, display depth truncation, and Box mode
 * on a compiled binary scene buffer.
 */
export function inspect_compiled_scene_hierarchy(packed: Uint8Array, root_name: string, max_depth: number | null | undefined, box_mode: boolean): any;

/**
 * Parses raw GDSII or OASIS bytes into a plain JS `Layout` object for the Canvas 2D fallback.
 */
export function parse_layout_for_2d(bytes: Uint8Array, file_hint?: string | null): any;

/**
 * Headless helper for testing click-to-inspect picking on a compiled binary scene buffer.
 */
export function pick_in_compiled_scene(packed: Uint8Array, cell_name: string, wx: number, wy: number, tol: number): any;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly compile_gds_scene: (a: number, b: number, c: number) => void;
    readonly compile_layout_scene: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly parse_layout_for_2d: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly pick_in_compiled_scene: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => void;
    readonly inspect_compiled_scene_hierarchy: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly __wbg_gdsgpuengine_free: (a: number, b: number) => void;
    readonly gdsgpuengine_create: (a: number, b: number, c: number) => number;
    readonly gdsgpuengine_backend: (a: number, b: number) => void;
    readonly gdsgpuengine_resize: (a: number, b: number, c: number) => void;
    readonly gdsgpuengine_set_clear_color: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly gdsgpuengine_load_compiled_scene: (a: number, b: number, c: number, d: number) => void;
    readonly gdsgpuengine_load_gds_bytes: (a: number, b: number, c: number, d: number) => void;
    readonly gdsgpuengine_load_layout_bytes: (a: number, b: number, c: number, d: number, e: number, f: number) => void;
    readonly gdsgpuengine_clear_scene: (a: number) => void;
    readonly gdsgpuengine_select_cell: (a: number, b: number, c: number, d: number) => void;
    readonly gdsgpuengine_select_cell_with_options: (a: number, b: number, c: number, d: number, e: number, f: number) => void;
    readonly gdsgpuengine_set_hierarchy_display: (a: number, b: number, c: number, d: number) => void;
    readonly gdsgpuengine_find_cell_instances: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly gdsgpuengine_query_visible_box_labels: (a: number, b: number, c: number, d: number, e: number, f: number) => number;
    readonly gdsgpuengine_set_layer_visible: (a: number, b: number, c: number) => void;
    readonly gdsgpuengine_set_all_layers_visible: (a: number, b: number) => void;
    readonly gdsgpuengine_set_layer_color: (a: number, b: number, c: number, d: number) => void;
    readonly gdsgpuengine_set_layer_style: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => void;
    readonly gdsgpuengine_pick_at: (a: number, b: number, c: number, d: number) => number;
    readonly gdsgpuengine_render: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly gdsgpuengine_query_visible_overlays: (a: number, b: number, c: number, d: number, e: number, f: number) => number;
    readonly gdsgpuengine_stats: (a: number) => number;
    readonly wgpu_compute_pass_set_pipeline: (a: number, b: bigint) => void;
    readonly wgpu_compute_pass_set_bind_group: (a: number, b: number, c: bigint, d: number, e: number) => void;
    readonly wgpu_compute_pass_set_push_constant: (a: number, b: number, c: number, d: number) => void;
    readonly wgpu_compute_pass_insert_debug_marker: (a: number, b: number, c: number) => void;
    readonly wgpu_compute_pass_push_debug_group: (a: number, b: number, c: number) => void;
    readonly wgpu_compute_pass_pop_debug_group: (a: number) => void;
    readonly wgpu_compute_pass_write_timestamp: (a: number, b: bigint, c: number) => void;
    readonly wgpu_compute_pass_begin_pipeline_statistics_query: (a: number, b: bigint, c: number) => void;
    readonly wgpu_compute_pass_end_pipeline_statistics_query: (a: number) => void;
    readonly wgpu_compute_pass_dispatch_workgroups: (a: number, b: number, c: number, d: number) => void;
    readonly wgpu_compute_pass_dispatch_workgroups_indirect: (a: number, b: bigint, c: bigint) => void;
    readonly wgpu_render_bundle_set_pipeline: (a: number, b: bigint) => void;
    readonly wgpu_render_bundle_set_bind_group: (a: number, b: number, c: bigint, d: number, e: number) => void;
    readonly wgpu_render_bundle_set_vertex_buffer: (a: number, b: number, c: bigint, d: bigint, e: bigint) => void;
    readonly wgpu_render_bundle_set_push_constants: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly wgpu_render_bundle_draw: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly wgpu_render_bundle_draw_indexed: (a: number, b: number, c: number, d: number, e: number, f: number) => void;
    readonly wgpu_render_bundle_draw_indirect: (a: number, b: bigint, c: bigint) => void;
    readonly wgpu_render_bundle_draw_indexed_indirect: (a: number, b: bigint, c: bigint) => void;
    readonly wgpu_render_pass_set_pipeline: (a: number, b: bigint) => void;
    readonly wgpu_render_pass_set_bind_group: (a: number, b: number, c: bigint, d: number, e: number) => void;
    readonly wgpu_render_pass_set_vertex_buffer: (a: number, b: number, c: bigint, d: bigint, e: bigint) => void;
    readonly wgpu_render_pass_set_push_constants: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly wgpu_render_pass_draw: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly wgpu_render_pass_draw_indexed: (a: number, b: number, c: number, d: number, e: number, f: number) => void;
    readonly wgpu_render_pass_draw_indirect: (a: number, b: bigint, c: bigint) => void;
    readonly wgpu_render_pass_draw_indexed_indirect: (a: number, b: bigint, c: bigint) => void;
    readonly wgpu_render_pass_multi_draw_indirect: (a: number, b: bigint, c: bigint, d: number) => void;
    readonly wgpu_render_pass_multi_draw_indexed_indirect: (a: number, b: bigint, c: bigint, d: number) => void;
    readonly wgpu_render_pass_multi_draw_indirect_count: (a: number, b: bigint, c: bigint, d: bigint, e: bigint, f: number) => void;
    readonly wgpu_render_pass_multi_draw_indexed_indirect_count: (a: number, b: bigint, c: bigint, d: bigint, e: bigint, f: number) => void;
    readonly wgpu_render_pass_set_blend_constant: (a: number, b: number) => void;
    readonly wgpu_render_pass_set_scissor_rect: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly wgpu_render_pass_set_viewport: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly wgpu_render_pass_set_stencil_reference: (a: number, b: number) => void;
    readonly wgpu_render_pass_insert_debug_marker: (a: number, b: number, c: number) => void;
    readonly wgpu_render_pass_push_debug_group: (a: number, b: number, c: number) => void;
    readonly wgpu_render_pass_pop_debug_group: (a: number) => void;
    readonly wgpu_render_pass_write_timestamp: (a: number, b: bigint, c: number) => void;
    readonly wgpu_render_pass_begin_occlusion_query: (a: number, b: number) => void;
    readonly wgpu_render_pass_end_occlusion_query: (a: number) => void;
    readonly wgpu_render_pass_begin_pipeline_statistics_query: (a: number, b: bigint, c: number) => void;
    readonly wgpu_render_pass_end_pipeline_statistics_query: (a: number) => void;
    readonly wgpu_render_pass_execute_bundles: (a: number, b: number, c: number) => void;
    readonly wgpu_render_pass_set_index_buffer: (a: number, b: bigint, c: number, d: bigint, e: bigint) => void;
    readonly wgpu_render_bundle_set_index_buffer: (a: number, b: bigint, c: number, d: bigint, e: bigint) => void;
    readonly wgpu_render_bundle_pop_debug_group: (a: number) => void;
    readonly wgpu_render_bundle_insert_debug_marker: (a: number, b: number) => void;
    readonly wgpu_render_bundle_push_debug_group: (a: number, b: number) => void;
    readonly wasm_bindgen__convert__closures_____invoke__h33c3d79f6291e4aa: (a: number, b: number, c: number, d: number) => void;
    readonly wasm_bindgen__convert__closures_____invoke__h275841bd82cc0132: (a: number, b: number, c: number, d: number) => void;
    readonly wasm_bindgen__convert__closures_____invoke__h696f1eee5035f5d1: (a: number, b: number, c: number) => void;
    readonly wasm_bindgen__convert__closures_____invoke__h696f1eee5035f5d1_2: (a: number, b: number, c: number) => void;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __wbindgen_destroy_closure: (a: number, b: number) => void;
    readonly __wbindgen_add_to_stack_pointer: (a: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
