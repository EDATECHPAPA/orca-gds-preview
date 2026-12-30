use bytemuck::{Pod, Zeroable};
use lyon_tessellation::geom::point;
use lyon_tessellation::path::Path as LyonPath;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin,
    StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
};

use crate::gds::{apply_path_extensions, Cell, Element, ElementKind, Layout};

pub const BOUNDARY_FILL_ALPHA: f32 = 0.35;
pub const SOLID_ALPHA: f32 = 1.0;
pub const OUTLINE_ALPHA: f32 = 2.0;
/// Sentinel `layer_idx` value for collapsed cell bounding-box frames rendered in Box mode.
/// The WGSL shader routes `layer_idx < -0.5` to the dedicated box fill/outline colors in
/// `LayerUniform.flags.y` / `LayerUniform.flags.z`, bypassing GDS layer visibility toggles.
pub const CELL_BOX_LAYER_IDX: f32 = -1.0;

/// Threshold above which a single cell's local elements are spatially bucketed
/// into multiple mesh batches so R-tree culling remains effective on flat layouts.
pub const FLAT_CHUNK_THRESHOLD: usize = 1024;
const TARGET_ELEMENTS_PER_BUCKET: usize = 512;
const MAX_GRID_DIM: usize = 16;

/// GPU vertex format: 16 bytes, all float32 for universal WebGPU + WebGL2 compatibility.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct GpuVertex {
    pub pos: [f32; 2],
    pub layer_idx: f32,
    pub alpha: f32,
}

/// One compiled, cell-local GPU mesh batch (vertices centered around `center` in f64).
#[derive(Debug, Clone)]
pub struct MeshBatch {
    pub center: [f64; 2],
    /// Local AABB `[min_x, min_y, max_x, max_y]` in cell-local coordinates (not shifted by center).
    pub local_aabb: [f64; 4],
    pub tri_vertices: Vec<GpuVertex>,
    pub tri_indices: Vec<u32>,
    pub line_vertices: Vec<GpuVertex>,
    /// True if every element in this batch was an axis-aligned rectangle (fast path).
    pub rect_count: usize,
    /// Number of polygons/paths tessellated via `lyon`.
    pub lyon_count: usize,
}

impl MeshBatch {
    pub fn is_empty(&self) -> bool {
        self.tri_indices.is_empty() && self.line_vertices.is_empty()
    }
}

/// Local text or single-point node overlay item (untransformed, in cell-local coordinates).
#[derive(Debug, Clone)]
pub struct LocalOverlay {
    pub is_text: bool,
    pub layer_idx: u32,
    pub pos: [f64; 2],
    pub text: String,
    pub reflect: bool,
    pub mag: f64,
    pub angle_deg: f64,
    pub absolute_mag: bool,
    pub absolute_angle: bool,
}

/// Absolute-width path (`width < 0`) kept separately so its width stays constant across scales.
#[derive(Debug, Clone)]
pub struct AbsWidthPath {
    pub layer_idx: u32,
    pub points: Vec<[f64; 2]>,
    pub width: f64,
    pub path_type: i16,
    pub begin_ext: i32,
    pub end_ext: i32,
}

/// Cell-local element record retained for fast R-tree-accelerated click-to-inspect picking.
#[derive(Debug, Clone)]
pub struct LocalPickElement {
    pub kind: ElementKind,
    pub layer_idx: u32,
    pub local_aabb: [f64; 4],
    pub points: Vec<[i32; 2]>,
    pub width: i32,
    pub path_type: i16,
    pub begin_ext: i32,
    pub end_ext: i32,
    pub text: String,
}

/// Compiled cell-local assets for one GDSII structure (never flattened across SREF/AREF).
#[derive(Debug, Clone)]
pub struct CompiledCell {
    pub cell_id: usize,
    pub name: String,
    /// Mesh batches for relative-scale geometry (boundary, box, path width>=0, multi-point node).
    pub batches: Vec<MeshBatch>,
    /// Rare negative-width (absolute width) paths that do not scale with instance magnification.
    pub abs_width_paths: Vec<AbsWidthPath>,
    /// Text labels and single-point node markers rendered on the crisp 2D overlay.
    pub overlays: Vec<LocalOverlay>,
    /// Cell-local elements used for exact hit-testing and inspection.
    pub pick_elements: Vec<LocalPickElement>,
    /// Local AABB covering all local elements (excluding child SREF/AREF).
    pub local_aabb: Option<[f64; 4]>,
}

/// Checks if a closed 5-point polygon `[p0, p1, p2, p3, p0]` is an axis-aligned rectangle.
#[inline]
pub fn as_axis_aligned_rect(xy: &[[i32; 2]]) -> Option<[f64; 4]> {
    if xy.len() != 5 || xy[0] != xy[4] {
        return None;
    }
    let p0 = xy[0];
    let p1 = xy[1];
    let p2 = xy[2];
    let p3 = xy[3];
    let case_a = p0[0] == p1[0] && p1[1] == p2[1] && p2[0] == p3[0] && p3[1] == p0[1];
    let case_b = p0[1] == p1[1] && p1[0] == p2[0] && p2[1] == p3[1] && p3[0] == p0[0];
    if !case_a && !case_b {
        return None;
    }
    let min_x = (p0[0].min(p1[0]).min(p2[0]).min(p3[0])) as f64;
    let max_x = (p0[0].max(p1[0]).max(p2[0]).max(p3[0])) as f64;
    let min_y = (p0[1].min(p1[1]).min(p2[1]).min(p3[1])) as f64;
    let max_y = (p0[1].max(p1[1]).max(p2[1]).max(p3[1])) as f64;
    Some([min_x, min_y, max_x, max_y])
}

#[inline]
pub fn element_local_aabb(e: &Element) -> Option<[f64; 4]> {
    if e.xy.is_empty() || matches!(e.kind, ElementKind::Sref | ElementKind::Aref) {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let pad = if e.kind == ElementKind::Path {
        let half_w = (e.width as f64).abs() * 0.5;
        let ext = if e.path_type == 4 {
            (e.begin_ext as f64).abs().max((e.end_ext as f64).abs())
        } else {
            0.0
        };
        half_w + ext
    } else {
        0.0
    };
    for &[ix, iy] in &e.xy {
        let x = ix as f64;
        let y = iy as f64;
        min_x = min_x.min(x - pad);
        min_y = min_y.min(y - pad);
        max_x = max_x.max(x + pad);
        max_y = max_y.max(y + pad);
    }
    if min_x.is_finite() {
        Some([min_x, min_y, max_x, max_y])
    } else {
        None
    }
}

#[inline]
pub fn union_aabb(a: Option<[f64; 4]>, b: [f64; 4]) -> [f64; 4] {
    match a {
        None => b,
        Some(prev) => [
            prev[0].min(b[0]),
            prev[1].min(b[1]),
            prev[2].max(b[2]),
            prev[3].max(b[3]),
        ],
    }
}

fn push_rect_outline(
    lines: &mut Vec<GpuVertex>,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    layer_idx: f32,
) {
    let v0 = GpuVertex {
        pos: [min_x, min_y],
        layer_idx,
        alpha: OUTLINE_ALPHA,
    };
    let v1 = GpuVertex {
        pos: [max_x, min_y],
        layer_idx,
        alpha: OUTLINE_ALPHA,
    };
    let v2 = GpuVertex {
        pos: [max_x, max_y],
        layer_idx,
        alpha: OUTLINE_ALPHA,
    };
    let v3 = GpuVertex {
        pos: [min_x, max_y],
        layer_idx,
        alpha: OUTLINE_ALPHA,
    };
    lines.extend_from_slice(&[v0, v1, v1, v2, v2, v3, v3, v0]);
}

/// Builds a reusable GPU `MeshBatch` representing a collapsed subcell's bounding box
/// in cell-local coordinates (centered around the box midpoint for `f64` floating-origin accuracy).
pub fn build_cell_box_batch(local_aabb: [f64; 4]) -> MeshBatch {
    let center = [
        (local_aabb[0] + local_aabb[2]) * 0.5,
        (local_aabb[1] + local_aabb[3]) * 0.5,
    ];
    let min_x = (local_aabb[0] - center[0]) as f32;
    let min_y = (local_aabb[1] - center[1]) as f32;
    let max_x = (local_aabb[2] - center[0]) as f32;
    let max_y = (local_aabb[3] - center[1]) as f32;

    let mut tri_vertices = Vec::new();
    let mut tri_indices = Vec::new();
    let mut line_vertices = Vec::new();

    if (max_x - min_x).abs() > 0.0 || (max_y - min_y).abs() > 0.0 {
        tri_vertices.extend_from_slice(&[
            GpuVertex {
                pos: [min_x, min_y],
                layer_idx: CELL_BOX_LAYER_IDX,
                alpha: BOUNDARY_FILL_ALPHA,
            },
            GpuVertex {
                pos: [max_x, min_y],
                layer_idx: CELL_BOX_LAYER_IDX,
                alpha: BOUNDARY_FILL_ALPHA,
            },
            GpuVertex {
                pos: [max_x, max_y],
                layer_idx: CELL_BOX_LAYER_IDX,
                alpha: BOUNDARY_FILL_ALPHA,
            },
            GpuVertex {
                pos: [min_x, max_y],
                layer_idx: CELL_BOX_LAYER_IDX,
                alpha: BOUNDARY_FILL_ALPHA,
            },
        ]);
        tri_indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    }

    push_rect_outline(
        &mut line_vertices,
        min_x,
        min_y,
        max_x,
        max_y,
        CELL_BOX_LAYER_IDX,
    );

    MeshBatch {
        center,
        local_aabb,
        tri_vertices,
        tri_indices,
        line_vertices,
        rect_count: 1,
        lyon_count: 0,
    }
}

fn push_polyline(
    lines: &mut Vec<GpuVertex>,
    pts: &[[f64; 2]],
    center: [f64; 2],
    layer_idx: f32,
    closed: bool,
) {
    if pts.len() < 2 {
        return;
    }
    let to_v = |p: [f64; 2]| GpuVertex {
        pos: [(p[0] - center[0]) as f32, (p[1] - center[1]) as f32],
        layer_idx,
        alpha: OUTLINE_ALPHA,
    };
    for pair in pts.windows(2) {
        lines.push(to_v(pair[0]));
        lines.push(to_v(pair[1]));
    }
    if closed && pts[0] != pts[pts.len() - 1] {
        lines.push(to_v(pts[pts.len() - 1]));
        lines.push(to_v(pts[0]));
    }
}

fn tessellate_polygon(
    fill_tess: &mut FillTessellator,
    xy: &[[i32; 2]],
    center: [f64; 2],
    layer_idx: f32,
    tri_vertices: &mut Vec<GpuVertex>,
    tri_indices: &mut Vec<u32>,
    line_vertices: &mut Vec<GpuVertex>,
) {
    let mut builder = LyonPath::builder();
    let ring = if xy.len() >= 2 && xy[0] == xy[xy.len() - 1] {
        &xy[..xy.len() - 1]
    } else {
        xy
    };
    if ring.len() < 3 {
        return;
    }

    let first = point(
        (ring[0][0] as f64 - center[0]) as f32,
        (ring[0][1] as f64 - center[1]) as f32,
    );
    builder.begin(first);
    for &p in &ring[1..] {
        builder.line_to(point(
            (p[0] as f64 - center[0]) as f32,
            (p[1] as f64 - center[1]) as f32,
        ));
    }
    builder.close();
    let path = builder.build();

    let mut geom: VertexBuffers<GpuVertex, u32> = VertexBuffers::new();
    let options = FillOptions::default()
        .with_fill_rule(FillRule::EvenOdd)
        .with_tolerance(0.25);

    let res = fill_tess.tessellate_path(
        &path,
        &options,
        &mut BuffersBuilder::new(&mut geom, |v: FillVertex| GpuVertex {
            pos: [v.position().x, v.position().y],
            layer_idx,
            alpha: BOUNDARY_FILL_ALPHA,
        }),
    );

    if res.is_ok() && !geom.indices.is_empty() {
        let base = tri_vertices.len() as u32;
        tri_vertices.extend_from_slice(&geom.vertices);
        tri_indices.extend(geom.indices.iter().map(|&idx| base + idx));
    }

    // Perimeter outline
    let pts_f64: Vec<[f64; 2]> = xy.iter().map(|&[x, y]| [x as f64, y as f64]).collect();
    push_polyline(line_vertices, &pts_f64, center, layer_idx, true);
}

pub fn tessellate_path_stroke(
    stroke_tess: &mut StrokeTessellator,
    points: &[[f64; 2]],
    width: f64,
    path_type: i16,
    begin_ext: i32,
    end_ext: i32,
    ext_factor: f64,
    center: [f64; 2],
    layer_idx: f32,
    tri_vertices: &mut Vec<GpuVertex>,
    tri_indices: &mut Vec<u32>,
    line_vertices: &mut Vec<GpuVertex>,
) {
    let extended = apply_path_extensions(points, path_type, begin_ext, end_ext, ext_factor);
    if extended.len() < 2 {
        return;
    }

    // Always emit centerline as 1px fallback so thin paths remain visible when zoomed out.
    push_polyline(line_vertices, &extended, center, layer_idx, false);

    let abs_w = width.abs();
    if abs_w <= 0.0 {
        return;
    }

    let mut builder = LyonPath::builder();
    let first = point(
        (extended[0][0] - center[0]) as f32,
        (extended[0][1] - center[1]) as f32,
    );
    builder.begin(first);
    for &p in &extended[1..] {
        builder.line_to(point(
            (p[0] - center[0]) as f32,
            (p[1] - center[1]) as f32,
        ));
    }
    builder.end(false);
    let path = builder.build();

    let cap = match path_type {
        1 => LineCap::Round,
        2 => LineCap::Square,
        _ => LineCap::Butt,
    };
    let tol = ((abs_w as f32) * 0.02).clamp(0.05, 50.0);
    let options = StrokeOptions::default()
        .with_line_width(abs_w as f32)
        .with_start_cap(cap)
        .with_end_cap(cap)
        .with_line_join(LineJoin::Miter)
        .with_tolerance(tol);

    let mut geom: VertexBuffers<GpuVertex, u32> = VertexBuffers::new();
    let res = stroke_tess.tessellate_path(
        &path,
        &options,
        &mut BuffersBuilder::new(&mut geom, |v: StrokeVertex| GpuVertex {
            pos: [v.position().x, v.position().y],
            layer_idx,
            alpha: SOLID_ALPHA,
        }),
    );

    if res.is_ok() && !geom.indices.is_empty() {
        let base = tri_vertices.len() as u32;
        tri_vertices.extend_from_slice(&geom.vertices);
        tri_indices.extend(geom.indices.iter().map(|&idx| base + idx));
    }
}

fn compile_batch(
    elements: &[&Element],
    layout: &Layout,
    fill_tess: &mut FillTessellator,
    stroke_tess: &mut StrokeTessellator,
) -> Option<MeshBatch> {
    let mut batch_aabb: Option<[f64; 4]> = None;
    for &e in elements {
        if let Some(b) = element_local_aabb(e) {
            batch_aabb = Some(union_aabb(batch_aabb, b));
        }
    }
    let local_aabb = batch_aabb?;
    let center = [
        (local_aabb[0] + local_aabb[2]) * 0.5,
        (local_aabb[1] + local_aabb[3]) * 0.5,
    ];

    let mut tri_vertices = Vec::new();
    let mut tri_indices = Vec::new();
    let mut line_vertices = Vec::new();
    let mut rect_count = 0usize;
    let mut lyon_count = 0usize;

    for &e in elements {
        let layer_idx = *layout.layer_index.get(&e.layer_key()).unwrap_or(&0) as f32;
        match e.kind {
            ElementKind::Boundary | ElementKind::Box => {
                if let Some([x0, y0, x1, y1]) = as_axis_aligned_rect(&e.xy) {
                    let min_x = (x0 - center[0]) as f32;
                    let min_y = (y0 - center[1]) as f32;
                    let max_x = (x1 - center[0]) as f32;
                    let max_y = (y1 - center[1]) as f32;
                    let base = tri_vertices.len() as u32;
                    tri_vertices.extend_from_slice(&[
                        GpuVertex {
                            pos: [min_x, min_y],
                            layer_idx,
                            alpha: BOUNDARY_FILL_ALPHA,
                        },
                        GpuVertex {
                            pos: [max_x, min_y],
                            layer_idx,
                            alpha: BOUNDARY_FILL_ALPHA,
                        },
                        GpuVertex {
                            pos: [max_x, max_y],
                            layer_idx,
                            alpha: BOUNDARY_FILL_ALPHA,
                        },
                        GpuVertex {
                            pos: [min_x, max_y],
                            layer_idx,
                            alpha: BOUNDARY_FILL_ALPHA,
                        },
                    ]);
                    tri_indices.extend_from_slice(&[
                        base,
                        base + 1,
                        base + 2,
                        base,
                        base + 2,
                        base + 3,
                    ]);
                    push_rect_outline(&mut line_vertices, min_x, min_y, max_x, max_y, layer_idx);
                    rect_count += 1;
                } else {
                    tessellate_polygon(
                        fill_tess,
                        &e.xy,
                        center,
                        layer_idx,
                        &mut tri_vertices,
                        &mut tri_indices,
                        &mut line_vertices,
                    );
                    lyon_count += 1;
                }
            }
            ElementKind::Path => {
                let pts: Vec<[f64; 2]> =
                    e.xy.iter().map(|&[x, y]| [x as f64, y as f64]).collect();
                tessellate_path_stroke(
                    stroke_tess,
                    &pts,
                    e.width as f64,
                    e.path_type,
                    e.begin_ext,
                    e.end_ext,
                    1.0,
                    center,
                    layer_idx,
                    &mut tri_vertices,
                    &mut tri_indices,
                    &mut line_vertices,
                );
                if e.width > 0 {
                    lyon_count += 1;
                }
            }
            ElementKind::Node => {
                if e.xy.len() >= 2 {
                    let pts: Vec<[f64; 2]> =
                        e.xy.iter().map(|&[x, y]| [x as f64, y as f64]).collect();
                    push_polyline(&mut line_vertices, &pts, center, layer_idx, false);
                }
            }
            _ => {}
        }
    }

    let batch = MeshBatch {
        center,
        local_aabb,
        tri_vertices,
        tri_indices,
        line_vertices,
        rect_count,
        lyon_count,
    };
    if batch.is_empty() {
        None
    } else {
        Some(batch)
    }
}

/// Compiles all cells in a `Layout` into reusable cell-local GPU meshes (no SREF/AREF flattening).
pub fn compile_cells(layout: &Layout) -> Vec<CompiledCell> {
    let mut fill_tess = FillTessellator::new();
    let mut stroke_tess = StrokeTessellator::new();
    layout
        .cells
        .iter()
        .enumerate()
        .map(|(cell_id, cell)| compile_cell(cell_id, cell, layout, &mut fill_tess, &mut stroke_tess))
        .collect()
}

fn compile_cell(
    cell_id: usize,
    cell: &Cell,
    layout: &Layout,
    fill_tess: &mut FillTessellator,
    stroke_tess: &mut StrokeTessellator,
) -> CompiledCell {
    let mut geom_elems: Vec<&Element> = Vec::new();
    let mut abs_width_paths: Vec<AbsWidthPath> = Vec::new();
    let mut overlays: Vec<LocalOverlay> = Vec::new();
    let mut pick_elements: Vec<LocalPickElement> = Vec::new();
    let mut local_aabb: Option<[f64; 4]> = None;

    for e in &cell.elements {
        let layer_idx = *layout.layer_index.get(&e.layer_key()).unwrap_or(&0);
        if let Some(b) = element_local_aabb(e) {
            local_aabb = Some(union_aabb(local_aabb, b));
            pick_elements.push(LocalPickElement {
                kind: e.kind,
                layer_idx,
                local_aabb: b,
                points: e.xy.clone(),
                width: e.width,
                path_type: e.path_type,
                begin_ext: e.begin_ext,
                end_ext: e.end_ext,
                text: e.text.clone(),
            });
        }
        match e.kind {
            ElementKind::Boundary | ElementKind::Box => geom_elems.push(e),
            ElementKind::Path => {
                if e.width < 0 {
                    abs_width_paths.push(AbsWidthPath {
                        layer_idx,
                        points: e.xy.iter().map(|&[x, y]| [x as f64, y as f64]).collect(),
                        width: (e.width as f64).abs(),
                        path_type: e.path_type,
                        begin_ext: e.begin_ext,
                        end_ext: e.end_ext,
                    });
                } else {
                    geom_elems.push(e);
                }
            }
            ElementKind::Node => {
                if e.xy.len() == 1 {
                    overlays.push(LocalOverlay {
                        is_text: false,
                        layer_idx,
                        pos: [e.xy[0][0] as f64, e.xy[0][1] as f64],
                        text: String::new(),
                        reflect: false,
                        mag: 1.0,
                        angle_deg: 0.0,
                        absolute_mag: false,
                        absolute_angle: false,
                    });
                } else if e.xy.len() >= 2 {
                    geom_elems.push(e);
                }
            }
            ElementKind::Text => {
                if let Some(&[x, y]) = e.xy.first() {
                    overlays.push(LocalOverlay {
                        is_text: true,
                        layer_idx,
                        pos: [x as f64, y as f64],
                        text: e.text.clone(),
                        reflect: e.reflect,
                        mag: e.mag,
                        angle_deg: e.angle,
                        absolute_mag: e.absolute_mag,
                        absolute_angle: e.absolute_angle,
                    });
                }
            }
            ElementKind::Sref | ElementKind::Aref => {}
        }
    }

    let mut batches = Vec::new();
    if geom_elems.len() <= FLAT_CHUNK_THRESHOLD {
        if let Some(b) = compile_batch(&geom_elems, layout, fill_tess, stroke_tess) {
            batches.push(b);
        }
    } else if let Some([min_x, min_y, max_x, max_y]) = local_aabb {
        let span_x = (max_x - min_x).max(1.0);
        let span_y = (max_y - min_y).max(1.0);
        let grid = (((geom_elems.len() as f64) / (TARGET_ELEMENTS_PER_BUCKET as f64))
            .sqrt()
            .ceil() as usize)
            .clamp(2, MAX_GRID_DIM);
        let mut buckets: Vec<Vec<&Element>> = vec![Vec::new(); grid * grid];
        for e in geom_elems {
            if let Some([ex0, ey0, ex1, ey1]) = element_local_aabb(e) {
                let cx = (ex0 + ex1) * 0.5;
                let cy = (ey0 + ey1) * 0.5;
                let gx = (((cx - min_x) / span_x) * (grid as f64))
                    .floor()
                    .clamp(0.0, (grid - 1) as f64) as usize;
                let gy = (((cy - min_y) / span_y) * (grid as f64))
                    .floor()
                    .clamp(0.0, (grid - 1) as f64) as usize;
                buckets[gy * grid + gx].push(e);
            }
        }
        for bucket in buckets {
            if !bucket.is_empty() {
                if let Some(b) = compile_batch(&bucket, layout, fill_tess, stroke_tess) {
                    batches.push(b);
                }
            }
        }
    }

    CompiledCell {
        cell_id,
        name: cell.name.clone(),
        batches,
        abs_width_paths,
        overlays,
        pick_elements,
        local_aabb,
    }
}
