use std::collections::HashMap;

use crate::gds::{Cell, Element, ElementKind, Layout};
use crate::spatial::CompiledLayout;
use crate::tessellate::{
    AbsWidthPath, CompiledCell, GpuVertex, LocalOverlay, LocalPickElement, MeshBatch,
};

const MAGIC: &[u8; 4] = b"GDS2";
const FORMAT_VERSION: u32 = 2;

fn encode_pick_kind(kind: ElementKind) -> u8 {
    match kind {
        ElementKind::Boundary => 0,
        ElementKind::Path => 1,
        ElementKind::Text => 2,
        ElementKind::Box => 3,
        ElementKind::Node => 4,
        ElementKind::Sref => 5,
        ElementKind::Aref => 6,
    }
}

fn decode_pick_kind(tag: u8) -> Result<ElementKind, String> {
    match tag {
        0 => Ok(ElementKind::Boundary),
        1 => Ok(ElementKind::Path),
        2 => Ok(ElementKind::Text),
        3 => Ok(ElementKind::Box),
        4 => Ok(ElementKind::Node),
        5 => Ok(ElementKind::Sref),
        6 => Ok(ElementKind::Aref),
        _ => Err("Invalid element kind in compiled scene.".to_string()),
    }
}

struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(4096),
        }
    }
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn bool(&mut self, v: bool) {
        self.u8(if v { 1 } else { 0 });
    }
    fn i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.buf.extend_from_slice(s.as_bytes());
    }
    fn vertices(&mut self, verts: &[GpuVertex]) {
        self.u32(verts.len() as u32);
        for v in verts {
            self.f32(v.pos[0]);
            self.f32(v.pos[1]);
            self.f32(v.layer_idx);
            self.f32(v.alpha);
        }
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.pos + n > self.buf.len() {
            return Err("Unexpected EOF in compiled scene buffer.".to_string());
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }
    fn i16(&mut self) -> Result<i16, String> {
        let b = self.take(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }
    fn i32(&mut self) -> Result<i32, String> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Result<f32, String> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f64(&mut self) -> Result<f64, String> {
        let b = self.take(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    fn str(&mut self) -> Result<String, String> {
        let len = self.u32()? as usize;
        let b = self.take(len)?;
        String::from_utf8(b.to_vec()).map_err(|_| "Invalid UTF-8 in compiled scene.".to_string())
    }
    fn vertices(&mut self) -> Result<Vec<GpuVertex>, String> {
        let len = self.u32()? as usize;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(GpuVertex {
                pos: [self.f32()?, self.f32()?],
                layer_idx: self.f32()?,
                alpha: self.f32()?,
            });
        }
        Ok(out)
    }
}

/// Serializes a `CompiledLayout` (all pre-tessellated cell meshes + hierarchy references)
/// into a flat binary buffer suitable for zero-copy transfer from a Web Worker to the main thread.
pub fn encode_compiled_layout(compiled: &CompiledLayout) -> Vec<u8> {
    let mut w = Writer::new();
    w.buf.extend_from_slice(MAGIC);
    w.u32(FORMAT_VERSION);

    // Top cell and units
    w.str(&compiled.layout.top);
    w.u32(compiled.layout.units.len() as u32);
    for &u in &compiled.layout.units {
        w.f64(u);
    }

    // Layers
    w.u32(compiled.layout.layers.len() as u32);
    for &(l, d) in &compiled.layout.layers {
        w.i16(l);
        w.i16(d);
    }

    // Global meshes
    w.u32(compiled.meshes.len() as u32);
    for m in &compiled.meshes {
        w.f64(m.center[0]);
        w.f64(m.center[1]);
        for &v in &m.local_aabb {
            w.f64(v);
        }
        w.vertices(&m.tri_vertices);
        w.u32(m.tri_indices.len() as u32);
        for &idx in &m.tri_indices {
            w.u32(idx);
        }
        w.vertices(&m.line_vertices);
        w.u32(m.rect_count as u32);
        w.u32(m.lyon_count as u32);
    }

    // Cells (metadata + mesh ranges + abs_width_paths + overlays + SREF/AREF refs only)
    w.u32(compiled.cells.len() as u32);
    for (idx, cc) in compiled.cells.iter().enumerate() {
        w.str(&cc.name);
        let (start, end) = compiled.cell_mesh_ranges[idx];
        w.u32(start);
        w.u32(end);

        match cc.local_aabb {
            Some(aabb) => {
                w.bool(true);
                for v in aabb {
                    w.f64(v);
                }
            }
            None => w.bool(false),
        }

        // Abs-width paths
        w.u32(cc.abs_width_paths.len() as u32);
        for p in &cc.abs_width_paths {
            w.u32(p.layer_idx);
            w.f64(p.width);
            w.i16(p.path_type);
            w.i32(p.begin_ext);
            w.i32(p.end_ext);
            w.u32(p.points.len() as u32);
            for &[x, y] in &p.points {
                w.f64(x);
                w.f64(y);
            }
        }

        // Overlays
        w.u32(cc.overlays.len() as u32);
        for ov in &cc.overlays {
            w.bool(ov.is_text);
            w.u32(ov.layer_idx);
            w.f64(ov.pos[0]);
            w.f64(ov.pos[1]);
            w.str(&ov.text);
            w.bool(ov.reflect);
            w.f64(ov.mag);
            w.f64(ov.angle_deg);
            w.bool(ov.absolute_mag);
            w.bool(ov.absolute_angle);
        }

        // Pick elements (cell-local, not flattened)
        w.u32(cc.pick_elements.len() as u32);
        for pe in &cc.pick_elements {
            w.u8(encode_pick_kind(pe.kind));
            w.u32(pe.layer_idx);
            for v in pe.local_aabb {
                w.f64(v);
            }
            w.i32(pe.width);
            w.i16(pe.path_type);
            w.i32(pe.begin_ext);
            w.i32(pe.end_ext);
            w.str(&pe.text);
            w.u32(pe.points.len() as u32);
            for &[x, y] in &pe.points {
                w.i32(x);
                w.i32(y);
            }
        }

        // Hierarchy references (SREF / AREF) from the parsed cell
        let refs: Vec<&Element> = compiled.layout.cells[idx]
            .elements
            .iter()
            .filter(|e| matches!(e.kind, ElementKind::Sref | ElementKind::Aref))
            .collect();
        w.u32(refs.len() as u32);
        for e in refs {
            w.bool(e.kind == ElementKind::Aref);
            w.str(&e.name);
            w.bool(e.reflect);
            w.f64(e.mag);
            w.f64(e.angle);
            w.i16(e.cols);
            w.i16(e.rows);
            w.bool(e.absolute_mag);
            w.bool(e.absolute_angle);
            w.u32(e.xy.len() as u32);
            for &[x, y] in &e.xy {
                w.i32(x);
                w.i32(y);
            }
        }
    }

    w.buf
}

/// Decodes a packed binary buffer produced by `encode_compiled_layout`.
pub fn decode_compiled_layout(bytes: &[u8]) -> Result<CompiledLayout, String> {
    let mut r = Reader::new(bytes);
    if r.take(4)? != MAGIC {
        return Err("Invalid compiled scene header.".to_string());
    }
    if r.u32()? != FORMAT_VERSION {
        return Err("Unsupported compiled scene version.".to_string());
    }

    let top = r.str()?;
    let units_len = r.u32()? as usize;
    let mut units = Vec::with_capacity(units_len);
    for _ in 0..units_len {
        units.push(r.f64()?);
    }

    let layers_len = r.u32()? as usize;
    let mut layers = Vec::with_capacity(layers_len);
    let mut layer_index = HashMap::with_capacity(layers_len);
    for i in 0..layers_len {
        let key = (r.i16()?, r.i16()?);
        layers.push(key);
        layer_index.insert(key, i as u32);
    }

    let meshes_len = r.u32()? as usize;
    let mut meshes = Vec::with_capacity(meshes_len);
    for _ in 0..meshes_len {
        let center = [r.f64()?, r.f64()?];
        let local_aabb = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
        let tri_vertices = r.vertices()?;
        let tri_idx_len = r.u32()? as usize;
        let mut tri_indices = Vec::with_capacity(tri_idx_len);
        for _ in 0..tri_idx_len {
            tri_indices.push(r.u32()?);
        }
        let line_vertices = r.vertices()?;
        let rect_count = r.u32()? as usize;
        let lyon_count = r.u32()? as usize;
        meshes.push(MeshBatch {
            center,
            local_aabb,
            tri_vertices,
            tri_indices,
            line_vertices,
            rect_count,
            lyon_count,
        });
    }

    let cells_len = r.u32()? as usize;
    let mut compiled_cells = Vec::with_capacity(cells_len);
    let mut raw_cells = Vec::with_capacity(cells_len);
    let mut cell_index = HashMap::with_capacity(cells_len);
    let mut cell_mesh_ranges = Vec::with_capacity(cells_len);

    for cell_id in 0..cells_len {
        let name = r.str()?;
        let start = r.u32()?;
        let end = r.u32()?;
        cell_mesh_ranges.push((start, end));

        let local_aabb = if r.bool()? {
            Some([r.f64()?, r.f64()?, r.f64()?, r.f64()?])
        } else {
            None
        };

        let abs_len = r.u32()? as usize;
        let mut abs_width_paths = Vec::with_capacity(abs_len);
        for _ in 0..abs_len {
            let layer_idx = r.u32()?;
            let width = r.f64()?;
            let path_type = r.i16()?;
            let begin_ext = r.i32()?;
            let end_ext = r.i32()?;
            let pt_len = r.u32()? as usize;
            let mut points = Vec::with_capacity(pt_len);
            for _ in 0..pt_len {
                points.push([r.f64()?, r.f64()?]);
            }
            abs_width_paths.push(AbsWidthPath {
                layer_idx,
                points,
                width,
                path_type,
                begin_ext,
                end_ext,
            });
        }

        let ov_len = r.u32()? as usize;
        let mut overlays = Vec::with_capacity(ov_len);
        for _ in 0..ov_len {
            overlays.push(LocalOverlay {
                is_text: r.bool()?,
                layer_idx: r.u32()?,
                pos: [r.f64()?, r.f64()?],
                text: r.str()?,
                reflect: r.bool()?,
                mag: r.f64()?,
                angle_deg: r.f64()?,
                absolute_mag: r.bool()?,
                absolute_angle: r.bool()?,
            });
        }

        let pick_len = r.u32()? as usize;
        let mut pick_elements = Vec::with_capacity(pick_len);
        for _ in 0..pick_len {
            let kind = decode_pick_kind(r.u8()?)?;
            let layer_idx = r.u32()?;
            let local_aabb = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
            let width = r.i32()?;
            let path_type = r.i16()?;
            let begin_ext = r.i32()?;
            let end_ext = r.i32()?;
            let text = r.str()?;
            let pt_len = r.u32()? as usize;
            let mut points = Vec::with_capacity(pt_len);
            for _ in 0..pt_len {
                points.push([r.i32()?, r.i32()?]);
            }
            pick_elements.push(LocalPickElement {
                kind,
                layer_idx,
                local_aabb,
                points,
                width,
                path_type,
                begin_ext,
                end_ext,
                text,
            });
        }

        let refs_len = r.u32()? as usize;
        let mut elements = Vec::with_capacity(refs_len);
        for _ in 0..refs_len {
            let is_aref = r.bool()?;
            let mut elem = Element::new(if is_aref {
                ElementKind::Aref
            } else {
                ElementKind::Sref
            });
            elem.name = r.str()?;
            elem.reflect = r.bool()?;
            elem.mag = r.f64()?;
            elem.angle = r.f64()?;
            elem.cols = r.i16()?;
            elem.rows = r.i16()?;
            elem.absolute_mag = r.bool()?;
            elem.absolute_angle = r.bool()?;
            let xy_len = r.u32()? as usize;
            elem.xy.reserve(xy_len);
            for _ in 0..xy_len {
                elem.xy.push([r.i32()?, r.i32()?]);
            }
            elements.push(elem);
        }

        cell_index.insert(name.clone(), cell_id);
        raw_cells.push(Cell {
            name: name.clone(),
            elements,
        });
        compiled_cells.push(CompiledCell {
            cell_id,
            name,
            batches: Vec::new(), // stored in top-level `meshes` table
            abs_width_paths,
            overlays,
            pick_elements,
            local_aabb,
        });
    }

    Ok(CompiledLayout {
        layout: Layout {
            cells: raw_cells,
            cell_index,
            layers,
            layer_index,
            top,
            units,
        },
        cells: compiled_cells,
        meshes,
        cell_mesh_ranges,
    })
}
