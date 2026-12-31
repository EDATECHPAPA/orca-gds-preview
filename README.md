# GDS Preview

An offline, read-only GDSII & OASIS custom editor for Orca desktop 1.4.248 or later. Open a `.gds`, `.gds2`, `.gdsii`, `.oas`, or `.oasis` file in the workspace to preview it. No network access or external assets are required for GDSII and uncompressed OASIS files. The offline decoder reports an error for compressed OASIS CBLOCK records; optional local WASM builds support them when available.

Choose any cell from the cell menu. Drag to pan, use the mouse wheel to zoom, and select **Zoom to fit** to reset the view. Toggle individual `layer:datatype` pairs or use **All on** and **All off**. The preview follows changes made to the file outside the editor.

Interactive inspection tools:
- **Cell Hierarchy Tree & Search**: Browse the collapsible parent-to-child SREF/AREF cell hierarchy in the sidebar, filter cells by name with live search (preserving ancestor paths), click any cell to highlight and zoom/center on its instances, or double-click / click `↗` to open it as the root cell.
- **Display Depth & Box Mode**: Limit hierarchy expansion with the **Depth** selector (`All`, `0..N`) and toggle **Box mode** to render collapsed deep subcells as bounding-box frames with labels instead of expanding their internal geometry (in both `wgpu` and Canvas 2D fallback modes).
- **Ruler / Measure (`K`)**: Toggle from the toolbar or press `K`, then click two points to measure ΔX, ΔY, and Euclidean distance in user units (μm from GDS units). Supports multiple rulers; press `Esc` or click **Clear rulers** to clear.
- **Layer styles (`.lyp` / `.json`)**: Click **Load style** to import KLayout `.lyp` (XML) or JSON layer mapping files (fill color, opacity, outline color/visibility, and layer names) applied directly to the `wgpu` shader palette and layer sidebar.
- **Go to XY & Click-to-Inspect**: Enter `x, y` coordinates in the toolbar to center the camera on a point, or click any visible shape in normal mode to inspect its cell name, element kind, `layer:datatype`, bounding box, and dimensions.

## Architecture (v0.2.0)

- **Optional Rust + WASM core (`rust/`, compiled locally to `editor/pkg/`)**:
  - Strict binary GDSII parser & validator (`rust/src/gds.rs`) matching `editor/gds.ts` and pure-Rust OASIS SEMI P39 parser (`rust/src/oasis.rs`) with `%SEMI-OASIS` magic / `.oas` auto-detection, RFC 1951 `CBLOCK` decompression, units, cells, rectangles, polygons, trapezoids/ctrapezoids, paths, text, circles, placements, and repetitions mapped into the shared `Layout` IR.
  - Hybrid cell-local tessellation (`rust/src/tessellate.rs`): fast-path axis-aligned rectangles and `lyon_tessellation` for arbitrary non-rectangular polygons and path strokes, keeping `SREF`/`AREF` hierarchy as **GPU instances** without flattening polygons.
  - Spatial R-tree (`rust/src/spatial.rs` via `rstar`) for viewport AABB culling of both instanced cell geometry and text/node overlays, with automatic spatial chunking for large flat cells.
  - `wgpu` instanced renderer (`rust/src/renderer.rs` + `rust/src/shader.wgsl`) with WebGPU primary backend, automatic WebGL2 fallback, floating-origin `f64` view coordinates, and a GPU layer visibility bitmask & color uniform buffer (instant layer toggles without re-uploading geometry).
- **Offline TypeScript and responsive UI (`editor/`)**:
  - The shipped TypeScript parsers decode GDSII and uncompressed OASIS without a WASM binary. OASIS CBLOCK compression is currently reported as unsupported in the TypeScript fallback.
  - Heavy parsing & tessellation is offloaded to a Web Worker (`editor/worker.js`) with zero-copy `ArrayBuffer` scene transfer to the main-thread `wgpu` renderer (`editor/gpu.ts`, `editor/main.ts`), preserving `editor/sync.ts`, toolbar controls, layer toggles, `fitView`, a transparent 2D text/node overlay canvas, and an automatic Canvas 2D fallback (`editor/render.ts`).

## Building & Verifying

```sh
# Run Rust unit tests (prepend $HOME/.cargo/bin if Homebrew rustc lacks wasm32-unknown-unknown)
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml

# Optional: build WASM package locally into editor/pkg/ (the binary is ignored by git)
(cd rust && PATH="$HOME/.cargo/bin:$PATH" wasm-pack build --target web --release --out-dir ../editor/pkg)

# Verify the Orca plugin
orca plugin validate . --json
orca plugin check . --json
orca plugin test . --json
```
