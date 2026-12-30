use std::collections::HashMap;

use lyon_tessellation::StrokeTessellator;
use rstar::{RTree, RTreeObject, AABB};

use crate::gds::{
    apply_path_extensions, matrix_decompose, transform_point, ElementKind, Layout, Matrix,
    IDENTITY, MAX_ARRAY_INSTANCES, MAX_DEPTH, MAX_VISITS,
};
use crate::tessellate::{
    build_cell_box_batch, compile_cells, tessellate_path_stroke, union_aabb, CompiledCell,
    LocalPickElement, MeshBatch,
};

/// Options controlling hierarchy display depth and Box/Outline mode for collapsed subcells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewOptions {
    /// Maximum hierarchy depth to expand (`0` = root cell only, `None` = unlimited).
    pub max_depth: Option<usize>,
    /// When `true`, subcells deeper than `max_depth` are rendered as bounding-box frames
    /// instead of being omitted.
    pub box_mode: bool,
}

/// A collapsed subcell bounding box placed in world space when `depth > max_depth` and `box_mode` is enabled.
#[derive(Debug, Clone)]
pub struct CollapsedBoxItem {
    pub cell_name: String,
    pub depth: usize,
    pub world_aabb: [f64; 4],
}

impl RTreeObject for CollapsedBoxItem {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [self.world_aabb[0], self.world_aabb[1]],
            [self.world_aabb[2], self.world_aabb[3]],
        )
    }
}

/// World-space bounding boxes of all placements of a target cell inside a root view.
#[derive(Debug, Clone)]
pub struct CellInstanceBounds {
    pub bounds: Option<[f64; 4]>,
    pub boxes: Vec<[f64; 4]>,
    pub count: usize,
}

/// A GPU-instanced reference to one shared `MeshBatch` placed in world space.
/// `SREF` and `AREF` produce `MeshInstance` records without flattening cell polygons.
#[derive(Debug, Clone)]
pub struct MeshInstance {
    pub mesh_id: u32,
    /// Linear 2x2 part `[m0, m1, m2, m3]` and world-space translation `[tx, ty]` of the
    /// mesh's local `center` (`M * mesh.center + T`).
    pub matrix: Matrix,
    /// World-space AABB `[min_x, min_y, max_x, max_y]` used by the R-tree.
    pub world_aabb: [f64; 4],
}

impl RTreeObject for MeshInstance {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [self.world_aabb[0], self.world_aabb[1]],
            [self.world_aabb[2], self.world_aabb[3]],
        )
    }
}

/// World-space text label or single-point node marker for the 2D canvas overlay.
#[derive(Debug, Clone)]
pub struct OverlayItem {
    pub is_text: bool,
    pub layer_idx: u32,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub angle: f64,
    pub reflect: bool,
    pub text: String,
}

impl RTreeObject for OverlayItem {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_point([self.x, self.y])
    }
}

/// A cell placement in world space used for R-tree-accelerated click-to-inspect picking.
#[derive(Debug, Clone)]
pub struct CellInstance {
    pub cell_id: usize,
    pub matrix: Matrix,
    pub world_aabb: [f64; 4],
}

impl RTreeObject for CellInstance {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [self.world_aabb[0], self.world_aabb[1]],
            [self.world_aabb[2], self.world_aabb[3]],
        )
    }
}

/// Element hit returned by click-to-inspect picking.
#[derive(Debug, Clone, PartialEq)]
pub struct PickResult {
    pub cell: String,
    pub kind: ElementKind,
    pub layer: i16,
    pub datatype: i16,
    pub layer_idx: u32,
    pub bbox: [f64; 4],
    pub width: f64,
    pub height: f64,
    pub path_width: Option<f64>,
    pub text: String,
    pub vertex_count: usize,
    pub is_cell_box: bool,
}

impl PickResult {
    pub fn kind_str(&self) -> &'static str {
        if self.is_cell_box {
            return "cell_box";
        }
        match self.kind {
            ElementKind::Boundary => "boundary",
            ElementKind::Path => "path",
            ElementKind::Box => "box",
            ElementKind::Text => "text",
            ElementKind::Node => "node",
            ElementKind::Sref => "sref",
            ElementKind::Aref => "aref",
        }
    }
}

/// Complete compiled layout assets shared across all cells.
pub struct CompiledLayout {
    pub layout: Layout,
    pub cells: Vec<CompiledCell>,
    /// Flat global mesh table indexed by `mesh_id`.
    /// Each `CompiledCell`'s `batches` occupy a contiguous slice `cell_mesh_ranges[cell_id]`.
    pub meshes: Vec<MeshBatch>,
    pub cell_mesh_ranges: Vec<(u32, u32)>,
}

impl CompiledLayout {
    pub fn build(layout: Layout) -> Self {
        let cells = compile_cells(&layout);
        let mut meshes = Vec::new();
        let mut cell_mesh_ranges = Vec::with_capacity(cells.len());
        for c in &cells {
            let start = meshes.len() as u32;
            meshes.extend(c.batches.iter().cloned());
            let end = meshes.len() as u32;
            cell_mesh_ranges.push((start, end));
        }
        Self {
            layout,
            cells,
            meshes,
            cell_mesh_ranges,
        }
    }

    /// Computes the hierarchical local AABB of every cell (union of local geometry and all
    /// descendant SREF/AREF placements in that cell's local coordinate frame). Cycle-safe.
    pub fn compute_cell_full_aabbs(&self) -> Vec<Option<[f64; 4]>> {
        let n = self.cells.len();
        let mut memo: Vec<Option<Option<[f64; 4]>>> = vec![None; n];
        let mut visiting = vec![false; n];

        fn solve(
            compiled: &CompiledLayout,
            cell_id: usize,
            memo: &mut [Option<Option<[f64; 4]>>],
            visiting: &mut [bool],
        ) -> Option<[f64; 4]> {
            if let Some(cached) = memo[cell_id] {
                return cached;
            }
            if visiting[cell_id] {
                return None;
            }
            visiting[cell_id] = true;

            let mut acc: Option<[f64; 4]> = compiled.cells[cell_id].local_aabb;
            for e in &compiled.layout.cells[cell_id].elements {
                if !matches!(e.kind, ElementKind::Sref | ElementKind::Aref) {
                    continue;
                }
                let Some(&child_id) = compiled.layout.cell_index.get(&e.name) else {
                    continue;
                };
                let Some(child_aabb) = solve(compiled, child_id, memo, visiting) else {
                    continue;
                };
                let rad = e.angle.to_radians();
                let mag = e.mag;
                if !mag.is_finite() || mag <= 0.0 || !rad.is_finite() {
                    continue;
                }
                let c = rad.cos() * mag;
                let s = rad.sin() * mag;
                let f = if e.reflect { -1.0 } else { 1.0 };

                if e.xy.is_empty() {
                    continue;
                }
                let origin = [e.xy[0][0] as f64, e.xy[0][1] as f64];
                if e.kind == ElementKind::Aref && e.xy.len() >= 3 {
                    let cols = e.cols.max(1) as usize;
                    let rows = e.rows.max(1) as usize;
                    let col_vec = [
                        (e.xy[1][0] as f64 - origin[0]) / (cols as f64),
                        (e.xy[1][1] as f64 - origin[1]) / (cols as f64),
                    ];
                    let row_vec = [
                        (e.xy[2][0] as f64 - origin[0]) / (rows as f64),
                        (e.xy[2][1] as f64 - origin[1]) / (rows as f64),
                    ];
                    let col_ends = if cols > 1 { [0, cols - 1] } else { [0, 0] };
                    let row_ends = if rows > 1 { [0, rows - 1] } else { [0, 0] };
                    for &row in &row_ends {
                        for &col in &col_ends {
                            let tx = origin[0]
                                + col_vec[0] * (col as f64)
                                + row_vec[0] * (row as f64);
                            let ty = origin[1]
                                + col_vec[1] * (col as f64)
                                + row_vec[1] * (row as f64);
                            let child_m = [c, s, -s * f, c * f, tx, ty];
                            if let Ok(b) = transform_aabb(&child_m, child_aabb) {
                                acc = Some(union_aabb(acc, b));
                            }
                        }
                    }
                } else {
                    let child_m = [c, s, -s * f, c * f, origin[0], origin[1]];
                    if let Ok(b) = transform_aabb(&child_m, child_aabb) {
                        acc = Some(union_aabb(acc, b));
                    }
                }
            }

            visiting[cell_id] = false;
            memo[cell_id] = Some(acc);
            acc
        }

        for id in 0..n {
            solve(self, id, &mut memo, &mut visiting);
        }
        memo.into_iter().map(|m| m.flatten()).collect()
    }

    /// Compiles the instanced scene graph and spatial R-tree for `root_name` with unlimited depth.
    pub fn build_view(&self, root_name: &str) -> Result<CompiledView, String> {
        self.build_view_with_options(root_name, ViewOptions::default())
    }

    /// Compiles the instanced scene graph and spatial R-tree for `root_name` with optional
    /// maximum display depth and bounding-box fallback mode for collapsed deep subcells.
    pub fn build_view_with_options(
        &self,
        root_name: &str,
        options: ViewOptions,
    ) -> Result<CompiledView, String> {
        let mut instances: Vec<MeshInstance> = Vec::new();
        let mut cell_instances: Vec<CellInstance> = Vec::new();
        let mut overlays: Vec<OverlayItem> = Vec::new();
        let mut collapsed_boxes: Vec<CollapsedBoxItem> = Vec::new();
        let mut extra_meshes: Vec<MeshBatch> = Vec::new();
        let mut abs_mesh_cache: HashMap<(usize, u64), u32> = HashMap::new();
        let mut box_mesh_cache: HashMap<usize, u32> = HashMap::new();
        let mut stroke_tess = StrokeTessellator::new();

        let full_aabbs = if options.max_depth.is_some() && options.box_mode {
            Some(self.compute_cell_full_aabbs())
        } else {
            None
        };

        let mut visits: usize = 0;
        let mut total_bounds: Option<[f64; 4]> = None;
        let mut stack: Vec<usize> = Vec::with_capacity(16);

        let base_mesh_count = self.meshes.len() as u32;

        #[allow(clippy::too_many_arguments)]
        fn walk(
            compiled: &CompiledLayout,
            cell_name: &str,
            m: Matrix,
            options: ViewOptions,
            full_aabbs: Option<&[Option<[f64; 4]>]>,
            stack: &mut Vec<usize>,
            visits: &mut usize,
            instances: &mut Vec<MeshInstance>,
            cell_instances: &mut Vec<CellInstance>,
            overlays: &mut Vec<OverlayItem>,
            collapsed_boxes: &mut Vec<CollapsedBoxItem>,
            extra_meshes: &mut Vec<MeshBatch>,
            abs_mesh_cache: &mut HashMap<(usize, u64), u32>,
            box_mesh_cache: &mut HashMap<usize, u32>,
            stroke_tess: &mut StrokeTessellator,
            base_mesh_count: u32,
            total_bounds: &mut Option<[f64; 4]>,
        ) -> Result<(), String> {
            *visits += 1;
            if *visits > MAX_VISITS {
                return Err("Layout is too large to preview.".to_string());
            }
            if stack.len() >= MAX_DEPTH {
                return Err("Cell hierarchy is too deep to preview.".to_string());
            }
            let Some((cell_id, cell)) = compiled.layout.cell_by_name(cell_name) else {
                return Err(format!("Missing referenced cell: {}", cell_name));
            };
            if stack.contains(&cell_id) {
                return Err(format!("Cyclic cell reference: {}", cell_name));
            }

            let (parent_scale, parent_angle, parent_reflect) = matrix_decompose(&m);
            if !parent_scale.is_finite() || parent_scale <= 0.0 || !parent_angle.is_finite() {
                return Err("Transform overflow: invalid magnification or angle.".to_string());
            }

            let depth = stack.len();
            if let Some(limit) = options.max_depth {
                if depth > limit {
                    if options.box_mode {
                        if let Some(local_aabb) = full_aabbs.and_then(|arr| arr[cell_id]) {
                            let mesh_id = if let Some(&cached) = box_mesh_cache.get(&cell_id) {
                                cached
                            } else {
                                let batch = build_cell_box_batch(local_aabb);
                                let id = base_mesh_count + extra_meshes.len() as u32;
                                extra_meshes.push(batch);
                                box_mesh_cache.insert(cell_id, id);
                                id
                            };
                            let batch = &extra_meshes[(mesh_id - base_mesh_count) as usize];
                            let world_aabb = transform_aabb(&m, batch.local_aabb)?;
                            let center_world =
                                transform_point(&m, batch.center[0], batch.center[1])?;
                            let inst_matrix =
                                [m[0], m[1], m[2], m[3], center_world[0], center_world[1]];
                            *total_bounds = Some(union_aabb(*total_bounds, world_aabb));
                            instances.push(MeshInstance {
                                mesh_id,
                                matrix: inst_matrix,
                                world_aabb,
                            });
                            collapsed_boxes.push(CollapsedBoxItem {
                                cell_name: cell.name.clone(),
                                depth,
                                world_aabb,
                            });
                        }
                    }
                    return Ok(());
                }
            }

            stack.push(cell_id);

            // Emit GPU mesh instances for this cell's compiled batches (NO polygon flattening).
            let (mesh_start, mesh_end) = compiled.cell_mesh_ranges[cell_id];
            for mesh_id in mesh_start..mesh_end {
                let batch = &compiled.meshes[mesh_id as usize];
                let world_aabb = transform_aabb(&m, batch.local_aabb)?;
                let center_world = transform_point(&m, batch.center[0], batch.center[1])?;
                let inst_matrix = [m[0], m[1], m[2], m[3], center_world[0], center_world[1]];
                *total_bounds = Some(union_aabb(*total_bounds, world_aabb));
                instances.push(MeshInstance {
                    mesh_id,
                    matrix: inst_matrix,
                    world_aabb,
                });
            }

            // Emit GPU instances for rare negative-width (absolute width) paths at this scale.
            let compiled_cell = &compiled.cells[cell_id];
            let mut cell_pick_aabb: Option<[f64; 4]> = match compiled_cell.local_aabb {
                Some(b) => Some(transform_aabb(&m, b)?),
                None => None,
            };
            if !compiled_cell.abs_width_paths.is_empty() {
                let scale_key = (cell_id, parent_scale.to_bits());
                let mesh_id = if let Some(&cached) = abs_mesh_cache.get(&scale_key) {
                    cached
                } else {
                    let batch = build_abs_width_batch(
                        &compiled_cell.abs_width_paths,
                        parent_scale,
                        stroke_tess,
                    );
                    let id = base_mesh_count + extra_meshes.len() as u32;
                    extra_meshes.push(batch);
                    abs_mesh_cache.insert(scale_key, id);
                    id
                };
                let batch = &extra_meshes[(mesh_id - base_mesh_count) as usize];
                let world_aabb = transform_aabb(&m, batch.local_aabb)?;
                let center_world = transform_point(&m, batch.center[0], batch.center[1])?;
                let inst_matrix = [m[0], m[1], m[2], m[3], center_world[0], center_world[1]];
                *total_bounds = Some(union_aabb(*total_bounds, world_aabb));
                cell_pick_aabb = Some(union_aabb(cell_pick_aabb, world_aabb));
                instances.push(MeshInstance {
                    mesh_id,
                    matrix: inst_matrix,
                    world_aabb,
                });
            }

            if !compiled_cell.pick_elements.is_empty() {
                if let Some(world_aabb) = cell_pick_aabb {
                    cell_instances.push(CellInstance {
                        cell_id,
                        matrix: m,
                        world_aabb,
                    });
                }
            }

            // Emit text and single-point node overlay items in world space.
            for ov in &compiled_cell.overlays {
                let world_pos = transform_point(&m, ov.pos[0], ov.pos[1])?;
                let (scale, angle, reflect) = if ov.is_text {
                    let t_scale = if ov.absolute_mag {
                        ov.mag
                    } else {
                        parent_scale * ov.mag
                    };
                    let t_angle = if ov.absolute_angle {
                        ov.angle_deg.to_radians()
                    } else {
                        parent_angle
                            + (if parent_reflect { -1.0 } else { 1.0 }) * ov.angle_deg.to_radians()
                    };
                    if !t_scale.is_finite() || t_scale <= 0.0 || !t_angle.is_finite() {
                        return Err(
                            "Transform overflow: invalid magnification or angle.".to_string()
                        );
                    }
                    (t_scale, t_angle, parent_reflect != ov.reflect)
                } else {
                    (parent_scale, parent_angle, parent_reflect)
                };
                *total_bounds = Some(union_aabb(
                    *total_bounds,
                    [world_pos[0], world_pos[1], world_pos[0], world_pos[1]],
                ));
                overlays.push(OverlayItem {
                    is_text: ov.is_text,
                    layer_idx: ov.layer_idx,
                    x: world_pos[0],
                    y: world_pos[1],
                    scale,
                    angle,
                    reflect,
                    text: ov.text.clone(),
                });
            }

            // Recurse into SREF / AREF placements.
            for e in &cell.elements {
                if !matches!(e.kind, ElementKind::Sref | ElementKind::Aref) {
                    continue;
                }
                let angle = if e.absolute_angle {
                    e.angle.to_radians()
                } else {
                    parent_angle + (if parent_reflect { -1.0 } else { 1.0 }) * e.angle.to_radians()
                };
                let magnification = if e.absolute_mag {
                    e.mag
                } else {
                    parent_scale * e.mag
                };
                if !magnification.is_finite() || magnification <= 0.0 || !angle.is_finite() {
                    return Err("Invalid reference magnification.".to_string());
                }
                let c = angle.cos() * magnification;
                let s = angle.sin() * magnification;
                let f = if parent_reflect != e.reflect { -1.0 } else { 1.0 };

                let cols = e.cols as usize;
                let rows = e.rows as usize;
                if cols.saturating_mul(rows) > MAX_ARRAY_INSTANCES {
                    return Err("Array reference is too large to preview.".to_string());
                }

                let origin = [e.xy[0][0] as f64, e.xy[0][1] as f64];
                let col_vec = if e.kind == ElementKind::Aref {
                    [
                        (e.xy[1][0] as f64 - origin[0]) / (cols as f64),
                        (e.xy[1][1] as f64 - origin[1]) / (cols as f64),
                    ]
                } else {
                    [0.0, 0.0]
                };
                let row_vec = if e.kind == ElementKind::Aref {
                    [
                        (e.xy[2][0] as f64 - origin[0]) / (rows as f64),
                        (e.xy[2][1] as f64 - origin[1]) / (rows as f64),
                    ]
                } else {
                    [0.0, 0.0]
                };

                for row in 0..rows {
                    for col in 0..cols {
                        let x = origin[0] + col_vec[0] * (col as f64) + row_vec[0] * (row as f64);
                        let y = origin[1] + col_vec[1] * (col as f64) + row_vec[1] * (row as f64);
                        let [tx, ty] = transform_point(&m, x, y)?;
                        let child_m = [c, s, -s * f, c * f, tx, ty];
                        walk(
                            compiled,
                            &e.name,
                            child_m,
                            options,
                            full_aabbs,
                            stack,
                            visits,
                            instances,
                            cell_instances,
                            overlays,
                            collapsed_boxes,
                            extra_meshes,
                            abs_mesh_cache,
                            box_mesh_cache,
                            stroke_tess,
                            base_mesh_count,
                            total_bounds,
                        )?;
                    }
                }
            }

            stack.pop();
            Ok(())
        }

        walk(
            self,
            root_name,
            IDENTITY,
            options,
            full_aabbs.as_deref(),
            &mut stack,
            &mut visits,
            &mut instances,
            &mut cell_instances,
            &mut overlays,
            &mut collapsed_boxes,
            &mut extra_meshes,
            &mut abs_mesh_cache,
            &mut box_mesh_cache,
            &mut stroke_tess,
            base_mesh_count,
            &mut total_bounds,
        )?;

        let instance_count = instances.len();
        let overlay_count = overlays.len();
        let collapsed_box_count = collapsed_boxes.len();
        let instance_tree = RTree::bulk_load(instances);
        let cell_instance_tree = RTree::bulk_load(cell_instances);
        let overlay_tree = RTree::bulk_load(overlays);
        let collapsed_box_tree = RTree::bulk_load(collapsed_boxes);

        Ok(CompiledView {
            root: root_name.to_string(),
            extra_meshes,
            instance_tree,
            cell_instance_tree,
            overlay_tree,
            collapsed_box_tree,
            instance_count,
            overlay_count,
            collapsed_box_count,
            max_depth: options.max_depth,
            box_mode: options.box_mode,
            bounds: total_bounds,
        })
    }

    /// Finds all world-space bounding boxes of `target_cell` instantiated inside `root_name`.
    pub fn find_cell_instances(
        &self,
        root_name: &str,
        target_cell: &str,
        max_boxes: usize,
    ) -> Result<CellInstanceBounds, String> {
        let full_aabbs = self.compute_cell_full_aabbs();
        let mut stack: Vec<usize> = Vec::with_capacity(16);
        let mut visits: usize = 0;
        let mut bounds: Option<[f64; 4]> = None;
        let mut boxes: Vec<[f64; 4]> = Vec::new();
        let mut count: usize = 0;

        #[allow(clippy::too_many_arguments)]
        fn walk(
            compiled: &CompiledLayout,
            cell_name: &str,
            target_cell: &str,
            m: Matrix,
            full_aabbs: &[Option<[f64; 4]>],
            max_boxes: usize,
            stack: &mut Vec<usize>,
            visits: &mut usize,
            bounds: &mut Option<[f64; 4]>,
            boxes: &mut Vec<[f64; 4]>,
            count: &mut usize,
        ) -> Result<(), String> {
            *visits += 1;
            if *visits > MAX_VISITS || stack.len() >= MAX_DEPTH {
                return Ok(());
            }
            let Some((cell_id, cell)) = compiled.layout.cell_by_name(cell_name) else {
                return Ok(());
            };
            if stack.contains(&cell_id) {
                return Ok(());
            }

            if cell.name == target_cell {
                let world_aabb = match full_aabbs[cell_id] {
                    Some(local_aabb) => transform_aabb(&m, local_aabb)?,
                    None => [m[4], m[5], m[4], m[5]],
                };
                *bounds = Some(union_aabb(*bounds, world_aabb));
                *count += 1;
                if boxes.len() < max_boxes {
                    boxes.push(world_aabb);
                }
                return Ok(());
            }

            let (parent_scale, parent_angle, parent_reflect) = matrix_decompose(&m);
            if !parent_scale.is_finite() || parent_scale <= 0.0 || !parent_angle.is_finite() {
                return Ok(());
            }

            stack.push(cell_id);
            for e in &cell.elements {
                if !matches!(e.kind, ElementKind::Sref | ElementKind::Aref) {
                    continue;
                }
                let angle = if e.absolute_angle {
                    e.angle.to_radians()
                } else {
                    parent_angle + (if parent_reflect { -1.0 } else { 1.0 }) * e.angle.to_radians()
                };
                let magnification = if e.absolute_mag {
                    e.mag
                } else {
                    parent_scale * e.mag
                };
                if !magnification.is_finite() || magnification <= 0.0 || !angle.is_finite() {
                    continue;
                }
                let c = angle.cos() * magnification;
                let s = angle.sin() * magnification;
                let f = if parent_reflect != e.reflect { -1.0 } else { 1.0 };

                let cols = e.cols.max(1) as usize;
                let rows = e.rows.max(1) as usize;
                if cols.saturating_mul(rows) > MAX_ARRAY_INSTANCES || e.xy.is_empty() {
                    continue;
                }

                let origin = [e.xy[0][0] as f64, e.xy[0][1] as f64];
                let col_vec = if e.kind == ElementKind::Aref && e.xy.len() >= 3 {
                    [
                        (e.xy[1][0] as f64 - origin[0]) / (cols as f64),
                        (e.xy[1][1] as f64 - origin[1]) / (cols as f64),
                    ]
                } else {
                    [0.0, 0.0]
                };
                let row_vec = if e.kind == ElementKind::Aref && e.xy.len() >= 3 {
                    [
                        (e.xy[2][0] as f64 - origin[0]) / (rows as f64),
                        (e.xy[2][1] as f64 - origin[1]) / (rows as f64),
                    ]
                } else {
                    [0.0, 0.0]
                };

                for row in 0..rows {
                    for col in 0..cols {
                        let x = origin[0] + col_vec[0] * (col as f64) + row_vec[0] * (row as f64);
                        let y = origin[1] + col_vec[1] * (col as f64) + row_vec[1] * (row as f64);
                        let [tx, ty] = transform_point(&m, x, y)?;
                        let child_m = [c, s, -s * f, c * f, tx, ty];
                        walk(
                            compiled,
                            &e.name,
                            target_cell,
                            child_m,
                            full_aabbs,
                            max_boxes,
                            stack,
                            visits,
                            bounds,
                            boxes,
                            count,
                        )?;
                    }
                }
            }
            stack.pop();
            Ok(())
        }

        walk(
            self,
            root_name,
            target_cell,
            IDENTITY,
            &full_aabbs,
            max_boxes,
            &mut stack,
            &mut visits,
            &mut bounds,
            &mut boxes,
            &mut count,
        )?;

        Ok(CellInstanceBounds {
            bounds,
            boxes,
            count,
        })
    }
}

/// Transform a local AABB `[min_x, min_y, max_x, max_y]` through `m` and return its world AABB.
pub fn transform_aabb(m: &Matrix, local: [f64; 4]) -> Result<[f64; 4], String> {
    let corners = [
        [local[0], local[1]],
        [local[2], local[1]],
        [local[2], local[3]],
        [local[0], local[3]],
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for [cx, cy] in corners {
        let [tx, ty] = transform_point(m, cx, cy)?;
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }
    Ok([min_x, min_y, max_x, max_y])
}

fn build_abs_width_batch(
    paths: &[crate::tessellate::AbsWidthPath],
    instance_scale: f64,
    stroke_tess: &mut StrokeTessellator,
) -> MeshBatch {
    let inv_scale = 1.0 / instance_scale;
    let mut aabb: Option<[f64; 4]> = None;
    for p in paths {
        let local_half_w = p.width * 0.5 * inv_scale;
        let local_ext = if p.path_type == 4 {
            (p.begin_ext as f64).abs().max((p.end_ext as f64).abs())
        } else {
            0.0
        };
        let pad = local_half_w + local_ext;
        for &[x, y] in &p.points {
            aabb = Some(union_aabb(aabb, [x - pad, y - pad, x + pad, y + pad]));
        }
    }
    let local_aabb = aabb.unwrap_or([0.0, 0.0, 0.0, 0.0]);
    let center = [
        (local_aabb[0] + local_aabb[2]) * 0.5,
        (local_aabb[1] + local_aabb[3]) * 0.5,
    ];
    let mut tri_vertices = Vec::new();
    let mut tri_indices = Vec::new();
    let mut line_vertices = Vec::new();
    for p in paths {
        let local_width = p.width * inv_scale;
        tessellate_path_stroke(
            stroke_tess,
            &p.points,
            local_width,
            p.path_type,
            p.begin_ext,
            p.end_ext,
            1.0,
            center,
            p.layer_idx as f32,
            &mut tri_vertices,
            &mut tri_indices,
            &mut line_vertices,
        );
    }
    MeshBatch {
        center,
        local_aabb,
        tri_vertices,
        tri_indices,
        line_vertices,
        rect_count: 0,
        lyon_count: paths.len(),
    }
}

/// Active cell view with bulk-loaded R-trees for instant frustum culling and picking.
pub struct CompiledView {
    pub root: String,
    /// Additional scale-bucketed meshes (negative-width paths and collapsed cell boxes, indexed from `base_mesh_count`).
    pub extra_meshes: Vec<MeshBatch>,
    pub instance_tree: RTree<MeshInstance>,
    pub cell_instance_tree: RTree<CellInstance>,
    pub overlay_tree: RTree<OverlayItem>,
    pub collapsed_box_tree: RTree<CollapsedBoxItem>,
    pub instance_count: usize,
    pub overlay_count: usize,
    pub collapsed_box_count: usize,
    pub max_depth: Option<usize>,
    pub box_mode: bool,
    pub bounds: Option<[f64; 4]>,
}

fn dist_to_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-18 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0);
    let cx = ax + t * dx;
    let cy = ay + t * dy;
    (px - cx).hypot(py - cy)
}

fn point_in_polygon(px: f64, py: f64, pts: &[[i32; 2]]) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let xi = pts[i][0] as f64;
        let yi = pts[i][1] as f64;
        let xj = pts[j][0] as f64;
        let yj = pts[j][1] as f64;
        if (yi > py) != (yj > py) {
            let x_int = (xj - xi) * (py - yi) / (yj - yi) + xi;
            if px < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn element_world_bbox(elem: &LocalPickElement, m: &Matrix, inst_scale: f64) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    if elem.kind == ElementKind::Path {
        let local_pts: Vec<[f64; 2]> = elem
            .points
            .iter()
            .map(|&[x, y]| [x as f64, y as f64])
            .collect();
        let extended = apply_path_extensions(
            &local_pts,
            elem.path_type,
            elem.begin_ext,
            elem.end_ext,
            1.0,
        );
        let world_half_w = if elem.width < 0 {
            (elem.width as f64).abs() * 0.5
        } else {
            (elem.width as f64).abs() * 0.5 * inst_scale
        };
        for [lx, ly] in extended {
            if let Ok([wx, wy]) = transform_point(m, lx, ly) {
                min_x = min_x.min(wx - world_half_w);
                min_y = min_y.min(wy - world_half_w);
                max_x = max_x.max(wx + world_half_w);
                max_y = max_y.max(wy + world_half_w);
            }
        }
    } else {
        for &[lx, ly] in &elem.points {
            if let Ok([wx, wy]) = transform_point(m, lx as f64, ly as f64) {
                min_x = min_x.min(wx);
                min_y = min_y.min(wy);
                max_x = max_x.max(wx);
                max_y = max_y.max(wy);
            }
        }
    }

    if min_x.is_finite() {
        [min_x, min_y, max_x, max_y]
    } else {
        [0.0, 0.0, 0.0, 0.0]
    }
}

impl CompiledView {
    /// Returns all GPU mesh instances whose world AABB intersects `[min_x, min_y, max_x, max_y]`.
    pub fn query_visible_instances(&self, view_aabb: [f64; 4]) -> Vec<&MeshInstance> {
        let env = AABB::from_corners([view_aabb[0], view_aabb[1]], [view_aabb[2], view_aabb[3]]);
        self.instance_tree
            .locate_in_envelope_intersecting(&env)
            .collect()
    }

    /// Returns all text/node overlay items whose position falls within `view_aabb` (with margin).
    pub fn query_visible_overlays(&self, view_aabb: [f64; 4]) -> Vec<&OverlayItem> {
        let env = AABB::from_corners([view_aabb[0], view_aabb[1]], [view_aabb[2], view_aabb[3]]);
        self.overlay_tree
            .locate_in_envelope_intersecting(&env)
            .collect()
    }

    /// Returns collapsed subcell boxes intersecting `view_aabb` whose on-screen dimensions
    /// meet `(min_px_w, min_px_h)` (capped to `max_items` for 60fps label rendering).
    pub fn query_visible_collapsed_boxes(
        &self,
        view_aabb: [f64; 4],
        scale: f64,
        min_px_w: f64,
        min_px_h: f64,
        max_items: usize,
    ) -> Vec<&CollapsedBoxItem> {
        if self.collapsed_box_count == 0 || max_items == 0 {
            return Vec::new();
        }
        let env = AABB::from_corners([view_aabb[0], view_aabb[1]], [view_aabb[2], view_aabb[3]]);
        let mut out = Vec::new();
        for item in self
            .collapsed_box_tree
            .locate_in_envelope_intersecting(&env)
        {
            let w_px = (item.world_aabb[2] - item.world_aabb[0]) * scale;
            let h_px = (item.world_aabb[3] - item.world_aabb[1]) * scale;
            if w_px >= min_px_w && h_px >= min_px_h {
                out.push(item);
                if out.len() >= max_items {
                    break;
                }
            }
        }
        out
    }

    /// Click-to-inspect: finds the best visible element at world coordinates `(wx, wy)` within tolerance `tol`.
    pub fn pick_at<F>(
        &self,
        compiled: &CompiledLayout,
        wx: f64,
        wy: f64,
        tol: f64,
        is_layer_visible: F,
    ) -> Option<PickResult>
    where
        F: Fn(usize) -> bool,
    {
        let t = tol.max(0.0);
        let env = AABB::from_corners([wx - t, wy - t], [wx + t, wy + t]);
        let mut best: Option<(u8, f64, f64, PickResult)> = None;

        for inst in self.cell_instance_tree.locate_in_envelope_intersecting(&env) {
            let m = &inst.matrix;
            let det = m[0] * m[3] - m[1] * m[2];
            if !det.is_finite() || det.abs() < 1e-18 {
                continue;
            }
            let inst_scale = m[0].hypot(m[1]).max(1e-12);
            let local_tol = t / inst_scale;
            let dx = wx - m[4];
            let dy = wy - m[5];
            let lx = (m[3] * dx - m[2] * dy) / det;
            let ly = (-m[1] * dx + m[0] * dy) / det;

            let cell = &compiled.cells[inst.cell_id];
            for elem in &cell.pick_elements {
                if !is_layer_visible(elem.layer_idx as usize) {
                    continue;
                }
                let extra_pad = if elem.kind == ElementKind::Path && elem.width < 0 {
                    (elem.width as f64).abs() * 0.5 / inst_scale
                } else {
                    0.0
                };
                let margin = local_tol * 2.0 + extra_pad;
                if lx < elem.local_aabb[0] - margin
                    || lx > elem.local_aabb[2] + margin
                    || ly < elem.local_aabb[1] - margin
                    || ly > elem.local_aabb[3] + margin
                {
                    continue;
                }

                let hit: Option<(u8, f64)> = match elem.kind {
                    ElementKind::Boundary | ElementKind::Box => {
                        if point_in_polygon(lx, ly, &elem.points) {
                            Some((1, 0.0))
                        } else {
                            let mut min_d = f64::INFINITY;
                            for win in elem.points.windows(2) {
                                let d = dist_to_segment(
                                    lx,
                                    ly,
                                    win[0][0] as f64,
                                    win[0][1] as f64,
                                    win[1][0] as f64,
                                    win[1][1] as f64,
                                );
                                min_d = min_d.min(d);
                            }
                            if min_d <= local_tol {
                                Some((2, min_d * inst_scale))
                            } else {
                                None
                            }
                        }
                    }
                    ElementKind::Path => {
                        let pts: Vec<[f64; 2]> = elem
                            .points
                            .iter()
                            .map(|&[x, y]| [x as f64, y as f64])
                            .collect();
                        let extended = apply_path_extensions(
                            &pts,
                            elem.path_type,
                            elem.begin_ext,
                            elem.end_ext,
                            1.0,
                        );
                        let half_w = if elem.width < 0 {
                            (elem.width as f64).abs() * 0.5 / inst_scale
                        } else {
                            (elem.width as f64).abs() * 0.5
                        };
                        let mut min_d = f64::INFINITY;
                        for win in extended.windows(2) {
                            let d = dist_to_segment(
                                lx, ly, win[0][0], win[0][1], win[1][0], win[1][1],
                            );
                            min_d = min_d.min(d);
                        }
                        if half_w > 0.0 && min_d <= half_w {
                            Some((1, min_d * inst_scale))
                        } else if min_d <= half_w + local_tol {
                            Some((2, (min_d - half_w).max(0.0) * inst_scale))
                        } else {
                            None
                        }
                    }
                    ElementKind::Node => {
                        if elem.points.len() == 1 {
                            let d = (lx - elem.points[0][0] as f64)
                                .hypot(ly - elem.points[0][1] as f64);
                            if d <= local_tol * 1.5 {
                                Some((0, d * inst_scale))
                            } else {
                                None
                            }
                        } else {
                            let mut min_d = f64::INFINITY;
                            for win in elem.points.windows(2) {
                                let d = dist_to_segment(
                                    lx,
                                    ly,
                                    win[0][0] as f64,
                                    win[0][1] as f64,
                                    win[1][0] as f64,
                                    win[1][1] as f64,
                                );
                                min_d = min_d.min(d);
                            }
                            if min_d <= local_tol {
                                Some((1, min_d * inst_scale))
                            } else {
                                None
                            }
                        }
                    }
                    ElementKind::Text => {
                        if let Some(&[tx, ty]) = elem.points.first() {
                            let d = (lx - tx as f64).hypot(ly - ty as f64);
                            if d <= local_tol * 2.0 {
                                Some((0, d * inst_scale))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    }
                    ElementKind::Sref | ElementKind::Aref => None,
                };

                if let Some((tier, dist_world)) = hit {
                    let bbox = element_world_bbox(elem, m, inst_scale);
                    let width = (bbox[2] - bbox[0]).max(0.0);
                    let height = (bbox[3] - bbox[1]).max(0.0);
                    let area = width * height;
                    let is_better = match &best {
                        None => true,
                        Some((b_tier, b_area, b_dist, _)) => {
                            tier < *b_tier
                                || (tier == *b_tier
                                    && (area < *b_area - 1e-9
                                        || ((area - *b_area).abs() <= 1e-9
                                            && dist_world < *b_dist)))
                        }
                    };
                    if is_better {
                        let (layer, datatype) = compiled
                            .layout
                            .layers
                            .get(elem.layer_idx as usize)
                            .copied()
                            .unwrap_or((0, 0));
                        let path_width = if elem.kind == ElementKind::Path {
                            let w = if elem.width < 0 {
                                (elem.width as f64).abs()
                            } else {
                                (elem.width as f64).abs() * inst_scale
                            };
                            Some(w)
                        } else {
                            None
                        };
                        best = Some((
                            tier,
                            area,
                            dist_world,
                            PickResult {
                                cell: cell.name.clone(),
                                kind: elem.kind,
                                layer,
                                datatype,
                                layer_idx: elem.layer_idx,
                                bbox,
                                width,
                                height,
                                path_width,
                                text: elem.text.clone(),
                                vertex_count: elem.points.len(),
                                is_cell_box: false,
                            },
                        ));
                    }
                }
            }
        }

        if best.is_none() && self.collapsed_box_count > 0 {
            for b in self
                .collapsed_box_tree
                .locate_in_envelope_intersecting(&env)
            {
                let [min_x, min_y, max_x, max_y] = b.world_aabb;
                if wx >= min_x - t && wx <= max_x + t && wy >= min_y - t && wy <= max_y + t {
                    let width = (max_x - min_x).max(0.0);
                    let height = (max_y - min_y).max(0.0);
                    let area = width * height;
                    let is_better = match &best {
                        None => true,
                        Some((_, b_area, _, _)) => area < *b_area - 1e-9,
                    };
                    if is_better {
                        best = Some((
                            3,
                            area,
                            0.0,
                            PickResult {
                                cell: b.cell_name.clone(),
                                kind: ElementKind::Sref,
                                layer: 0,
                                datatype: 0,
                                layer_idx: 0,
                                bbox: b.world_aabb,
                                width,
                                height,
                                path_width: None,
                                text: String::new(),
                                vertex_count: 4,
                                is_cell_box: true,
                            },
                        ));
                    }
                }
            }
        }

        best.map(|(_, _, _, res)| res)
    }
}
