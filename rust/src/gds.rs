use std::collections::{HashMap, HashSet};

pub const MAX_VISITS: usize = 100_000;
pub const MAX_DEPTH: usize = 128;
pub const MAX_ARRAY_INSTANCES: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementKind {
    Boundary,
    Path,
    Sref,
    Aref,
    Text,
    Box,
    Node,
}

#[derive(Debug, Clone)]
pub struct Element {
    pub kind: ElementKind,
    pub layer: i16,
    pub datatype: i16,
    pub xy: Vec<[i32; 2]>,
    pub width: i32,
    pub name: String,
    pub text: String,
    pub reflect: bool,
    pub mag: f64,
    pub angle: f64,
    pub cols: i16,
    pub rows: i16,
    pub absolute_mag: bool,
    pub absolute_angle: bool,
    pub path_type: i16,
    pub begin_ext: i32,
    pub end_ext: i32,
}

impl Element {
    pub fn new(kind: ElementKind) -> Self {
        Self {
            kind,
            layer: 0,
            datatype: 0,
            xy: Vec::new(),
            width: 0,
            name: String::new(),
            text: String::new(),
            reflect: false,
            mag: 1.0,
            angle: 0.0,
            cols: 1,
            rows: 1,
            absolute_mag: false,
            absolute_angle: false,
            path_type: 0,
            begin_ext: 0,
            end_ext: 0,
        }
    }

    pub fn layer_key(&self) -> (i16, i16) {
        (self.layer, self.datatype)
    }
}

#[derive(Debug, Clone)]
pub struct Cell {
    pub name: String,
    pub elements: Vec<Element>,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub cells: Vec<Cell>,
    pub cell_index: HashMap<String, usize>,
    pub layers: Vec<(i16, i16)>,
    pub layer_index: HashMap<(i16, i16), u32>,
    pub top: String,
    pub units: Vec<f64>,
}

impl Layout {
    pub fn cell_by_name(&self, name: &str) -> Option<(usize, &Cell)> {
        self.cell_index.get(name).map(|&idx| (idx, &self.cells[idx]))
    }

    pub fn layer_strings(&self) -> Vec<String> {
        self.layers
            .iter()
            .map(|(l, d)| format!("{}:{}", l, d))
            .collect()
    }

    pub fn cell_names(&self) -> Vec<String> {
        self.cells.iter().map(|c| c.name.clone()).collect()
    }
}

/// 2D affine matrix `[m0, m1, m2, m3, m4, m5]` mapping `(x, y)` to:
/// `x' = m0 * x + m2 * y + m4`
/// `y' = m1 * x + m3 * y + m5`
pub type Matrix = [f64; 6];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

#[inline]
pub fn transform_point(m: &Matrix, x: f64, y: f64) -> Result<[f64; 2], String> {
    let tx = m[0] * x + m[2] * y + m[4];
    let ty = m[1] * x + m[3] * y + m[5];
    if !tx.is_finite() || !ty.is_finite() {
        return Err("Transform overflow: coordinates are not finite.".to_string());
    }
    Ok([tx, ty])
}

#[inline]
pub fn matrix_decompose(m: &Matrix) -> (f64, f64, bool) {
    let scale = m[0].hypot(m[1]);
    let angle = m[1].atan2(m[0]);
    let reflect = ((m[0] / scale) * (m[3] / scale) - (m[1] / scale) * (m[2] / scale)) < 0.0;
    (scale, angle, reflect)
}

#[inline]
pub fn real8(bytes: &[u8]) -> f64 {
    let first = bytes[0];
    let sign = if (first & 0x80) != 0 { -1.0 } else { 1.0 };
    let exponent = (first & 0x7f) as i32 - 64;
    let mut mantissa = 0.0f64;
    let mut denom = 256.0f64;
    for &b in &bytes[1..8] {
        mantissa += (b as f64) / denom;
        denom *= 256.0;
    }
    sign * mantissa * 16.0f64.powi(exponent)
}

fn expected_dtype(rec_type: u8) -> Option<u8> {
    match rec_type {
        0 | 1 | 5 | 13 | 14 | 19 | 22 | 33 | 42 | 46 => Some(2),
        2 | 6 | 18 | 25 => Some(6),
        3 | 27 | 28 => Some(5),
        4 | 7 | 8 | 9 | 10 | 11 | 12 | 17 | 21 | 45 => Some(0),
        15 | 16 | 48 | 49 => Some(3),
        26 => Some(1),
        _ => None,
    }
}

fn element_kind(rec_type: u8) -> Option<ElementKind> {
    match rec_type {
        8 => Some(ElementKind::Boundary),
        9 => Some(ElementKind::Path),
        10 => Some(ElementKind::Sref),
        11 => Some(ElementKind::Aref),
        12 => Some(ElementKind::Text),
        21 => Some(ElementKind::Node),
        45 => Some(ElementKind::Box),
        _ => None,
    }
}

fn decode_utf8_trimmed(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.trim_end_matches('\0').to_string()
}

#[inline]
fn read_u16_be(bytes: &[u8], pos: usize) -> u16 {
    u16::from_be_bytes([bytes[pos], bytes[pos + 1]])
}

#[inline]
fn read_i16_be(bytes: &[u8], pos: usize) -> i16 {
    i16::from_be_bytes([bytes[pos], bytes[pos + 1]])
}

#[inline]
fn read_i32_be(bytes: &[u8], pos: usize) -> i32 {
    i32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
}

/// Strictly parses and validates a binary GDSII stream, matching `editor/gds.ts`.
pub fn parse_gds(bytes: &[u8]) -> Result<Layout, String> {
    if bytes.is_empty() {
        return Err("The GDS file is empty.".to_string());
    }

    let mut cells: Vec<Cell> = Vec::new();
    let mut cell_index: HashMap<String, usize> = HashMap::new();
    let mut layers_set: HashSet<(i16, i16)> = HashSet::new();
    let mut refs: HashSet<String> = HashSet::new();

    let mut seen_mask: u64 = 0;
    let mut offset: usize = 0;
    let mut current_cell: Option<Vec<Element>> = None;
    let mut current_element: Option<Element> = None;
    let mut current_name = String::new();
    let mut header = false;
    let mut library = false;
    let mut ended = false;
    let mut structure = false;
    let mut units: Vec<f64> = Vec::new();

    while offset < bytes.len() {
        if ended {
            if bytes[offset..].iter().any(|&b| b != 0) {
                return Err("Data after ENDLIB.".to_string());
            }
            break;
        }
        if offset + 4 > bytes.len() {
            return Err("Truncated record header.".to_string());
        }
        let len = read_u16_be(bytes, offset) as usize;
        let rec_type = bytes[offset + 2];
        let dtype = bytes[offset + 3];
        let p = offset + 4;
        if len < 4 || len % 2 != 0 || offset + len > bytes.len() {
            return Err(format!("Invalid record length at byte {}.", offset));
        }
        let n = len - 4;

        if let Some(exp) = expected_dtype(rec_type) {
            if dtype != exp {
                return Err(format!("Invalid data type for record {}.", rec_type));
            }
        }

        let expect = |size: usize| -> Result<(), String> {
            if n != size {
                Err(format!("Invalid record {} length.", rec_type))
            } else {
                Ok(())
            }
        };

        if !header && rec_type != 0 {
            return Err("Missing HEADER record.".to_string());
        }

        if rec_type == 0 {
            expect(2)?;
            if header {
                return Err("Duplicate HEADER.".to_string());
            }
            header = true;
        } else if rec_type == 1 {
            if library || structure {
                return Err("Unexpected BGNLIB.".to_string());
            }
            expect(24)?;
            library = true;
        } else if rec_type == 3 {
            expect(16)?;
            units = vec![real8(&bytes[p..p + 8]), real8(&bytes[p + 8..p + 16])];
        } else if rec_type == 5 {
            if !library || structure {
                return Err("Unexpected BGNSTR.".to_string());
            }
            expect(24)?;
            structure = true;
            current_cell = Some(Vec::new());
            current_name.clear();
        } else if rec_type == 6 {
            if current_cell.is_none() || !current_name.is_empty() {
                return Err("Unexpected STRNAME.".to_string());
            }
            current_name = decode_utf8_trimmed(&bytes[p..p + n]);
            if current_name.is_empty() || cell_index.contains_key(&current_name) {
                return Err("Missing or duplicate cell name.".to_string());
            }
        } else if let Some(kind) = element_kind(rec_type) {
            if current_cell.is_none() || current_element.is_some() {
                return Err("Unexpected element.".to_string());
            }
            expect(0)?;
            current_element = Some(Element::new(kind));
            seen_mask = 0;
        } else if rec_type == 7 {
            if current_cell.is_none() || current_name.is_empty() || current_element.is_some() {
                return Err("Invalid ENDSTR.".to_string());
            }
            let elements = current_cell.take().unwrap();
            let idx = cells.len();
            let name = std::mem::take(&mut current_name);
            cell_index.insert(name.clone(), idx);
            cells.push(Cell { name, elements });
            structure = false;
        } else if rec_type == 4 {
            if !library || structure {
                return Err("Unexpected ENDLIB.".to_string());
            }
            ended = true;
        } else if rec_type == 17 {
            if current_cell.is_none() || current_element.is_none() {
                return Err("Unexpected ENDEL.".to_string());
            }
            expect(0)?;
            let elem = current_element.take().unwrap();
            if elem.xy.is_empty()
                || (matches!(elem.kind, ElementKind::Sref | ElementKind::Aref)
                    && elem.name.is_empty())
            {
                return Err("Incomplete element.".to_string());
            }
            if elem.kind == ElementKind::Aref
                && (elem.xy.len() != 3 || elem.cols < 1 || elem.rows < 1)
            {
                return Err("Invalid array reference.".to_string());
            }
            let count = elem.xy.len();
            let closed = count > 0 && elem.xy[0] == elem.xy[count - 1];
            let seen_colrow = (seen_mask & (1u64 << 19)) != 0;
            let seen_string = (seen_mask & (1u64 << 25)) != 0;

            let invalid_geom = (elem.kind == ElementKind::Boundary && (count < 4 || !closed))
                || (elem.kind == ElementKind::Box && (count != 5 || !closed))
                || (elem.kind == ElementKind::Path && count < 2)
                || (matches!(elem.kind, ElementKind::Sref | ElementKind::Text) && count != 1)
                || (elem.kind == ElementKind::Aref && !seen_colrow)
                || (elem.kind == ElementKind::Text && !seen_string);
            if invalid_geom {
                return Err("Invalid element geometry or missing field.".to_string());
            }

            if matches!(elem.kind, ElementKind::Sref | ElementKind::Aref) {
                refs.insert(elem.name.clone());
            } else {
                layers_set.insert(elem.layer_key());
            }
            current_cell.as_mut().unwrap().push(elem);
        } else if let Some(ref mut elem) = current_element {
            if rec_type < 64 {
                seen_mask |= 1u64 << rec_type;
            }
            match rec_type {
                13 => {
                    expect(2)?;
                    elem.layer = read_i16_be(bytes, p);
                }
                14 | 22 | 42 | 46 => {
                    expect(2)?;
                    elem.datatype = read_i16_be(bytes, p);
                }
                33 => {
                    expect(2)?;
                    elem.path_type = read_i16_be(bytes, p);
                }
                48 => {
                    expect(4)?;
                    elem.begin_ext = read_i32_be(bytes, p);
                }
                49 => {
                    expect(4)?;
                    elem.end_ext = read_i32_be(bytes, p);
                }
                15 => {
                    expect(4)?;
                    elem.width = read_i32_be(bytes, p);
                }
                16 => {
                    if n == 0 || n % 8 != 0 {
                        return Err("Invalid XY record.".to_string());
                    }
                    let count = n / 8;
                    elem.xy.reserve(count);
                    let mut i = 0;
                    while i < n {
                        elem.xy
                            .push([read_i32_be(bytes, p + i), read_i32_be(bytes, p + i + 4)]);
                        i += 8;
                    }
                }
                18 => {
                    elem.name = decode_utf8_trimmed(&bytes[p..p + n]);
                }
                19 => {
                    expect(4)?;
                    elem.cols = read_i16_be(bytes, p);
                    elem.rows = read_i16_be(bytes, p + 2);
                }
                25 => {
                    elem.text = decode_utf8_trimmed(&bytes[p..p + n]);
                }
                26 => {
                    expect(2)?;
                    let flags = read_u16_be(bytes, p);
                    elem.reflect = (flags & 0x8000) != 0;
                    elem.absolute_mag = (flags & 4) != 0;
                    elem.absolute_angle = (flags & 2) != 0;
                }
                27 => {
                    expect(8)?;
                    elem.mag = real8(&bytes[p..p + 8]);
                }
                28 => {
                    expect(8)?;
                    elem.angle = real8(&bytes[p..p + 8]);
                }
                _ => {}
            }
        }

        offset += len;
    }

    if !ended || cells.is_empty() {
        return Err("Incomplete GDS library or no cells.".to_string());
    }

    let top = cells
        .iter()
        .find(|c| !refs.contains(&c.name))
        .unwrap_or(&cells[0])
        .name
        .clone();

    let mut layers: Vec<(i16, i16)> = layers_set.into_iter().collect();
    layers.sort_unstable();
    let layer_index: HashMap<(i16, i16), u32> = layers
        .iter()
        .enumerate()
        .map(|(i, &k)| (k, i as u32))
        .collect();

    Ok(Layout {
        cells,
        cell_index,
        layers,
        layer_index,
        top,
        units,
    })
}

/// Extends the endpoints of a PATHTYPE=4 path by `begin_ext` and `end_ext`.
pub fn apply_path_extensions(
    points: &[[f64; 2]],
    path_type: i16,
    begin_ext: i32,
    end_ext: i32,
    factor: f64,
) -> Vec<[f64; 2]> {
    let mut result = points.to_vec();
    if path_type != 4 || points.len() < 2 {
        return result;
    }
    let ends = [
        (0usize, 1usize, begin_ext as f64),
        (points.len() - 1, points.len() - 2, end_ext as f64),
    ];
    for (idx, neighbor, dist) in ends {
        let a = points[idx];
        let b = points[neighbor];
        let dx = a[0] - b[0];
        let dy = a[1] - b[1];
        let len = dx.hypot(dy);
        if len > 0.0 {
            result[idx][0] += dx * dist * factor / len;
            result[idx][1] += dy * dist * factor / len;
        }
    }
    result
}
