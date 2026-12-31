pub mod gds;
pub mod hierarchy;
pub mod oasis;
pub mod renderer;
pub mod scene_codec;
pub mod spatial;
pub mod tessellate;

use crate::gds::{parse_gds, Layout};
use crate::oasis::{is_oasis_filename, is_oasis_magic, parse_oasis};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutFormat {
    Gds,
    Oasis,
}

/// Auto-detects OASIS vs GDSII by `%SEMI-OASIS` magic header or `.oas` file extension/type.
pub fn detect_layout_format(bytes: &[u8], file_hint: Option<&str>) -> LayoutFormat {
    if is_oasis_magic(bytes) {
        return LayoutFormat::Oasis;
    }
    if let Some(hint) = file_hint {
        if is_oasis_filename(hint) {
            return LayoutFormat::Oasis;
        }
    }
    LayoutFormat::Gds
}

/// Parses either GDSII or OASIS bytes into the shared `Layout` IR using magic/extension auto-detection.
pub fn parse_layout(bytes: &[u8], file_hint: Option<&str>) -> Result<Layout, String> {
    match detect_layout_format(bytes, file_hint) {
        LayoutFormat::Oasis => parse_oasis(bytes),
        LayoutFormat::Gds => parse_gds(bytes),
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_api {
    use js_sys::{Array, Float64Array, Object, Reflect};
    use wasm_bindgen::prelude::*;
    use web_sys::HtmlCanvasElement;

    use crate::gds::ElementKind;
    use crate::hierarchy::CellHierarchy;
    use crate::parse_layout;
    use crate::renderer::gpu::WgpuRenderer;
    use crate::renderer::{compute_camera, LayerUniform};
    use crate::scene_codec::{decode_compiled_layout, encode_compiled_layout};
    use crate::spatial::{CellInstanceBounds, CompiledLayout, CompiledView, PickResult, ViewOptions};

    fn js_err(msg: String) -> JsValue {
        JsValue::from_str(&msg)
    }

    fn pick_result_to_js(pick: &PickResult) -> JsValue {
        let obj = Object::new();
        let _ = Reflect::set(&obj, &"cell".into(), &JsValue::from_str(&pick.cell));
        let _ = Reflect::set(&obj, &"kind".into(), &JsValue::from_str(pick.kind_str()));
        let layer_label = if pick.is_cell_box {
            "-".to_string()
        } else {
            format!("{}:{}", pick.layer, pick.datatype)
        };
        let _ = Reflect::set(&obj, &"layer".into(), &JsValue::from_str(&layer_label));
        let _ = Reflect::set(
            &obj,
            &"layerIdx".into(),
            &JsValue::from_f64(pick.layer_idx as f64),
        );
        let bbox = Float64Array::from(pick.bbox.as_slice());
        let _ = Reflect::set(&obj, &"bbox".into(), &bbox);
        let _ = Reflect::set(&obj, &"width".into(), &JsValue::from_f64(pick.width));
        let _ = Reflect::set(&obj, &"height".into(), &JsValue::from_f64(pick.height));
        if let Some(pw) = pick.path_width {
            let _ = Reflect::set(&obj, &"pathWidth".into(), &JsValue::from_f64(pw));
        }
        if !pick.text.is_empty() {
            let _ = Reflect::set(&obj, &"text".into(), &JsValue::from_str(&pick.text));
        }
        let _ = Reflect::set(
            &obj,
            &"vertexCount".into(),
            &JsValue::from_f64(pick.vertex_count as f64),
        );
        obj.into()
    }

    fn hierarchy_to_js(hier: &CellHierarchy) -> (Array, Array) {
        let entries = Array::new();
        for entry in &hier.entries {
            let eo = Object::new();
            let _ = Reflect::set(&eo, &"name".into(), &JsValue::from_str(&entry.name));
            let _ = Reflect::set(
                &eo,
                &"elementCount".into(),
                &JsValue::from_f64(entry.element_count as f64),
            );
            let children = Array::new();
            for c in &entry.children {
                let co = Object::new();
                let _ = Reflect::set(&co, &"name".into(), &JsValue::from_str(&c.name));
                let _ = Reflect::set(&co, &"count".into(), &JsValue::from_f64(c.count as f64));
                children.push(&co);
            }
            let _ = Reflect::set(&eo, &"children".into(), &children);
            entries.push(&eo);
        }
        let roots = Array::new();
        for r in &hier.roots {
            roots.push(&JsValue::from_str(r));
        }
        (entries, roots)
    }

    fn cell_instances_to_js(res: &CellInstanceBounds) -> JsValue {
        let obj = Object::new();
        let bounds_js = match res.bounds {
            Some(b) => Float64Array::from(b.as_slice()).into(),
            None => JsValue::NULL,
        };
        let _ = Reflect::set(&obj, &"bounds".into(), &bounds_js);
        let boxes = Array::new();
        for b in &res.boxes {
            boxes.push(&Float64Array::from(b.as_slice()));
        }
        let _ = Reflect::set(&obj, &"boxes".into(), &boxes);
        let _ = Reflect::set(&obj, &"count".into(), &JsValue::from_f64(res.count as f64));
        obj.into()
    }

    fn layout_meta_to_js(compiled: &CompiledLayout) -> JsValue {
        let obj = Object::new();
        let _ = Reflect::set(&obj, &"top".into(), &JsValue::from_str(&compiled.layout.top));

        let cells = Array::new();
        for name in compiled.layout.cell_names() {
            cells.push(&JsValue::from_str(&name));
        }
        let _ = Reflect::set(&obj, &"cells".into(), &cells);

        let layers = Array::new();
        for key in compiled.layout.layer_strings() {
            layers.push(&JsValue::from_str(&key));
        }
        let _ = Reflect::set(&obj, &"layers".into(), &layers);

        let units = Float64Array::from(compiled.layout.units.as_slice());
        let _ = Reflect::set(&obj, &"units".into(), &units);

        let hier = CellHierarchy::from_compiled(compiled);
        let (hierarchy_js, roots_js) = hierarchy_to_js(&hier);
        let _ = Reflect::set(&obj, &"hierarchy".into(), &hierarchy_js);
        let _ = Reflect::set(&obj, &"roots".into(), &roots_js);

        obj.into()
    }

    /// Parses raw GDSII or OASIS bytes (auto-detected by `%SEMI-OASIS` magic), validates strictly,
    /// tessellates all cell-local geometry (preserving SREF/AREF/PLACEMENT instancing), and returns
    /// a compact binary scene buffer suitable for zero-copy transfer from a Web Worker to
    /// `GdsGpuEngine::load_compiled_scene`.
    #[wasm_bindgen]
    pub fn compile_gds_scene(bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
        compile_layout_scene(bytes, None)
    }

    /// Parses raw GDSII or OASIS bytes with an optional filename/extension hint (e.g. `"oas"` or `"chip.oas"`).
    #[wasm_bindgen]
    pub fn compile_layout_scene(
        bytes: &[u8],
        file_hint: Option<String>,
    ) -> Result<Vec<u8>, JsValue> {
        let layout = parse_layout(bytes, file_hint.as_deref()).map_err(js_err)?;
        let compiled = CompiledLayout::build(layout);
        Ok(encode_compiled_layout(&compiled))
    }

    /// Parses raw GDSII or OASIS bytes into a plain JS `Layout` object for the Canvas 2D fallback.
    #[wasm_bindgen]
    pub fn parse_layout_for_2d(
        bytes: &[u8],
        file_hint: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let layout = parse_layout(bytes, file_hint.as_deref()).map_err(js_err)?;
        let obj = Object::new();
        let _ = Reflect::set(&obj, &"top".into(), &JsValue::from_str(&layout.top));

        let layers = Array::new();
        for key in layout.layer_strings() {
            layers.push(&JsValue::from_str(&key));
        }
        let _ = Reflect::set(&obj, &"layers".into(), &layers);

        let units = Float64Array::from(layout.units.as_slice());
        let _ = Reflect::set(&obj, &"units".into(), &units);

        let cells = Array::new();
        for cell in &layout.cells {
            let entry = Array::new();
            entry.push(&JsValue::from_str(&cell.name));
            let elems = Array::new();
            for e in &cell.elements {
                let eo = Object::new();
                let kind_str = match e.kind {
                    ElementKind::Boundary => "boundary",
                    ElementKind::Path => "path",
                    ElementKind::Sref => "sref",
                    ElementKind::Aref => "aref",
                    ElementKind::Text => "text",
                    ElementKind::Box => "box",
                    ElementKind::Node => "node",
                };
                let _ = Reflect::set(&eo, &"kind".into(), &JsValue::from_str(kind_str));
                let _ = Reflect::set(&eo, &"layer".into(), &JsValue::from_f64(e.layer as f64));
                let _ = Reflect::set(
                    &eo,
                    &"datatype".into(),
                    &JsValue::from_f64(e.datatype as f64),
                );
                let xy_arr = Array::new();
                for &[x, y] in &e.xy {
                    let pair = Array::new();
                    pair.push(&JsValue::from_f64(x as f64));
                    pair.push(&JsValue::from_f64(y as f64));
                    xy_arr.push(&pair);
                }
                let _ = Reflect::set(&eo, &"xy".into(), &xy_arr);
                let _ = Reflect::set(&eo, &"width".into(), &JsValue::from_f64(e.width as f64));
                let _ = Reflect::set(&eo, &"name".into(), &JsValue::from_str(&e.name));
                let _ = Reflect::set(&eo, &"text".into(), &JsValue::from_str(&e.text));
                let _ = Reflect::set(&eo, &"reflect".into(), &JsValue::from_bool(e.reflect));
                let _ = Reflect::set(&eo, &"mag".into(), &JsValue::from_f64(e.mag));
                let _ = Reflect::set(&eo, &"angle".into(), &JsValue::from_f64(e.angle));
                let _ = Reflect::set(&eo, &"cols".into(), &JsValue::from_f64(e.cols as f64));
                let _ = Reflect::set(&eo, &"rows".into(), &JsValue::from_f64(e.rows as f64));
                let _ = Reflect::set(
                    &eo,
                    &"absoluteMag".into(),
                    &JsValue::from_bool(e.absolute_mag),
                );
                let _ = Reflect::set(
                    &eo,
                    &"absoluteAngle".into(),
                    &JsValue::from_bool(e.absolute_angle),
                );
                let _ = Reflect::set(
                    &eo,
                    &"pathType".into(),
                    &JsValue::from_f64(e.path_type as f64),
                );
                let _ = Reflect::set(
                    &eo,
                    &"beginExt".into(),
                    &JsValue::from_f64(e.begin_ext as f64),
                );
                let _ = Reflect::set(&eo, &"endExt".into(), &JsValue::from_f64(e.end_ext as f64));
                elems.push(&eo);
            }
            entry.push(&elems);
            cells.push(&entry);
        }
        let _ = Reflect::set(&obj, &"cells".into(), &cells);
        Ok(obj.into())
    }

    /// Headless helper for testing click-to-inspect picking on a compiled binary scene buffer.
    #[wasm_bindgen]
    pub fn pick_in_compiled_scene(
        packed: &[u8],
        cell_name: &str,
        wx: f64,
        wy: f64,
        tol: f64,
    ) -> Result<JsValue, JsValue> {
        let compiled = decode_compiled_layout(packed).map_err(js_err)?;
        let view = compiled.build_view(cell_name).map_err(js_err)?;
        match view.pick_at(&compiled, wx, wy, tol, |_| true) {
            Some(pick) => Ok(pick_result_to_js(&pick)),
            None => Ok(JsValue::NULL),
        }
    }

    /// Headless helper for testing hierarchy metadata, display depth truncation, and Box mode
    /// on a compiled binary scene buffer.
    #[wasm_bindgen]
    pub fn inspect_compiled_scene_hierarchy(
        packed: &[u8],
        root_name: &str,
        max_depth: Option<u32>,
        box_mode: bool,
    ) -> Result<JsValue, JsValue> {
        let compiled = decode_compiled_layout(packed).map_err(js_err)?;
        let options = ViewOptions {
            max_depth: max_depth.map(|d| d as usize),
            box_mode,
        };
        let view = compiled
            .build_view_with_options(root_name, options)
            .map_err(js_err)?;
        let hier = CellHierarchy::from_compiled(&compiled);
        let (hierarchy_js, roots_js) = hierarchy_to_js(&hier);

        let obj = Object::new();
        let _ = Reflect::set(&obj, &"hierarchy".into(), &hierarchy_js);
        let _ = Reflect::set(&obj, &"roots".into(), &roots_js);
        let _ = Reflect::set(
            &obj,
            &"maxHierarchyDepth".into(),
            &JsValue::from_f64(hier.max_depth(root_name) as f64),
        );
        let _ = Reflect::set(
            &obj,
            &"instanceCount".into(),
            &JsValue::from_f64(view.instance_count as f64),
        );
        let _ = Reflect::set(
            &obj,
            &"overlayCount".into(),
            &JsValue::from_f64(view.overlay_count as f64),
        );
        let _ = Reflect::set(
            &obj,
            &"collapsedBoxCount".into(),
            &JsValue::from_f64(view.collapsed_box_count as f64),
        );
        let bounds_js = match view.bounds {
            Some(b) => Float64Array::from(b.as_slice()).into(),
            None => JsValue::NULL,
        };
        let _ = Reflect::set(&obj, &"bounds".into(), &bounds_js);

        let boxes = Array::new();
        for b in view.collapsed_box_tree.iter() {
            let bo = Object::new();
            let _ = Reflect::set(&bo, &"cellName".into(), &JsValue::from_str(&b.cell_name));
            let _ = Reflect::set(&bo, &"depth".into(), &JsValue::from_f64(b.depth as f64));
            let _ = Reflect::set(&bo, &"minX".into(), &JsValue::from_f64(b.world_aabb[0]));
            let _ = Reflect::set(&bo, &"minY".into(), &JsValue::from_f64(b.world_aabb[1]));
            let _ = Reflect::set(&bo, &"maxX".into(), &JsValue::from_f64(b.world_aabb[2]));
            let _ = Reflect::set(&bo, &"maxY".into(), &JsValue::from_f64(b.world_aabb[3]));
            boxes.push(&bo);
        }
        let _ = Reflect::set(&obj, &"collapsedBoxes".into(), &boxes);
        Ok(obj.into())
    }

    /// Main-thread WebGPU/WebGL2 instanced GDSII renderer with R-tree spatial culling.
    #[wasm_bindgen]
    pub struct GdsGpuEngine {
        renderer: WgpuRenderer,
        compiled: Option<CompiledLayout>,
        view: Option<CompiledView>,
        layer_mask: LayerUniform,
        current_root: Option<String>,
        max_depth: Option<usize>,
        box_mode: bool,
    }

    #[wasm_bindgen]
    impl GdsGpuEngine {
        /// Initializes `wgpu` on `canvas` (WebGPU primary with automatic WebGL2 fallback).
        pub async fn create(
            canvas: HtmlCanvasElement,
            width: u32,
            height: u32,
        ) -> Result<GdsGpuEngine, JsValue> {
            let renderer = WgpuRenderer::new(canvas, width, height)
                .await
                .map_err(js_err)?;
            Ok(Self {
                renderer,
                compiled: None,
                view: None,
                layer_mask: LayerUniform::default(),
                current_root: None,
                max_depth: None,
                box_mode: true,
            })
        }

        pub fn backend(&self) -> String {
            self.renderer.backend().to_string()
        }

        pub fn resize(&mut self, width: u32, height: u32) {
            self.renderer.resize(width, height);
        }

        pub fn set_clear_color(&mut self, r: f64, g: f64, b: f64, a: f64) {
            self.renderer.set_clear_color(r, g, b, a);
        }

        /// Loads a pre-compiled binary scene buffer produced by `compile_gds_scene` (e.g. from a Web Worker).
        pub fn load_compiled_scene(&mut self, packed: &[u8]) -> Result<JsValue, JsValue> {
            let compiled = decode_compiled_layout(packed).map_err(js_err)?;
            let meta = layout_meta_to_js(&compiled);
            self.renderer.upload_layout_meshes(&compiled);
            self.layer_mask.set_all_visible(true);
            self.compiled = Some(compiled);
            self.view = None;
            self.current_root = None;
            Ok(meta)
        }

        /// Fallback path when running without a Web Worker: parses and tessellates directly.
        pub fn load_gds_bytes(&mut self, raw: &[u8]) -> Result<JsValue, JsValue> {
            self.load_layout_bytes(raw, None)
        }

        /// Fallback path supporting optional file extension/type hint for OASIS/GDSII auto-detection.
        pub fn load_layout_bytes(
            &mut self,
            raw: &[u8],
            file_hint: Option<String>,
        ) -> Result<JsValue, JsValue> {
            let layout = parse_layout(raw, file_hint.as_deref()).map_err(js_err)?;
            let compiled = CompiledLayout::build(layout);
            let meta = layout_meta_to_js(&compiled);
            self.renderer.upload_layout_meshes(&compiled);
            self.layer_mask.set_all_visible(true);
            self.compiled = Some(compiled);
            self.view = None;
            self.current_root = None;
            Ok(meta)
        }

        pub fn clear_scene(&mut self) {
            self.compiled = None;
            self.view = None;
            self.current_root = None;
            let _ = self.renderer.clear();
        }

        fn rebuild_view(&mut self, cell_name: &str) -> Result<JsValue, JsValue> {
            let Some(compiled) = &self.compiled else {
                self.view = None;
                self.current_root = None;
                return Ok(JsValue::NULL);
            };
            let options = ViewOptions {
                max_depth: self.max_depth,
                box_mode: self.box_mode,
            };
            let view = compiled
                .build_view_with_options(cell_name, options)
                .map_err(js_err)?;
            self.renderer.upload_view_extra_meshes(&view);
            let bounds_js = match view.bounds {
                Some(b) => Float64Array::from(b.as_slice()).into(),
                None => JsValue::NULL,
            };
            self.current_root = Some(cell_name.to_string());
            self.view = Some(view);
            Ok(bounds_js)
        }

        /// Builds the instanced hierarchy and R-tree for `cell_name` and returns `[minX, minY, maxX, maxY]` or `null`.
        pub fn select_cell(&mut self, cell_name: &str) -> Result<JsValue, JsValue> {
            self.rebuild_view(cell_name)
        }

        /// Selects `cell_name` with explicit hierarchy display depth (`null`/`undefined` = All) and Box mode.
        pub fn select_cell_with_options(
            &mut self,
            cell_name: &str,
            max_depth: Option<u32>,
            box_mode: bool,
        ) -> Result<JsValue, JsValue> {
            self.max_depth = max_depth.map(|d| d as usize);
            self.box_mode = box_mode;
            self.rebuild_view(cell_name)
        }

        /// Updates the maximum display depth and Box mode for the active root cell and rebuilds the view.
        pub fn set_hierarchy_display(
            &mut self,
            max_depth: Option<u32>,
            box_mode: bool,
        ) -> Result<JsValue, JsValue> {
            self.max_depth = max_depth.map(|d| d as usize);
            self.box_mode = box_mode;
            let Some(root) = self.current_root.clone() else {
                return Ok(JsValue::NULL);
            };
            self.rebuild_view(&root)
        }

        /// Finds all world-space placements of `target_cell` inside `root_name` for tree highlight & zoom.
        pub fn find_cell_instances(
            &self,
            root_name: &str,
            target_cell: &str,
            max_boxes: u32,
        ) -> Result<JsValue, JsValue> {
            let Some(compiled) = &self.compiled else {
                return Ok(JsValue::NULL);
            };
            let res = compiled
                .find_cell_instances(root_name, target_cell, max_boxes as usize)
                .map_err(js_err)?;
            Ok(cell_instances_to_js(&res))
        }

        /// Queries visible collapsed cell bounding boxes large enough to show a readable label.
        pub fn query_visible_box_labels(
            &self,
            scale: f64,
            ox: f64,
            oy: f64,
            css_width: f64,
            css_height: f64,
        ) -> JsValue {
            let out = Array::new();
            let Some(view) = &self.view else {
                return out.into();
            };
            if view.collapsed_box_count == 0 {
                return out.into();
            }
            let (_, _, aabb) = compute_camera(scale, ox, oy, css_width, css_height);
            for item in view.query_visible_collapsed_boxes(aabb, scale, 36.0, 16.0, 256) {
                let obj = Object::new();
                let _ = Reflect::set(
                    &obj,
                    &"cellName".into(),
                    &JsValue::from_str(&item.cell_name),
                );
                let _ = Reflect::set(&obj, &"depth".into(), &JsValue::from_f64(item.depth as f64));
                let _ = Reflect::set(&obj, &"minX".into(), &JsValue::from_f64(item.world_aabb[0]));
                let _ = Reflect::set(&obj, &"minY".into(), &JsValue::from_f64(item.world_aabb[1]));
                let _ = Reflect::set(&obj, &"maxX".into(), &JsValue::from_f64(item.world_aabb[2]));
                let _ = Reflect::set(&obj, &"maxY".into(), &JsValue::from_f64(item.world_aabb[3]));
                out.push(&obj);
            }
            out.into()
        }

        pub fn set_layer_visible(&mut self, layer_idx: u32, visible: bool) {
            let idx = layer_idx as usize;
            self.layer_mask.set_layer_visible(idx, visible);
            self.renderer.set_layer_visible(idx, visible);
        }

        pub fn set_all_layers_visible(&mut self, visible: bool) {
            self.layer_mask.set_all_visible(visible);
            self.renderer.set_all_layers_visible(visible);
        }

        pub fn set_layer_color(&mut self, layer_idx: u32, hex: &str) {
            self.renderer.set_layer_color_hex(layer_idx as usize, hex);
        }

        pub fn set_layer_style(
            &mut self,
            layer_idx: u32,
            fill_hex: &str,
            fill_opacity: f32,
            outline_hex: &str,
            outline_opacity: f32,
        ) {
            self.renderer.set_layer_style_hex(
                layer_idx as usize,
                fill_hex,
                fill_opacity,
                outline_hex,
                outline_opacity,
            );
        }

        /// Click-to-inspect: picks the best visible element at world coordinates `(wx, wy)` within tolerance `tol`.
        pub fn pick_at(&self, wx: f64, wy: f64, tol: f64) -> JsValue {
            let (Some(compiled), Some(view)) = (&self.compiled, &self.view) else {
                return JsValue::NULL;
            };
            match view.pick_at(compiled, wx, wy, tol, |idx| {
                self.layer_mask.is_layer_visible(idx)
            }) {
                Some(pick) => pick_result_to_js(&pick),
                None => JsValue::NULL,
            }
        }

        pub fn render(
            &mut self,
            scale: f64,
            ox: f64,
            oy: f64,
            css_width: f64,
            css_height: f64,
        ) -> Result<u32, JsValue> {
            let Some(view) = &self.view else {
                self.renderer.clear().map_err(js_err)?;
                return Ok(0);
            };
            self.renderer
                .render(view, scale, ox, oy, css_width, css_height)
                .map_err(js_err)
        }

        /// Queries visible text labels and single-point node markers from the spatial R-tree.
        /// Returns an Array of objects `{ isText, layerIdx, x, y, scale, angle, reflect, text }`.
        pub fn query_visible_overlays(
            &self,
            scale: f64,
            ox: f64,
            oy: f64,
            css_width: f64,
            css_height: f64,
        ) -> JsValue {
            let out = Array::new();
            let Some(view) = &self.view else {
                return out.into();
            };
            if view.overlay_count == 0 {
                return out.into();
            }
            let (_, _, mut aabb) = compute_camera(scale, ox, oy, css_width, css_height);
            // Expand slightly so text labels anchored just off-screen still draw cleanly.
            let pad_x = (aabb[2] - aabb[0]) * 0.15;
            let pad_y = (aabb[3] - aabb[1]) * 0.15;
            aabb[0] -= pad_x;
            aabb[1] -= pad_y;
            aabb[2] += pad_x;
            aabb[3] += pad_y;

            for ov in view.query_visible_overlays(aabb) {
                if !self.layer_mask.is_layer_visible(ov.layer_idx as usize) {
                    continue;
                }
                let item = Object::new();
                let _ = Reflect::set(&item, &"isText".into(), &JsValue::from_bool(ov.is_text));
                let _ = Reflect::set(
                    &item,
                    &"layerIdx".into(),
                    &JsValue::from_f64(ov.layer_idx as f64),
                );
                let _ = Reflect::set(&item, &"x".into(), &JsValue::from_f64(ov.x));
                let _ = Reflect::set(&item, &"y".into(), &JsValue::from_f64(ov.y));
                let _ = Reflect::set(&item, &"scale".into(), &JsValue::from_f64(ov.scale));
                let _ = Reflect::set(&item, &"angle".into(), &JsValue::from_f64(ov.angle));
                let _ = Reflect::set(&item, &"reflect".into(), &JsValue::from_bool(ov.reflect));
                let _ = Reflect::set(&item, &"text".into(), &JsValue::from_str(&ov.text));
                out.push(&item);
            }
            out.into()
        }

        pub fn stats(&self) -> JsValue {
            let obj = Object::new();
            let _ = Reflect::set(
                &obj,
                &"backend".into(),
                &JsValue::from_str(self.renderer.backend()),
            );
            let mesh_count = self
                .compiled
                .as_ref()
                .map(|c| c.meshes.len())
                .unwrap_or(0)
                + self
                    .view
                    .as_ref()
                    .map(|v| v.extra_meshes.len())
                    .unwrap_or(0);
            let instance_count = self.view.as_ref().map(|v| v.instance_count).unwrap_or(0);
            let overlay_count = self.view.as_ref().map(|v| v.overlay_count).unwrap_or(0);
            let _ = Reflect::set(&obj, &"meshCount".into(), &JsValue::from_f64(mesh_count as f64));
            let _ = Reflect::set(
                &obj,
                &"instanceCount".into(),
                &JsValue::from_f64(instance_count as f64),
            );
            let _ = Reflect::set(
                &obj,
                &"overlayCount".into(),
                &JsValue::from_f64(overlay_count as f64),
            );
            obj.into()
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm_api::*;

#[cfg(test)]
mod tests {
    use crate::gds::{apply_path_extensions, parse_gds, ElementKind};
    use crate::renderer::{
        build_draw_batches, compute_camera, pack_rgba8, parse_hex_color, LayerUniform,
        MAX_GPU_LAYERS, SHADER_WGSL,
    };
    use crate::scene_codec::{decode_compiled_layout, encode_compiled_layout};
    use crate::spatial::CompiledLayout;
    use crate::tessellate::as_axis_aligned_rect;

    fn pair(n: i32) -> [u8; 2] {
        [((n >> 8) & 0xff) as u8, (n & 0xff) as u8]
    }
    fn quad(n: i32) -> [u8; 4] {
        let hi = pair(n >> 16);
        let lo = pair(n);
        [hi[0], hi[1], lo[0], lo[1]]
    }
    fn record(id: u16, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 4);
        out.extend_from_slice(&pair((data.len() + 4) as i32));
        out.extend_from_slice(&pair(id as i32));
        out.extend_from_slice(data);
        out
    }
    fn ascii(id: u16, value: &str) -> Vec<u8> {
        let mut b = value.as_bytes().to_vec();
        if b.len() % 2 == 1 {
            b.push(0);
        }
        record(id, &b)
    }
    fn xy(coords: &[i32]) -> Vec<u8> {
        let mut data = Vec::with_capacity(coords.len() * 4);
        for &c in coords {
            data.extend_from_slice(&quad(c));
        }
        record(0x1003, &data)
    }
    fn elem(id: u16, fields: &[Vec<u8>]) -> Vec<u8> {
        let mut out = record(id, &[]);
        for f in fields {
            out.extend_from_slice(f);
        }
        out.extend_from_slice(&record(0x1100, &[]));
        out
    }
    fn cell(name: &str, elements: &[Vec<u8>]) -> Vec<u8> {
        let mut out = record(0x0502, &[0u8; 24]);
        out.extend_from_slice(&ascii(0x0606, name));
        for e in elements {
            out.extend_from_slice(e);
        }
        out.extend_from_slice(&record(0x0700, &[]));
        out
    }
    fn header() -> Vec<u8> {
        let mut out = record(0x0002, &pair(600));
        out.extend_from_slice(&record(0x0102, &[0u8; 24]));
        out.extend_from_slice(&ascii(0x0206, "SAMPLE"));
        out.extend_from_slice(&record(
            0x0305,
            &[
                0x3e, 0x41, 0x89, 0x37, 0x4b, 0xc6, 0xa7, 0xf0, 0x39, 0x44, 0xb8, 0x2f, 0xa0,
                0x9b, 0x5a, 0x54,
            ],
        ));
        out
    }
    fn stream(cells: &[Vec<u8>]) -> Vec<u8> {
        let mut out = header();
        for c in cells {
            out.extend_from_slice(c);
        }
        out.extend_from_slice(&record(0x0400, &[]));
        out
    }
    fn fixture() -> Vec<u8> {
        stream(&[
            cell(
                "LEAF",
                &[elem(
                    0x0800,
                    &[
                        record(0x0d02, &pair(1)),
                        record(0x0e02, &pair(0)),
                        xy(&[0, 0, 1000, 0, 1000, 1000, 0, 1000, 0, 0]),
                    ],
                )],
            ),
            cell(
                "TOP",
                &[
                    elem(
                        0x0900,
                        &[
                            record(0x0d02, &pair(2)),
                            record(0x0e02, &pair(1)),
                            record(0x0f03, &quad(100)),
                            xy(&[0, 0, 2000, 0]),
                        ],
                    ),
                    elem(0x0a00, &[ascii(0x1206, "LEAF"), xy(&[500, 500])]),
                ],
            ),
        ])
    }
    fn sref(name: &str, fields: &[Vec<u8>]) -> Vec<u8> {
        let mut all = vec![ascii(0x1206, name)];
        all.extend_from_slice(fields);
        all.push(xy(&[0, 0]));
        elem(0x0a00, &all)
    }
    fn grid(name: &str, cols: i32, rows: i32) -> Vec<u8> {
        let mut cr = Vec::new();
        cr.extend_from_slice(&pair(cols));
        cr.extend_from_slice(&pair(rows));
        elem(
            0x0b00,
            &[
                ascii(0x1206, name),
                record(0x1302, &cr),
                xy(&[0, 0, cols, 0, 0, rows]),
            ],
        )
    }
    fn strans(flags: i32) -> Vec<u8> {
        record(0x1a01, &pair(flags))
    }
    fn mag2() -> Vec<u8> {
        record(0x1b05, &[0x41, 0x20, 0, 0, 0, 0, 0, 0])
    }
    fn rotate90() -> Vec<u8> {
        record(0x1c05, &[0x42, 0x5a, 0, 0, 0, 0, 0, 0])
    }
    fn label_elem() -> Vec<u8> {
        elem(
            0x0c00,
            &[
                record(0x0d02, &pair(5)),
                record(0x1602, &pair(3)),
                xy(&[1, 2]),
                ascii(0x1906, "odd"),
            ],
        )
    }

    #[test]
    fn parses_sample_units_bounds_and_layers() {
        let layout = parse_gds(&fixture()).unwrap();
        assert_eq!(layout.top, "TOP");
        assert!((layout.units[0] - 1e-3).abs() < 1e-12);
        assert!((layout.units[1] - 1e-9).abs() < 1e-18);
        assert_eq!(layout.cell_names(), vec!["LEAF", "TOP"]);
        assert_eq!(layout.layer_strings(), vec!["1:0", "2:1"]);

        let compiled = CompiledLayout::build(layout);
        let view = compiled.build_view("TOP").unwrap();
        assert_eq!(view.bounds, Some([-50.0, -50.0, 2050.0, 1500.0]));
        assert_eq!(view.instance_count, 2); // TOP local batch + LEAF SREF instance
    }

    #[test]
    fn signed_integer_limits_and_closed_box() {
        let box_elem = elem(
            0x2d00,
            &[
                record(0x0d02, &pair(-32768)),
                record(0x2e02, &pair(32767)),
                xy(&[
                    i32::MIN,
                    -2,
                    i32::MAX,
                    -2,
                    i32::MAX,
                    2,
                    i32::MIN,
                    2,
                    i32::MIN,
                    -2,
                ]),
            ],
        );
        let bytes = stream(&[cell("BOX", &[box_elem])]);
        let layout = parse_gds(&bytes).unwrap();
        assert_eq!(layout.layer_strings(), vec!["-32768:32767"]);
        let compiled = CompiledLayout::build(layout);
        let view = compiled.build_view("BOX").unwrap();
        assert_eq!(
            view.bounds,
            Some([i32::MIN as f64, -2.0, i32::MAX as f64, 2.0])
        );
    }

    #[test]
    fn aref_endpoints_reflect_rotate_and_nested_transforms() {
        let array = elem(
            0x0b00,
            &[
                ascii(0x1206, "VIA"),
                strans(0x8000),
                mag2(),
                rotate90(),
                record(0x1302, &[0, 2, 0, 3]),
                xy(&[20, 20, 20, 86, 110, 20]),
            ],
        );
        let parent = elem(
            0x0a00,
            &[
                ascii(0x1206, "MID"),
                strans(0),
                record(0x1b05, &[0x41, 0x18, 0, 0, 0, 0, 0, 0]),
                record(0x1c05, &[0xc2, 0x5a, 0, 0, 0, 0, 0, 0]),
                xy(&[-10, -1]),
            ],
        );
        let bytes = stream(&[
            cell("TOP", &[parent]),
            cell("VIA", &[label_elem()]),
            cell("MID", &[array]),
        ]);
        let layout = parse_gds(&bytes).unwrap();
        assert_eq!(layout.layer_strings(), vec!["5:3"]);
        let compiled = CompiledLayout::build(layout);
        let view = compiled.build_view("TOP").unwrap();
        assert_eq!(view.overlay_count, 6);
        let mut pts: Vec<(f64, f64)> = view
            .overlay_tree
            .iter()
            .map(|o| {
                assert_eq!(o.text, "odd");
                assert!((o.scale - 3.0).abs() < 1e-9);
                (o.x, o.y)
            })
            .collect();
        pts.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap().then(a.0.partial_cmp(&b.0).unwrap()));
        let mut expected = vec![
            (23.0, -37.0),
            (72.5, -37.0),
            (23.0, -82.0),
            (72.5, -82.0),
            (23.0, -127.0),
            (72.5, -127.0),
        ];
        expected.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap().then(a.0.partial_cmp(&b.0).unwrap()));
        for (a, b) in pts.iter().zip(expected.iter()) {
            assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        }
    }

    #[test]
    fn absolute_mag_angle_and_negative_width_paths() {
        let layout = parse_gds(&stream(&[
            cell("A", &[sref("B", &[strans(0), mag2(), rotate90()])]),
            cell(
                "B",
                &[sref(
                    "C",
                    &[strans(0x0006), mag2(), record(0x1c05, &[0u8; 8])],
                )],
            ),
            cell("C", &[label_elem()]),
        ]))
        .unwrap();
        let compiled = CompiledLayout::build(layout);
        let view = compiled.build_view("A").unwrap();
        let ov = view.overlay_tree.iter().next().unwrap();
        assert!((ov.x - 2.0).abs() < 1e-9 && (ov.y - 4.0).abs() < 1e-9);

        let path_neg = elem(
            0x0900,
            &[
                record(0x0d02, &pair(5)),
                record(0x0e02, &pair(2)),
                record(0x0f03, &quad(-4)),
                xy(&[0, 0, 10, 0]),
            ],
        );
        let path_pos = elem(
            0x0900,
            &[
                record(0x0d02, &pair(5)),
                record(0x0e02, &pair(2)),
                record(0x0f03, &quad(4)),
                xy(&[0, 0, 10, 0]),
            ],
        );
        let layout_neg = parse_gds(&stream(&[
            cell("A", &[sref("B", &[strans(0), mag2()])]),
            cell("B", &[path_neg]),
        ]))
        .unwrap();
        let c_neg = CompiledLayout::build(layout_neg);
        assert_eq!(
            c_neg.build_view("A").unwrap().bounds,
            Some([-2.0, -2.0, 22.0, 2.0])
        );

        let layout_pos = parse_gds(&stream(&[
            cell("A", &[sref("B", &[strans(0), mag2()])]),
            cell("B", &[path_pos]),
        ]))
        .unwrap();
        let c_pos = CompiledLayout::build(layout_pos);
        assert_eq!(
            c_pos.build_view("A").unwrap().bounds,
            Some([-4.0, -4.0, 24.0, 4.0])
        );
    }

    #[test]
    fn rejects_malformed_streams_and_trailing_nonzero_bytes() {
        let valid = stream(&[cell("A", &[])]);
        let bad_cases: Vec<Vec<u8>> = vec![
            vec![],
            vec![0, 4, 0],
            vec![0, 2, 0, 0],
            vec![0, 5, 0, 2, 0],
            fixture()[..20].to_vec(),
            valid[..valid.len() - 4].to_vec(),
            [valid.as_slice(), &[1]].concat(),
        ];
        for b in bad_cases {
            assert!(parse_gds(&b).is_err());
        }
        // Wrong dtype checks
        for &offset in &[3usize, 47, 95, valid.len() - 1] {
            let mut wrong = valid.clone();
            wrong[offset] ^= 1;
            let err = parse_gds(&wrong).unwrap_err();
            assert!(err.to_lowercase().contains("data type"), "got: {}", err);
        }
        // Zero tape padding allowed, nonzero rejected
        let mut padded = vec![0u8; 2048];
        let fx = fixture();
        padded[..fx.len()].copy_from_slice(&fx);
        assert_eq!(parse_gds(&padded).unwrap().top, "TOP");
        padded[2047] = 1;
        assert!(parse_gds(&padded).unwrap_err().contains("Data after ENDLIB"));
    }

    #[test]
    fn rejects_cycles_missing_cells_deep_chains_and_overflow() {
        let top = cell("A", &[sref("B", &[]), sref("B", &[])]);
        let c1 = CompiledLayout::build(parse_gds(&stream(&[top.clone()])).unwrap());
        assert!(c1
            .build_view("A")
            .err()
            .unwrap()
            .contains("Missing referenced cell"));

        let c2 = CompiledLayout::build(
            parse_gds(&stream(&[top.clone(), cell("B", &[sref("A", &[])])])).unwrap(),
        );
        assert!(c2.build_view("A").err().unwrap().contains("Cyclic"));

        let chain: Vec<Vec<u8>> = (0..200)
            .map(|i| cell(&i.to_string(), &[sref(&(i + 1).to_string(), &[])]))
            .chain(std::iter::once(cell("200", &[])))
            .collect();
        let c3 = CompiledLayout::build(parse_gds(&stream(&chain)).unwrap());
        assert!(c3.build_view("0").err().unwrap().contains("deep"));

        let c4 = CompiledLayout::build(
            parse_gds(&stream(&[cell("A", &[grid("B", 32767, 4)]), cell("B", &[])])).unwrap(),
        );
        assert!(c4.build_view("A").err().unwrap().contains("too large"));

        let huge = record(0x1b05, &[0x7f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        let c5 = CompiledLayout::build(
            parse_gds(&stream(&[
                cell("A", &[sref("B", &[huge.clone()])]),
                cell("B", &[sref("C", &[huge.clone()])]),
                cell("C", &[sref("D", &[huge.clone()])]),
                cell("D", &[sref("E", &[huge])]),
                cell(
                    "E",
                    &[elem(
                        0x1500,
                        &[record(0x0d02, &pair(5)), xy(&[i32::MAX, i32::MAX])],
                    )],
                ),
            ]))
            .unwrap(),
        );
        let err = c5.build_view("A").err().unwrap().to_lowercase();
        assert!(err.contains("overflow") || err.contains("magnification"));
    }

    #[test]
    fn tessellates_rects_fast_and_non_rects_via_lyon_without_flattening_aref() {
        // Concave L-shape polygon + axis-aligned rectangle in LEAF, instanced 20x20 via AREF!
        let rect = elem(
            0x0800,
            &[
                record(0x0d02, &pair(1)),
                record(0x0e02, &pair(0)),
                xy(&[0, 0, 10, 0, 10, 10, 0, 10, 0, 0]),
            ],
        );
        let l_shape = elem(
            0x0800,
            &[
                record(0x0d02, &pair(2)),
                record(0x0e02, &pair(0)),
                xy(&[20, 0, 40, 0, 40, 10, 30, 10, 30, 30, 20, 30, 20, 0]),
            ],
        );
        let round_path = elem(
            0x0900,
            &[
                record(0x0d02, &pair(3)),
                record(0x0e02, &pair(0)),
                record(0x0f03, &quad(6)),
                record(0x2102, &pair(1)),
                xy(&[0, 50, 50, 50, 50, 80]),
            ],
        );
        let mut cr = Vec::new();
        cr.extend_from_slice(&pair(20));
        cr.extend_from_slice(&pair(20));
        let aref = elem(
            0x0b00,
            &[
                ascii(0x1206, "LEAF"),
                record(0x1302, &cr),
                xy(&[0, 0, 2000, 0, 0, 2000]),
            ],
        );
        let bytes = stream(&[
            cell("LEAF", &[rect, l_shape, round_path]),
            cell("TOP", &[aref]),
        ]);
        let layout = parse_gds(&bytes).unwrap();
        let compiled = CompiledLayout::build(layout);

        // Only 1 shared mesh for LEAF (fast-path rect + lyon L-shape + lyon round path)
        assert_eq!(compiled.meshes.len(), 1);
        assert_eq!(compiled.meshes[0].rect_count, 1);
        assert_eq!(compiled.meshes[0].lyon_count, 2);
        assert!(compiled.meshes[0].tri_indices.len() > 6);

        // 400 GPU instances referencing that single shared mesh — NOT flattened!
        let view = compiled.build_view("TOP").unwrap();
        assert_eq!(view.instance_count, 400);

        // R-tree spatial culling: query only bottom-left corner [0, 0, 150, 150]
        let visible = view.query_visible_instances([0.0, 0.0, 150.0, 150.0]);
        assert!(
            visible.len() < 16 && !visible.is_empty(),
            "expected culled subset, got {}",
            visible.len()
        );

        let (_, view_center, _) = compute_camera(1.0, 0.0, 200.0, 200.0, 200.0);
        let mut gpu_inst = Vec::new();
        let mut ranges = Vec::new();
        build_draw_batches(&visible, view_center, &mut gpu_inst, &mut ranges);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].0, 0);
        assert_eq!(gpu_inst.len(), visible.len());
    }

    #[test]
    fn scene_codec_round_trip_preserves_geometry_and_bounds() {
        let layout = parse_gds(&fixture()).unwrap();
        let compiled = CompiledLayout::build(layout);
        let packed = encode_compiled_layout(&compiled);
        let decoded = decode_compiled_layout(&packed).unwrap();
        assert_eq!(decoded.layout.top, "TOP");
        assert_eq!(decoded.layout.layer_strings(), vec!["1:0", "2:1"]);
        assert_eq!(decoded.meshes.len(), compiled.meshes.len());
        let view = decoded.build_view("TOP").unwrap();
        assert_eq!(view.bounds, Some([-50.0, -50.0, 2050.0, 1500.0]));
    }

    #[test]
    fn layer_uniform_bitmask_and_webgl2_ubo_budget() {
        assert!(std::mem::size_of::<LayerUniform>() <= 16384);
        let mut u = LayerUniform::default();
        assert!(u.is_layer_visible(0));
        assert!(u.is_layer_visible(511));
        u.set_layer_visible(73, false);
        assert!(!u.is_layer_visible(73));
        assert!(u.is_layer_visible(72));
        assert!(u.is_layer_visible(74));
        u.set_all_visible(false);
        assert!(!u.is_layer_visible(0));
        u.set_layer_visible(MAX_GPU_LAYERS - 1, true);
        assert!(u.is_layer_visible(MAX_GPU_LAYERS - 1));
        assert_eq!(parse_hex_color("#59c3ff"), Some([0x59, 0xc3, 0xff]));
        assert_eq!(
            apply_path_extensions(&[[0.0, 0.0], [10.0, 0.0]], 4, 3, 5, 1.0),
            vec![[-3.0, 0.0], [15.0, 0.0]]
        );
        assert!(as_axis_aligned_rect(&[[0, 0], [10, 0], [10, 5], [0, 5], [0, 0]]).is_some());
        assert!(as_axis_aligned_rect(&[[0, 0], [10, 1], [10, 5], [0, 5], [0, 0]]).is_none());
    }

    #[test]
    fn wgsl_shader_compiles_and_validates_for_webgpu_and_webgl2() {
        let module = wgpu::naga::front::wgsl::parse_str(SHADER_WGSL)
            .expect("WGSL shader failed to parse");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        );
        let info = validator
            .validate(&module)
            .expect("WGSL shader failed naga validation");

        // Verify vertex and fragment entry points exist.
        assert_eq!(module.entry_points.len(), 2);
        assert_eq!(module.entry_points[0].name, "vs_main");
        assert_eq!(module.entry_points[1].name, "fs_main");
        let _ = info;
    }

    #[test]
    fn layer_uniform_packs_fill_and_outline_styles_within_ubo_limit() {
        assert!(std::mem::size_of::<LayerUniform>() <= 16384);
        let mut u = LayerUniform::default();
        u.set_layer_style(3, [0x12, 0x34, 0x56], 0.5, [0xfe, 0xdc, 0xba], 0.0);
        assert_eq!(u.fill_color_packed(3), pack_rgba8(0x12, 0x34, 0x56, 0.5));
        assert_eq!(u.outline_color_packed(3), pack_rgba8(0xfe, 0xdc, 0xba, 0.0));
        assert_eq!(parse_hex_color("#f0a"), Some([0xff, 0x00, 0xaa]));
        assert_eq!(parse_hex_color("#80112233"), Some([0x11, 0x22, 0x33]));
    }

    #[test]
    fn pick_at_inspects_instanced_cells_paths_and_respects_visibility_and_codec() {
        let layout = parse_gds(&fixture()).unwrap();
        let compiled = CompiledLayout::build(layout);
        // Round-trip through binary scene codec (Web Worker -> main thread path)
        let packed = encode_compiled_layout(&compiled);
        let decoded = decode_compiled_layout(&packed).unwrap();
        let view = decoded.build_view("TOP").unwrap();

        // Hit the SREF'd LEAF boundary placed at (500, 500)..(1500, 1500)
        let hit_leaf = view
            .pick_at(&decoded, 900.0, 900.0, 10.0, |_| true)
            .expect("expected LEAF hit");
        assert_eq!(hit_leaf.cell, "LEAF");
        assert_eq!(hit_leaf.kind, ElementKind::Boundary);
        assert_eq!((hit_leaf.layer, hit_leaf.datatype), (1, 0));
        assert_eq!(hit_leaf.bbox, [500.0, 500.0, 1500.0, 1500.0]);
        assert_eq!(hit_leaf.width, 1000.0);
        assert_eq!(hit_leaf.height, 1000.0);

        // Hit the TOP path along y=0, x in [0..2000], width=100
        let hit_path = view
            .pick_at(&decoded, 200.0, 10.0, 5.0, |_| true)
            .expect("expected TOP path hit");
        assert_eq!(hit_path.cell, "TOP");
        assert_eq!(hit_path.kind, ElementKind::Path);
        assert_eq!((hit_path.layer, hit_path.datatype), (2, 1));
        assert_eq!(hit_path.path_width, Some(100.0));
        assert_eq!(hit_path.bbox, [-50.0, -50.0, 2050.0, 50.0]);

        // Hidden layer is skipped
        let mut mask = LayerUniform::default();
        mask.set_layer_visible(hit_leaf.layer_idx as usize, false);
        assert!(view
            .pick_at(&decoded, 900.0, 900.0, 10.0, |i| mask.is_layer_visible(i))
            .is_none());

        // Clicking empty space returns None
        assert!(view
            .pick_at(&decoded, -500.0, -500.0, 10.0, |_| true)
            .is_none());
    }

    // ---- OASIS (SEMI P39) synthetic binary helpers & tests ----

    fn oas_uint(buf: &mut Vec<u8>, mut v: u64) {
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            buf.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn oas_int_internal(buf: &mut Vec<u8>, mag: u64, skip_bits: u32, low_bits: u8) {
        let first_bits = 7 - skip_bits;
        let first_mask = (1u64 << first_bits) - 1;
        let mut b = low_bits | (((mag & first_mask) as u8) << skip_bits);
        let mut rem = mag >> first_bits;
        if rem != 0 {
            b |= 0x80;
        }
        buf.push(b);
        while rem != 0 {
            let mut nb = (rem & 0x7f) as u8;
            rem >>= 7;
            if rem != 0 {
                nb |= 0x80;
            }
            buf.push(nb);
        }
    }

    fn oas_int(buf: &mut Vec<u8>, v: i64) {
        let neg = v < 0;
        let mag = v.unsigned_abs();
        oas_int_internal(buf, mag, 1, if neg { 1 } else { 0 });
    }

    fn oas_gdelta(buf: &mut Vec<u8>, dx: i64, dy: i64) {
        // 2-value g-delta: bit 0 = 1, bit 1 = sign(dx), then signed dy
        let xneg = dx < 0;
        oas_int_internal(buf, dx.unsigned_abs(), 2, 1 | if xneg { 2 } else { 0 });
        oas_int(buf, dy);
    }

    fn oas_str(buf: &mut Vec<u8>, s: &str) {
        oas_uint(buf, s.len() as u64);
        buf.extend_from_slice(s.as_bytes());
    }

    fn oas_real_uint(buf: &mut Vec<u8>, v: u64) {
        buf.push(0); // RealPositiveInteger
        oas_uint(buf, v);
    }

    fn oas_real_f64(buf: &mut Vec<u8>, v: f64) {
        buf.push(7); // RealDouble (LE)
        buf.extend_from_slice(&v.to_le_bytes());
    }

    fn oas_start(unit_dbu_per_um: u64) -> Vec<u8> {
        let mut b = b"%SEMI-OASIS\r\n".to_vec();
        b.push(1); // START
        oas_str(&mut b, "1.0");
        oas_real_uint(&mut b, unit_dbu_per_um);
        oas_uint(&mut b, 1); // offset-flag = 1 (offsets in END)
        b
    }

    fn oas_end(buf: &mut Vec<u8>) {
        buf.push(2); // END
        for _ in 0..12 {
            oas_uint(buf, 0);
        }
        // 1 byte ID + 12 offsets + 2-byte length + 240 padding + 1 scheme = 256.
        oas_uint(buf, 240);
        buf.extend_from_slice(&[0; 240]);
        oas_uint(buf, 0); // validation scheme = none
    }

    fn oas_cblock(buf: &mut Vec<u8>, inner: &[u8]) {
        let compressed = miniz_oxide::deflate::compress_to_vec(inner, 6);
        buf.push(34); // CBLOCK
        oas_uint(buf, 0); // RFC 1951 raw deflate
        oas_uint(buf, inner.len() as u64);
        oas_uint(buf, compressed.len() as u64);
        buf.extend_from_slice(&compressed);
    }

    #[test]
    fn oasis_auto_detect_and_full_primitive_pipeline() {
        use crate::{detect_layout_format, parse_layout, LayoutFormat};

        let mut oas = oas_start(1000);

        // LAYERNAME (11) to verify skipping intervals cleanly
        oas.push(11);
        oas_str(&mut oas, "M1");
        oas.push(3); // single value
        oas_uint(&mut oas, 1);
        oas.push(0); // all values

        // CELL by ref-num 0 ("LEAF" defined at end of file to test deferred resolution!)
        oas.push(13);
        oas_uint(&mut oas, 0);

        // RECTANGLE (20): layer=1, dt=0, w=1000, h=500, x=0, y=0 -> info = 0x01|0x02|0x40|0x20|0x10|0x08 = 0x7b
        oas.push(20);
        oas.push(0x7b);
        oas_uint(&mut oas, 1);
        oas_uint(&mut oas, 0);
        oas_uint(&mut oas, 1000);
        oas_uint(&mut oas, 500);
        oas_int(&mut oas, 0);
        oas_int(&mut oas, 0);

        // Square RECTANGLE (S=1, W=200, X=100, Y=600) — must not overwrite modal H=500
        oas.push(20);
        oas.push(0x80 | 0x40 | 0x10 | 0x08);
        oas_uint(&mut oas, 200);
        oas_int(&mut oas, 100);
        oas_int(&mut oas, 600);

        // TRAPEZOID_AB (23): horizontal (bit7=0), layer=2, dt=1, w=400, h=200, da=50, db=-50, x=0, y=1000
        oas.push(23);
        oas.push(0x7b);
        oas_uint(&mut oas, 2);
        oas_uint(&mut oas, 1);
        oas_uint(&mut oas, 400);
        oas_uint(&mut oas, 200);
        oas_int(&mut oas, 50);
        oas_int(&mut oas, -50);
        oas_int(&mut oas, 0);
        oas_int(&mut oas, 1000);

        // CTRAPEZOID (26): type 16 (right triangle w=100), x=500, y=1000
        oas.push(26);
        oas.push(0x80 | 0x40 | 0x10 | 0x08);
        oas.push(16);
        oas_uint(&mut oas, 100);
        oas_int(&mut oas, 500);
        oas_int(&mut oas, 1000);

        // POLYGON (21): Manhattan H-first (type 0) L-shape, layer=3, dt=0, x=700, y=0
        oas.push(21);
        oas.push(0x01 | 0x02 | 0x20 | 0x10 | 0x08);
        oas_uint(&mut oas, 3);
        oas_uint(&mut oas, 0);
        oas.push(0); // Manhattan H-first
        oas_uint(&mut oas, 4); // 4 deltas -> + closing corner -> 6-vertex L-shape
        oas_int(&mut oas, 200); // H
        oas_int(&mut oas, 100); // V
        oas_int(&mut oas, -100); // H
        oas_int(&mut oas, 200); // V
        oas_int(&mut oas, 700);
        oas_int(&mut oas, 0);

        // CIRCLE (27): layer=4, dt=0, r=50, x=900, y=900
        oas.push(27);
        oas.push(0x01 | 0x02 | 0x20 | 0x10 | 0x08);
        oas_uint(&mut oas, 4);
        oas_uint(&mut oas, 0);
        oas_uint(&mut oas, 50);
        oas_int(&mut oas, 900);
        oas_int(&mut oas, 900);

        // CELL by explicit name "TOP" (14)
        oas.push(14);
        oas_str(&mut oas, "TOP");

        // PATH (22): layer=5, dt=2, half-width=50 (full width=100), custom ext (start=10, end=20), x=0, y=0, 1 gdelta (2000, 0)
        oas.push(22);
        oas.push(0x80 | 0x40 | 0x20 | 0x10 | 0x08 | 0x02 | 0x01);
        oas_uint(&mut oas, 5);
        oas_uint(&mut oas, 2);
        oas_uint(&mut oas, 50);
        oas.push(0x0c | 0x03); // explicit start & end extensions
        oas_int(&mut oas, 10);
        oas_int(&mut oas, 20);
        oas.push(4); // General g-delta point-list
        oas_uint(&mut oas, 1);
        oas_gdelta(&mut oas, 2000, 0);
        oas_int(&mut oas, 0);
        oas_int(&mut oas, 0);

        // TEXT (19): explicit ref-num 0 ("PORT_A" defined later), layer=6, dt=0, x=100, y=200
        oas.push(19);
        oas.push(0x40 | 0x20 | 0x10 | 0x08 | 0x02 | 0x01);
        oas_uint(&mut oas, 0);
        oas_uint(&mut oas, 6);
        oas_uint(&mut oas, 0);
        oas_int(&mut oas, 100);
        oas_int(&mut oas, 200);

        // PLACEMENT (17): explicit ref-num 0 ("LEAF"), x=500, y=500
        oas.push(17);
        oas.push(0x80 | 0x40 | 0x20 | 0x10);
        oas_uint(&mut oas, 0);
        oas_int(&mut oas, 500);
        oas_int(&mut oas, 500);

        // PROPERTY (28) + LAST_PROPERTY (29) to verify clean skipping
        oas.push(28);
        oas.push(0x10 | 0x04); // 1 value, explicit string name
        oas_str(&mut oas, "S_TOP_CELL");
        oas.push(10); // AString
        oas_str(&mut oas, "TOP");
        oas.push(29); // LAST_PROPERTY

        // Deferred name tables right before END
        oas.push(3); // CELLNAME implicit -> 0 = "LEAF"
        oas_str(&mut oas, "LEAF");
        oas.push(5); // TEXTSTRING implicit -> 0 = "PORT_A"
        oas_str(&mut oas, "PORT_A");

        oas_end(&mut oas);

        assert_eq!(detect_layout_format(&oas, None), LayoutFormat::Oasis);
        assert_eq!(detect_layout_format(&[], Some("chip.oas")), LayoutFormat::Oasis);
        assert_eq!(detect_layout_format(&[], Some("oas")), LayoutFormat::Oasis);
        assert_eq!(detect_layout_format(&fixture(), Some("chip.gds")), LayoutFormat::Gds);

        let layout = parse_layout(&oas, None).expect("OASIS parse should succeed");
        assert_eq!(layout.top, "TOP");
        assert!((layout.units[0] - 1e-3).abs() < 1e-12);
        assert!((layout.units[1] - 1e-9).abs() < 1e-18);
        assert_eq!(layout.cell_names(), vec!["LEAF", "TOP"]);
        assert_eq!(
            layout.layer_strings(),
            vec!["1:0", "2:1", "3:0", "4:0", "5:2", "6:0"]
        );

        let compiled = CompiledLayout::build(layout);
        // LEAF has 2 axis-aligned rects (rect + square) and 4 lyon polygons (trap, ctrap, L-poly, circle)
        let leaf_mesh = &compiled.meshes[0];
        assert_eq!(leaf_mesh.rect_count, 2);
        assert_eq!(leaf_mesh.lyon_count, 4);

        // Round-trip through binary scene codec + build view + click-to-inspect
        let packed = encode_compiled_layout(&compiled);
        let decoded = decode_compiled_layout(&packed).unwrap();
        let view = decoded.build_view("TOP").unwrap();
        assert_eq!(view.overlay_count, 1);
        let ov = view.overlay_tree.iter().next().unwrap();
        assert_eq!(ov.text, "PORT_A");
        assert_eq!((ov.x, ov.y), (100.0, 200.0));

        // Pick SREF'd LEAF rectangle placed at (500, 500)..(1500, 1000)
        let hit_rect = view
            .pick_at(&decoded, 900.0, 750.0, 10.0, |_| true)
            .expect("expected LEAF rect hit");
        assert_eq!(hit_rect.cell, "LEAF");
        assert_eq!(hit_rect.kind, ElementKind::Boundary);
        assert_eq!((hit_rect.layer, hit_rect.datatype), (1, 0));
        assert_eq!(hit_rect.bbox, [500.0, 500.0, 1500.0, 1000.0]);

        // Pick TOP path at (1000, 0), width 100, begin_ext 10, end_ext 20
        let hit_path = view
            .pick_at(&decoded, 1000.0, 0.0, 5.0, |_| true)
            .expect("expected TOP path hit");
        assert_eq!(hit_path.cell, "TOP");
        assert_eq!(hit_path.kind, ElementKind::Path);
        assert_eq!((hit_path.layer, hit_path.datatype), (5, 2));
        assert_eq!(hit_path.path_width, Some(100.0));
        assert_eq!(hit_path.bbox, [-60.0, -50.0, 2070.0, 50.0]);
    }

    #[test]
    fn oasis_cblock_decompression_and_relative_modal_coords() {
        use crate::parse_layout;

        let mut inner = Vec::new();
        // CELL "CBLOCK_TOP"
        inner.push(14);
        oas_str(&mut inner, "CBLOCK_TOP");
        // XYRELATIVE (16)
        inner.push(16);
        // RECTANGLE 1 at (10, 20), w=100, h=50, layer=7, dt=3
        inner.push(20);
        inner.push(0x7b);
        oas_uint(&mut inner, 7);
        oas_uint(&mut inner, 3);
        oas_uint(&mut inner, 100);
        oas_uint(&mut inner, 50);
        oas_int(&mut inner, 10);
        oas_int(&mut inner, 20);
        // RECTANGLE 2 using modal layer/dt/w/h, relative delta (+200, +30) -> (210, 50)
        inner.push(20);
        inner.push(0x10 | 0x08);
        oas_int(&mut inner, 200);
        oas_int(&mut inner, 30);
        // TEXT "CBLK" at (5, 5), layer=7, dt=3
        inner.push(19);
        inner.push(0x40 | 0x10 | 0x08 | 0x02 | 0x01);
        oas_str(&mut inner, "CBLK");
        oas_uint(&mut inner, 7);
        oas_uint(&mut inner, 3);
        oas_int(&mut inner, 5);
        oas_int(&mut inner, 5);

        let mut oas = oas_start(2000);
        oas_cblock(&mut oas, &inner);
        oas_end(&mut oas);

        let layout = parse_layout(&oas, Some("compressed.oas")).unwrap();
        assert_eq!(layout.top, "CBLOCK_TOP");
        assert!((layout.units[1] - 5e-10).abs() < 1e-18);
        assert_eq!(layout.layer_strings(), vec!["7:3"]);
        let compiled = CompiledLayout::build(layout);
        let view = compiled.build_view("CBLOCK_TOP").unwrap();
        // Rect 1: [10..110, 20..70], Rect 2: [210..310, 50..100], Text: (5, 5)
        assert_eq!(view.bounds, Some([5.0, 5.0, 310.0, 100.0]));
        assert_eq!(view.overlay_count, 1);
        assert_eq!(view.overlay_tree.iter().next().unwrap().text, "CBLK");
    }

    #[test]
    fn oasis_placement_transforms_and_repetitions_preserve_gpu_instancing() {
        use crate::parse_layout;

        let mut oas = oas_start(1000);

        // CELL "UNIT" with one 10x20 rectangle
        oas.push(14);
        oas_str(&mut oas, "UNIT");
        oas.push(20);
        oas.push(0x7b);
        oas_uint(&mut oas, 1);
        oas_uint(&mut oas, 0);
        oas_uint(&mut oas, 10);
        oas_uint(&mut oas, 20);
        oas_int(&mut oas, 0);
        oas_int(&mut oas, 0);

        // CELL "GRID" placing UNIT in a 5x4 rectangular repetition (type 1)
        oas.push(14);
        oas_str(&mut oas, "GRID");
        oas.push(17); // PLACEMENT
        oas.push(0x80 | 0x20 | 0x10 | 0x08); // name + x + y + repetition
        oas_str(&mut oas, "UNIT");
        oas_int(&mut oas, 0);
        oas_int(&mut oas, 0);
        oas.push(1); // Type 1: RectGrid
        oas_uint(&mut oas, 3); // cols = 2 + 3 = 5
        oas_uint(&mut oas, 2); // rows = 2 + 2 = 4
        oas_uint(&mut oas, 100); // dx = 100
        oas_uint(&mut oas, 200); // dy = 200

        // Also test PLACEMENT_TRANSFORM (18) with mag=2.0, angle=90 deg, reflect=false
        oas.push(14);
        oas_str(&mut oas, "XFORM");
        oas.push(18);
        oas.push(0x80 | 0x20 | 0x10 | 0x04 | 0x02); // name + x + y + mag + angle
        oas_str(&mut oas, "UNIT");
        oas_real_f64(&mut oas, 2.0);
        oas_real_f64(&mut oas, 90.0);
        oas_int(&mut oas, 100);
        oas_int(&mut oas, 50);

        // Also test geometry repetition (type 4 ExplicitX + type 0 modal reuse)
        oas.push(14);
        oas_str(&mut oas, "GEOM_REP");
        oas.push(20);
        oas.push(0x7b | 0x04);
        oas_uint(&mut oas, 2);
        oas_uint(&mut oas, 0);
        oas_uint(&mut oas, 10);
        oas_uint(&mut oas, 10);
        oas_int(&mut oas, 0);
        oas_int(&mut oas, 0);
        oas.push(4); // ExplicitX
        oas_uint(&mut oas, 1); // count = 1 + 1 = 2 displacements -> 3 total rects at x=0, 30, 80
        oas_uint(&mut oas, 30);
        oas_uint(&mut oas, 50);
        // Reuse repetition (type 0) at y=100
        oas.push(20);
        oas.push(0x08 | 0x04);
        oas_int(&mut oas, 100);
        oas.push(0);

        oas_end(&mut oas);

        let layout = parse_layout(&oas, None).unwrap();
        let compiled = CompiledLayout::build(layout);

        // Verify UNIT mesh is shared across all 20 GPU instances (not flattened!)
        let grid_view = compiled.build_view("GRID").unwrap();
        assert_eq!(grid_view.instance_count, 20);
        assert_eq!(grid_view.bounds, Some([0.0, 0.0, 410.0, 620.0]));
        let visible = grid_view.query_visible_instances([0.0, 0.0, 150.0, 250.0]);
        assert_eq!(visible.len(), 4);

        // Verify PLACEMENT_TRANSFORM: [0..10, 0..20] scaled 2x -> [0..20, 0..40], rot 90 -> [-40..0, 0..20], + (100, 50) -> [60..100, 50..70]
        let xform_view = compiled.build_view("XFORM").unwrap();
        let xb = xform_view.bounds.unwrap();
        assert!((xb[0] - 60.0).abs() < 1e-6);
        assert!((xb[1] - 50.0).abs() < 1e-6);
        assert!((xb[2] - 100.0).abs() < 1e-6);
        assert!((xb[3] - 70.0).abs() < 1e-6);

        // Verify ExplicitX + modal reuse repetition: 6 rects spanning [0..90, 0..110]
        let rep_view = compiled.build_view("GEOM_REP").unwrap();
        assert_eq!(rep_view.bounds, Some([0.0, 0.0, 90.0, 110.0]));
        let hit = rep_view
            .pick_at(&compiled, 85.0, 105.0, 2.0, |_| true)
            .expect("expected repeated rect hit");
        assert_eq!(hit.bbox, [80.0, 100.0, 90.0, 110.0]);
    }

    #[test]
    fn oasis_end_validation_and_trailing_data() {
        use crate::oasis::parse_oasis;
        let mut file = oas_start(1000);
        file.push(14);
        oas_str(&mut file, "TOP");
        oas_end(&mut file);
        assert!(parse_oasis(&file).is_ok());
        let mut trailing = file.clone();
        trailing.push(0);
        assert!(parse_oasis(&trailing).is_err());
        let mut truncated = file.clone();
        truncated.pop();
        assert!(parse_oasis(&truncated).is_err());
        let end = file.len() - 256;
        let mut checksum = file[..end].to_vec();
        checksum.push(2);
        checksum.extend_from_slice(&[0; 12]);
        oas_uint(&mut checksum, 236);
        checksum.extend_from_slice(&[0; 236]);
        oas_uint(&mut checksum, 2);
        let sum = checksum[b"%SEMI-OASIS\r\n".len()..].iter()
            .fold(0u32, |sum, &byte| sum.wrapping_add(byte as u32));
        checksum.extend_from_slice(&sum.to_le_bytes());
        assert!(parse_oasis(&checksum).is_ok());
        *checksum.last_mut().unwrap() ^= 1;
        assert!(parse_oasis(&checksum).is_err());
    }

    #[test]
    fn oasis_rejects_malformed_streams_and_corrupt_cblocks() {
        use crate::oasis::parse_oasis;
        use crate::parse_layout;

        assert!(parse_layout(&[], Some("empty.oas"))
            .unwrap_err()
            .contains("empty"));
        assert!(parse_layout(b"NOT_OASIS", Some("bad.oas")).is_err());

        // Missing END
        let no_end = oas_start(1000);
        assert!(parse_oasis(&no_end).unwrap_err().contains("END"));

        // Unsupported version
        let mut bad_ver = b"%SEMI-OASIS\r\n\x01".to_vec();
        oas_str(&mut bad_ver, "2.0");
        oas_real_uint(&mut bad_ver, 1000);
        oas_uint(&mut bad_ver, 1);
        oas_end(&mut bad_ver);
        assert!(parse_oasis(&bad_ver).unwrap_err().contains("version"));

        // Corrupt CBLOCK payload
        let mut bad_cb = oas_start(1000);
        bad_cb.push(34);
        oas_uint(&mut bad_cb, 0);
        oas_uint(&mut bad_cb, 16);
        oas_uint(&mut bad_cb, 4);
        bad_cb.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
        oas_end(&mut bad_cb);
        assert!(parse_oasis(&bad_cb).unwrap_err().contains("CBLOCK"));

        // Unresolved CELLNAME reference
        let mut missing_name = oas_start(1000);
        missing_name.push(13);
        oas_uint(&mut missing_name, 99);
        oas_end(&mut missing_name);
        assert!(parse_oasis(&missing_name)
            .unwrap_err()
            .contains("Unresolved OASIS CELLNAME"));
    }

    fn rect_elem(layer_num: i32, dt: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<u8> {
        elem(
            0x0800,
            &[
                record(0x0d02, &pair(layer_num)),
                record(0x0e02, &pair(dt)),
                xy(&[x0, y0, x1, y0, x1, y1, x0, y1, x0, y0]),
            ],
        )
    }

    fn sref_at(name: &str, x: i32, y: i32) -> Vec<u8> {
        elem(0x0a00, &[ascii(0x1206, name), xy(&[x, y])])
    }

    fn deep_hierarchy_fixture() -> Vec<u8> {
        // TOP (depth 0): local rect [0..50, 0..50], SREF MID @ (100, 0), SREF MID @ (500, 0)
        // MID (depth 1): local rect [0..20, 0..20], SREF LEAF_VIA @ (40, 40), AREF 2x2 PAD @ (200, 0)
        // LEAF_VIA (depth 2): local rect [0..30, 0..30] + text label
        // PAD (depth 2): local rect [0..10, 0..10]
        // ORPHAN (independent root): local rect [0..5, 0..5]
        let aref_pad = elem(
            0x0b00,
            &[
                ascii(0x1206, "PAD"),
                record(0x1302, &[0, 2, 0, 2]),
                xy(&[200, 0, 240, 0, 200, 40]),
            ],
        );
        stream(&[
            cell("LEAF_VIA", &[rect_elem(1, 0, 0, 0, 30, 30), label_elem()]),
            cell("PAD", &[rect_elem(2, 0, 0, 0, 10, 10)]),
            cell(
                "MID",
                &[
                    rect_elem(3, 0, 0, 0, 20, 20),
                    sref_at("LEAF_VIA", 40, 40),
                    aref_pad,
                ],
            ),
            cell(
                "TOP",
                &[
                    rect_elem(4, 0, 0, 0, 50, 50),
                    sref_at("MID", 100, 0),
                    sref_at("MID", 500, 0),
                ],
            ),
            cell("ORPHAN", &[rect_elem(5, 0, 0, 0, 5, 5)]),
        ])
    }

    #[test]
    fn hierarchy_tree_builds_parent_child_counts_roots_cycles_and_search() {
        use crate::hierarchy::{filter_hierarchy_tree, CellHierarchy};

        let layout = parse_gds(&deep_hierarchy_fixture()).unwrap();
        let compiled = CompiledLayout::build(layout);
        // Verify hierarchy survives Web Worker scene codec round-trip
        let packed = encode_compiled_layout(&compiled);
        let decoded = decode_compiled_layout(&packed).unwrap();

        let hier = CellHierarchy::from_compiled(&decoded);
        assert_eq!(hier.top, "TOP");
        assert_eq!(hier.roots, vec!["TOP", "ORPHAN"]);
        assert_eq!(hier.max_depth("TOP"), 2);
        assert_eq!(hier.max_depth("MID"), 1);
        assert_eq!(hier.max_depth("LEAF_VIA"), 0);
        assert_eq!(hier.max_depth("ORPHAN"), 0);

        let tree = hier.build_tree(None);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].name, "TOP");
        assert_eq!(tree[0].element_count, 1);
        assert_eq!(tree[0].children.len(), 1);
        let mid = &tree[0].children[0];
        assert_eq!(mid.name, "MID");
        assert_eq!(mid.instances, 2); // aggregated across two SREFs
        assert_eq!(mid.depth, 1);
        assert_eq!(mid.path, "TOP/MID");
        assert_eq!(mid.children.len(), 2);
        assert_eq!(mid.children[0].name, "LEAF_VIA");
        assert_eq!(mid.children[0].instances, 1);
        assert_eq!(mid.children[0].depth, 2);
        assert_eq!(mid.children[1].name, "PAD");
        assert_eq!(mid.children[1].instances, 4); // 2x2 AREF

        // Case-insensitive search preserves ancestor paths (TOP -> MID -> LEAF_VIA)
        let (filtered, matches) = filter_hierarchy_tree(&tree, "via");
        assert_eq!(matches, 1);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "TOP");
        assert!(!filtered[0].matched);
        assert!(filtered[0].has_matching_descendant);
        assert_eq!(filtered[0].children[0].name, "MID");
        assert!(filtered[0].children[0].has_matching_descendant);
        assert_eq!(filtered[0].children[0].children.len(), 1);
        assert_eq!(filtered[0].children[0].children[0].name, "LEAF_VIA");
        assert!(filtered[0].children[0].children[0].matched);

        // Empty query returns entire tree unfiltered; unknown query returns empty
        let (all_nodes, zero_matches) = filter_hierarchy_tree(&tree, "   ");
        assert_eq!(zero_matches, 0);
        assert_eq!(all_nodes.len(), 2);
        let (none_nodes, none_matches) = filter_hierarchy_tree(&tree, "nonexistent");
        assert_eq!(none_matches, 0);
        assert!(none_nodes.is_empty());

        // Cycle-safe and missing-ref-safe tree construction
        let cyclic_layout = parse_gds(&stream(&[
            cell("A", &[sref("B", &[]), sref("MISSING_CELL", &[])]),
            cell("B", &[sref("A", &[])]),
        ]))
        .unwrap();
        let cyclic_hier = CellHierarchy::from_layout(&cyclic_layout);
        assert_eq!(cyclic_hier.max_depth("A"), 1);
        let cyclic_tree = cyclic_hier.build_tree(None);
        assert_eq!(cyclic_tree[0].name, "A");
        assert_eq!(cyclic_tree[0].children[0].name, "B");
        assert!(cyclic_tree[0].children[0].children[0].cyclic);
        assert_eq!(cyclic_tree[0].children[1].name, "MISSING_CELL");
        assert!(cyclic_tree[0].children[1].missing);
    }

    #[test]
    fn depth_truncation_and_box_mode_fallback_in_wgpu_scene_and_picking() {
        use crate::spatial::ViewOptions;
        use crate::tessellate::CELL_BOX_LAYER_IDX;

        let layout = parse_gds(&deep_hierarchy_fixture()).unwrap();
        let compiled = CompiledLayout::build(layout);

        // Full depth (All): 1 TOP + 2 MID + 2 LEAF_VIA + 8 PAD = 13 mesh instances, 2 text overlays
        let full = compiled
            .build_view_with_options(
                "TOP",
                ViewOptions {
                    max_depth: None,
                    box_mode: true,
                },
            )
            .unwrap();
        assert_eq!(full.instance_count, 13);
        assert_eq!(full.overlay_count, 2);
        assert_eq!(full.collapsed_box_count, 0);
        assert_eq!(full.bounds, Some([0.0, 0.0, 730.0, 70.0]));

        // Depth 0 without Box mode: only TOP local rect [0..50, 0..50], no subcells or overlays
        let d0_trunc = compiled
            .build_view_with_options(
                "TOP",
                ViewOptions {
                    max_depth: Some(0),
                    box_mode: false,
                },
            )
            .unwrap();
        assert_eq!(d0_trunc.instance_count, 1);
        assert_eq!(d0_trunc.overlay_count, 0);
        assert_eq!(d0_trunc.collapsed_box_count, 0);
        assert_eq!(d0_trunc.bounds, Some([0.0, 0.0, 50.0, 50.0]));

        // Depth 0 WITH Box mode: TOP local rect + 2 collapsed MID bounding boxes covering MID+LEAF_VIA+PAD
        // MID local hierarchical AABB: [0..230, 0..70] (from rect [0..20], LEAF_VIA @40,40 -> [40..70,40..70], PAD 2x2 @200,0 -> [200..230,0..30])
        let d0_box = compiled
            .build_view_with_options(
                "TOP",
                ViewOptions {
                    max_depth: Some(0),
                    box_mode: true,
                },
            )
            .unwrap();
        assert_eq!(d0_box.instance_count, 3); // 1 TOP + 2 instanced MID boxes
        assert_eq!(d0_box.overlay_count, 0);
        assert_eq!(d0_box.collapsed_box_count, 2);
        assert_eq!(d0_box.extra_meshes.len(), 1); // single shared GPU box mesh for MID
        assert!(d0_box.extra_meshes[0]
            .tri_vertices
            .iter()
            .all(|v| v.layer_idx == CELL_BOX_LAYER_IDX));
        assert_eq!(d0_box.bounds, Some([0.0, 0.0, 730.0, 70.0]));

        // Visible collapsed boxes query respects viewport and screen pixel threshold
        let visible_labels =
            d0_box.query_visible_collapsed_boxes([0.0, 0.0, 400.0, 100.0], 1.0, 36.0, 16.0, 64);
        assert_eq!(visible_labels.len(), 1);
        assert_eq!(visible_labels[0].cell_name, "MID");
        assert_eq!(visible_labels[0].world_aabb, [100.0, 0.0, 330.0, 70.0]);

        // Picking on a collapsed box inspects it as cell_box even when all GDS layers are hidden
        let picked_box = d0_box
            .pick_at(&compiled, 200.0, 35.0, 2.0, |_| false)
            .expect("expected collapsed box pick");
        assert!(picked_box.is_cell_box);
        assert_eq!(picked_box.kind_str(), "cell_box");
        assert_eq!(picked_box.cell, "MID");
        assert_eq!(picked_box.bbox, [100.0, 0.0, 330.0, 70.0]);

        // Depth 1 WITH Box mode: TOP(1) + MID(2) + collapsed boxes for 2 LEAF_VIA + 8 PAD = 13 instances, 10 collapsed boxes
        let d1_box = compiled
            .build_view_with_options(
                "TOP",
                ViewOptions {
                    max_depth: Some(1),
                    box_mode: true,
                },
            )
            .unwrap();
        assert_eq!(d1_box.collapsed_box_count, 10);
        assert_eq!(d1_box.overlay_count, 0); // LEAF_VIA text overlays are collapsed
        assert_eq!(d1_box.extra_meshes.len(), 2); // 1 shared box for LEAF_VIA + 1 shared box for PAD

        // Depth 1 without Box mode: TOP(1) + MID(2) = 3 instances
        let d1_trunc = compiled
            .build_view_with_options(
                "TOP",
                ViewOptions {
                    max_depth: Some(1),
                    box_mode: false,
                },
            )
            .unwrap();
        assert_eq!(d1_trunc.instance_count, 3);
        assert_eq!(d1_trunc.collapsed_box_count, 0);
        assert_eq!(d1_trunc.bounds, Some([0.0, 0.0, 520.0, 50.0]));

        // find_cell_instances locates all placements of LEAF_VIA inside TOP for click-to-zoom/highlight
        let insts = compiled.find_cell_instances("TOP", "LEAF_VIA", 64).unwrap();
        assert_eq!(insts.count, 2);
        assert_eq!(insts.boxes.len(), 2);
        assert_eq!(insts.bounds, Some([140.0, 40.0, 570.0, 70.0]));
    }
}
