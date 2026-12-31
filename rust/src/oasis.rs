use std::collections::{HashMap, HashSet};

use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};

use crate::gds::{Cell, Element, ElementKind, Layout, MAX_ARRAY_INSTANCES};

pub const OASIS_MAGIC_PREFIX: &[u8] = b"%SEMI-OASIS";
pub const OASIS_MAGIC: &[u8] = b"%SEMI-OASIS\r\n";

const MAX_CBLOCK_UNCOMPRESSED: usize = 256 * 1024 * 1024;
const MAX_TOTAL_DECOMPRESSED: usize = 512 * 1024 * 1024;
const MAX_POINTS_PER_LIST: usize = 10_000_000;
const CIRCLE_SEGMENTS: usize = 32;

/// Returns `true` if the byte slice begins with the `%SEMI-OASIS` magic header.
#[inline]
pub fn is_oasis_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(OASIS_MAGIC_PREFIX)
}

/// Returns `true` if the filename or file type suffix indicates an OASIS (`.oas`) file.
#[inline]
pub fn is_oasis_filename(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "oas" || lower == "oasis" || lower.ends_with(".oas") || lower.ends_with(".oasis")
}

struct OasisReader<'a> {
    raw: &'a [u8],
    pos: usize,
    cblock: Option<(Vec<u8>, usize)>,
    total_decompressed: usize,
}

impl<'a> OasisReader<'a> {
    fn new(raw: &'a [u8]) -> Self {
        Self {
            raw,
            pos: 0,
            cblock: None,
            total_decompressed: 0,
        }
    }

    #[inline]
    fn in_cblock(&self) -> bool {
        self.cblock.is_some()
    }

    #[inline]
    fn is_eof(&self) -> bool {
        self.cblock.is_none() && self.pos >= self.raw.len()
    }

    #[inline]
    fn read_u8(&mut self) -> Result<u8, String> {
        if let Some((buf, cpos)) = self.cblock.as_mut() {
            if *cpos < buf.len() {
                let b = buf[*cpos];
                *cpos += 1;
                if *cpos >= buf.len() {
                    self.cblock = None;
                }
                return Ok(b);
            }
            self.cblock = None;
        }
        if self.pos >= self.raw.len() {
            return Err("Unexpected end of OASIS stream.".to_string());
        }
        let b = self.raw[self.pos];
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    fn peek_u8(&self) -> Result<u8, String> {
        if let Some((buf, cpos)) = &self.cblock {
            if *cpos < buf.len() {
                return Ok(buf[*cpos]);
            }
        }
        if self.pos >= self.raw.len() {
            return Err("Unexpected end of OASIS stream.".to_string());
        }
        Ok(self.raw[self.pos])
    }

    fn read_exact_vec(&mut self, len: usize) -> Result<Vec<u8>, String> {
        if len == 0 {
            return Ok(Vec::new());
        }
        if let Some((buf, cpos)) = self.cblock.as_mut() {
            let end = cpos
                .checked_add(len)
                .ok_or_else(|| "OASIS CBLOCK read length overflow.".to_string())?;
            if end > buf.len() {
                return Err("Truncated OASIS CBLOCK data.".to_string());
            }
            let out = buf[*cpos..end].to_vec();
            *cpos = end;
            if *cpos >= buf.len() {
                self.cblock = None;
            }
            return Ok(out);
        }
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| "OASIS stream read length overflow.".to_string())?;
        if end > self.raw.len() {
            return Err("Unexpected end of OASIS stream.".to_string());
        }
        let out = self.raw[self.pos..end].to_vec();
        self.pos = end;
        Ok(out)
    }

    fn skip_exact(&mut self, len: usize) -> Result<(), String> {
        if len == 0 {
            return Ok(());
        }
        if let Some((buf, cpos)) = self.cblock.as_mut() {
            let end = cpos
                .checked_add(len)
                .ok_or_else(|| "OASIS CBLOCK skip length overflow.".to_string())?;
            if end > buf.len() {
                return Err("Truncated OASIS CBLOCK data.".to_string());
            }
            *cpos = end;
            if *cpos >= buf.len() {
                self.cblock = None;
            }
            return Ok(());
        }
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| "OASIS stream skip length overflow.".to_string())?;
        if end > self.raw.len() {
            return Err("Unexpected end of OASIS stream.".to_string());
        }
        self.pos = end;
        Ok(())
    }

    fn read_fixed<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let v = self.read_exact_vec(N)?;
        let mut arr = [0u8; N];
        arr.copy_from_slice(&v);
        Ok(arr)
    }

    fn read_uint(&mut self) -> Result<u64, String> {
        let mut byte = self.read_u8()?;
        let mut result = (byte & 0x7f) as u64;
        let mut shift: u32 = 7;
        while (byte & 0x80) != 0 {
            byte = self.read_u8()?;
            if shift >= 64 || (shift == 63 && byte > 1) {
                return Err("OASIS unsigned integer overflow.".to_string());
            }
            result |= ((byte & 0x7f) as u64) << shift;
            shift += 7;
        }
        Ok(result)
    }

    fn read_int_internal(&mut self, skip_bits: u32) -> Result<(u8, u64), String> {
        let mut byte = self.read_u8()?;
        let mask = (1u8 << skip_bits) - 1;
        let bits = byte & mask;
        let mut result = ((byte & 0x7f) >> skip_bits) as u64;
        let mut shift: u32 = 7 - skip_bits;
        while (byte & 0x80) != 0 {
            byte = self.read_u8()?;
            let part = (byte & 0x7f) as u64;
            if shift >= 64 || (shift > 56 && (part >> (63 - shift)) > 0) {
                return Err("OASIS signed integer overflow.".to_string());
            }
            result |= part << shift;
            shift += 7;
        }
        Ok((bits, result))
    }

    fn read_int(&mut self) -> Result<i64, String> {
        let (sign_bit, mag) = self.read_int_internal(1)?;
        if sign_bit != 0 {
            if mag == (i64::MAX as u64) + 1 {
                Ok(i64::MIN)
            } else if mag <= i64::MAX as u64 {
                Ok(-(mag as i64))
            } else {
                Err("OASIS signed integer overflow.".to_string())
            }
        } else if mag <= i64::MAX as u64 {
            Ok(mag as i64)
        } else {
            Err("OASIS signed integer overflow.".to_string())
        }
    }

    fn read_2delta(&mut self) -> Result<[i64; 2], String> {
        let (dir, mag) = self.read_int_internal(2)?;
        let v = i64::try_from(mag).map_err(|_| "OASIS 2-delta overflow.".to_string())?;
        Ok(match dir {
            0 => [v, 0],
            1 => [0, v],
            2 => [-v, 0],
            3 => [0, -v],
            _ => unreachable!(),
        })
    }

    fn read_3delta(&mut self) -> Result<[i64; 2], String> {
        let (dir, mag) = self.read_int_internal(3)?;
        let v = i64::try_from(mag).map_err(|_| "OASIS 3-delta overflow.".to_string())?;
        Ok(match dir {
            0 => [v, 0],
            1 => [0, v],
            2 => [-v, 0],
            3 => [0, -v],
            4 => [v, v],
            5 => [-v, v],
            6 => [-v, -v],
            7 => [v, -v],
            _ => unreachable!(),
        })
    }

    fn read_gdelta(&mut self) -> Result<[i64; 2], String> {
        let first = self.peek_u8()?;
        if (first & 0x01) == 0 {
            let (bits, mag) = self.read_int_internal(4)?;
            let v = i64::try_from(mag).map_err(|_| "OASIS g-delta overflow.".to_string())?;
            Ok(match bits >> 1 {
                0 => [v, 0],
                1 => [0, v],
                2 => [-v, 0],
                3 => [0, -v],
                4 => [v, v],
                5 => [-v, v],
                6 => [-v, -v],
                7 => [v, -v],
                _ => unreachable!(),
            })
        } else {
            let (xbits, xmag) = self.read_int_internal(2)?;
            let xval = i64::try_from(xmag).map_err(|_| "OASIS g-delta X overflow.".to_string())?;
            let x = if (xbits & 0x02) != 0 { -xval } else { xval };
            let y = self.read_int()?;
            Ok([x, y])
        }
    }

    fn read_real_by_type(&mut self, dtype: u8) -> Result<f64, String> {
        match dtype {
            0 => Ok(self.read_uint()? as f64),
            1 => Ok(-(self.read_uint()? as f64)),
            2 => {
                let d = self.read_uint()?;
                if d == 0 {
                    return Err("Division by zero in OASIS reciprocal real.".to_string());
                }
                Ok(1.0 / (d as f64))
            }
            3 => {
                let d = self.read_uint()?;
                if d == 0 {
                    return Err("Division by zero in OASIS reciprocal real.".to_string());
                }
                Ok(-1.0 / (d as f64))
            }
            4 => {
                let num = self.read_uint()?;
                let den = self.read_uint()?;
                if den == 0 {
                    return Err("Division by zero in OASIS ratio real.".to_string());
                }
                Ok((num as f64) / (den as f64))
            }
            5 => {
                let num = self.read_uint()?;
                let den = self.read_uint()?;
                if den == 0 {
                    return Err("Division by zero in OASIS ratio real.".to_string());
                }
                Ok(-(num as f64) / (den as f64))
            }
            6 => {
                let b = self.read_fixed::<4>()?;
                Ok(f32::from_le_bytes(b) as f64)
            }
            7 => {
                let b = self.read_fixed::<8>()?;
                Ok(f64::from_le_bytes(b))
            }
            _ => Err(format!("Unsupported OASIS real type {}.", dtype)),
        }
    }

    fn read_real(&mut self) -> Result<f64, String> {
        let dtype = self.read_u8()?;
        self.read_real_by_type(dtype)
    }

    fn read_string(&mut self) -> Result<String, String> {
        let len = usize::try_from(self.read_uint()?)
            .map_err(|_| "OASIS string length overflow.".to_string())?;
        let bytes = self.read_exact_vec(len)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn skip_string(&mut self) -> Result<(), String> {
        let len = usize::try_from(self.read_uint()?)
            .map_err(|_| "OASIS string length overflow.".to_string())?;
        self.skip_exact(len)
    }

    fn skip_interval(&mut self) -> Result<(), String> {
        match self.read_u8()? {
            0 => Ok(()),
            1 | 2 | 3 => {
                let _ = self.read_uint()?;
                Ok(())
            }
            4 => {
                let _ = self.read_uint()?;
                let _ = self.read_uint()?;
                Ok(())
            }
            t => Err(format!("Invalid OASIS interval type {}.", t)),
        }
    }

    fn read_point_list(&mut self, closed: bool) -> Result<Vec<[i64; 2]>, String> {
        let ptype = self.read_u8()?;
        let count = usize::try_from(self.read_uint()?)
            .map_err(|_| "OASIS point-list count overflow.".to_string())?;
        if count > MAX_POINTS_PER_LIST {
            return Err("OASIS point-list exceeds maximum vertex limit.".to_string());
        }
        let mut pts = Vec::with_capacity(count + if closed { 2 } else { 1 });
        pts.push([0i64, 0i64]);
        let mut cur = [0i64, 0i64];

        match ptype {
            0 | 1 => {
                let mut horizontal = ptype == 0;
                for _ in 0..count {
                    let d = self.read_int()?;
                    if horizontal {
                        cur[0] = cur[0]
                            .checked_add(d)
                            .ok_or_else(|| "OASIS point coordinate overflow.".to_string())?;
                    } else {
                        cur[1] = cur[1]
                            .checked_add(d)
                            .ok_or_else(|| "OASIS point coordinate overflow.".to_string())?;
                    }
                    pts.push(cur);
                    horizontal = !horizontal;
                }
                if closed {
                    let closing_corner = if horizontal { [0, cur[1]] } else { [cur[0], 0] };
                    pts.push(closing_corner);
                }
            }
            2 => {
                for _ in 0..count {
                    let d = self.read_2delta()?;
                    cur = add_pt(cur, d)?;
                    pts.push(cur);
                }
            }
            3 => {
                for _ in 0..count {
                    let d = self.read_3delta()?;
                    cur = add_pt(cur, d)?;
                    pts.push(cur);
                }
            }
            4 => {
                for _ in 0..count {
                    let d = self.read_gdelta()?;
                    cur = add_pt(cur, d)?;
                    pts.push(cur);
                }
            }
            5 => {
                let mut delta = [0i64, 0i64];
                for _ in 0..count {
                    let d = self.read_gdelta()?;
                    delta = add_pt(delta, d)?;
                    cur = add_pt(cur, delta)?;
                    pts.push(cur);
                }
            }
            _ => return Err(format!("Unsupported OASIS point-list type {}.", ptype)),
        }

        Ok(pts)
    }

    fn read_repetition(&mut self, modal: &mut Option<Repetition>) -> Result<Repetition, String> {
        let rtype = self.read_u8()?;
        if rtype == 0 {
            return modal
                .clone()
                .ok_or_else(|| "OASIS repetition type 0 used before any repetition was defined.".to_string());
        }
        let rep = match rtype {
            1 => {
                let cols = 2u64
                    .checked_add(self.read_uint()?)
                    .ok_or_else(|| "OASIS repetition count overflow.".to_string())?;
                let rows = 2u64
                    .checked_add(self.read_uint()?)
                    .ok_or_else(|| "OASIS repetition count overflow.".to_string())?;
                let dx = i64::try_from(self.read_uint()?)
                    .map_err(|_| "OASIS repetition spacing overflow.".to_string())?;
                let dy = i64::try_from(self.read_uint()?)
                    .map_err(|_| "OASIS repetition spacing overflow.".to_string())?;
                Repetition::RectGrid { cols, rows, dx, dy }
            }
            2 => {
                let cols = 2u64
                    .checked_add(self.read_uint()?)
                    .ok_or_else(|| "OASIS repetition count overflow.".to_string())?;
                let dx = i64::try_from(self.read_uint()?)
                    .map_err(|_| "OASIS repetition spacing overflow.".to_string())?;
                Repetition::RectGrid {
                    cols,
                    rows: 1,
                    dx,
                    dy: 0,
                }
            }
            3 => {
                let rows = 2u64
                    .checked_add(self.read_uint()?)
                    .ok_or_else(|| "OASIS repetition count overflow.".to_string())?;
                let dy = i64::try_from(self.read_uint()?)
                    .map_err(|_| "OASIS repetition spacing overflow.".to_string())?;
                Repetition::RectGrid {
                    cols: 1,
                    rows,
                    dx: 0,
                    dy,
                }
            }
            4 | 5 => {
                let count = usize::try_from(
                    1u64.checked_add(self.read_uint()?)
                        .ok_or_else(|| "OASIS repetition count overflow.".to_string())?,
                )
                .map_err(|_| "OASIS repetition count overflow.".to_string())?;
                if count + 1 > MAX_ARRAY_INSTANCES {
                    return Err("OASIS repetition is too large to preview.".to_string());
                }
                let grid = if rtype == 5 {
                    i64::try_from(self.read_uint()?)
                        .map_err(|_| "OASIS repetition grid overflow.".to_string())?
                } else {
                    1
                };
                let mut offsets = Vec::with_capacity(count + 1);
                offsets.push([0, 0]);
                let mut x = 0i64;
                for _ in 0..count {
                    let step = i64::try_from(self.read_uint()?)
                        .map_err(|_| "OASIS repetition offset overflow.".to_string())?;
                    let delta = step
                        .checked_mul(grid)
                        .ok_or_else(|| "OASIS repetition offset overflow.".to_string())?;
                    x = x
                        .checked_add(delta)
                        .ok_or_else(|| "OASIS repetition offset overflow.".to_string())?;
                    offsets.push([x, 0]);
                }
                Repetition::Explicit(offsets)
            }
            6 | 7 => {
                let count = usize::try_from(
                    1u64.checked_add(self.read_uint()?)
                        .ok_or_else(|| "OASIS repetition count overflow.".to_string())?,
                )
                .map_err(|_| "OASIS repetition count overflow.".to_string())?;
                if count + 1 > MAX_ARRAY_INSTANCES {
                    return Err("OASIS repetition is too large to preview.".to_string());
                }
                let grid = if rtype == 7 {
                    i64::try_from(self.read_uint()?)
                        .map_err(|_| "OASIS repetition grid overflow.".to_string())?
                } else {
                    1
                };
                let mut offsets = Vec::with_capacity(count + 1);
                offsets.push([0, 0]);
                let mut y = 0i64;
                for _ in 0..count {
                    let step = i64::try_from(self.read_uint()?)
                        .map_err(|_| "OASIS repetition offset overflow.".to_string())?;
                    let delta = step
                        .checked_mul(grid)
                        .ok_or_else(|| "OASIS repetition offset overflow.".to_string())?;
                    y = y
                        .checked_add(delta)
                        .ok_or_else(|| "OASIS repetition offset overflow.".to_string())?;
                    offsets.push([0, y]);
                }
                Repetition::Explicit(offsets)
            }
            8 => {
                let cols = 2u64
                    .checked_add(self.read_uint()?)
                    .ok_or_else(|| "OASIS repetition count overflow.".to_string())?;
                let rows = 2u64
                    .checked_add(self.read_uint()?)
                    .ok_or_else(|| "OASIS repetition count overflow.".to_string())?;
                let v1 = self.read_gdelta()?;
                let v2 = self.read_gdelta()?;
                Repetition::Regular { cols, rows, v1, v2 }
            }
            9 => {
                let cols = 2u64
                    .checked_add(self.read_uint()?)
                    .ok_or_else(|| "OASIS repetition count overflow.".to_string())?;
                let v1 = self.read_gdelta()?;
                Repetition::Regular {
                    cols,
                    rows: 1,
                    v1,
                    v2: [0, 0],
                }
            }
            10 | 11 => {
                let count = usize::try_from(
                    1u64.checked_add(self.read_uint()?)
                        .ok_or_else(|| "OASIS repetition count overflow.".to_string())?,
                )
                .map_err(|_| "OASIS repetition count overflow.".to_string())?;
                if count + 1 > MAX_ARRAY_INSTANCES {
                    return Err("OASIS repetition is too large to preview.".to_string());
                }
                let grid = if rtype == 11 {
                    i64::try_from(self.read_uint()?)
                        .map_err(|_| "OASIS repetition grid overflow.".to_string())?
                } else {
                    1
                };
                let mut offsets = Vec::with_capacity(count + 1);
                offsets.push([0, 0]);
                let mut cur = [0i64, 0i64];
                for _ in 0..count {
                    let d = self.read_gdelta()?;
                    let scaled = [
                        d[0].checked_mul(grid)
                            .ok_or_else(|| "OASIS repetition offset overflow.".to_string())?,
                        d[1].checked_mul(grid)
                            .ok_or_else(|| "OASIS repetition offset overflow.".to_string())?,
                    ];
                    cur = add_pt(cur, scaled)?;
                    offsets.push(cur);
                }
                Repetition::Explicit(offsets)
            }
            _ => return Err(format!("Unsupported OASIS repetition type {}.", rtype)),
        };
        *modal = Some(rep.clone());
        Ok(rep)
    }

    fn read_cblock(&mut self) -> Result<(), String> {
        if self.in_cblock() {
            return Err("Nested OASIS CBLOCK is not allowed.".to_string());
        }
        let comp_type = self.read_uint()?;
        if comp_type != 0 {
            return Err(format!(
                "Unsupported OASIS CBLOCK compression type {}.",
                comp_type
            ));
        }
        let uncomp_len = usize::try_from(self.read_uint()?)
            .map_err(|_| "OASIS CBLOCK uncompressed length overflow.".to_string())?;
        let comp_len = usize::try_from(self.read_uint()?)
            .map_err(|_| "OASIS CBLOCK compressed length overflow.".to_string())?;
        if uncomp_len > MAX_CBLOCK_UNCOMPRESSED {
            return Err("OASIS CBLOCK exceeds maximum uncompressed size limit.".to_string());
        }
        self.total_decompressed = self
            .total_decompressed
            .checked_add(uncomp_len)
            .ok_or_else(|| "OASIS total decompressed size overflow.".to_string())?;
        if self.total_decompressed > MAX_TOTAL_DECOMPRESSED {
            return Err("OASIS total decompressed size exceeds limit.".to_string());
        }
        let comp_bytes = self.read_exact_vec(comp_len)?;
        if uncomp_len == 0 && comp_bytes.is_empty() {
            return Ok(());
        }

        // SEMI P39 specifies raw RFC 1951 DEFLATE for comp-type 0; allow zlib-wrapped fallback
        // only if raw deflate fails and bytes start with a valid zlib DEFLATE CMF byte.
        let decompressed = match decompress_to_vec_with_limit(&comp_bytes, uncomp_len) {
            Ok(data) => data,
            Err(raw_err) => {
                if comp_bytes.len() >= 2 && (comp_bytes[0] & 0x0f) == 8 {
                    decompress_to_vec_zlib_with_limit(&comp_bytes, uncomp_len).map_err(|_| {
                        format!("Failed to decompress OASIS CBLOCK: {:?}.", raw_err.status)
                    })?
                } else {
                    return Err(format!(
                        "Failed to decompress OASIS CBLOCK: {:?}.",
                        raw_err.status
                    ));
                }
            }
        };
        if decompressed.len() != uncomp_len {
            return Err(format!(
                "OASIS CBLOCK decompressed size mismatch: expected {}, got {}.",
                uncomp_len,
                decompressed.len()
            ));
        }
        if !decompressed.is_empty() {
            self.cblock = Some((decompressed, 0));
        }
        Ok(())
    }

    fn skip_property(&mut self) -> Result<(), String> {
        let info = self.read_u8()?;
        if (info & 0x04) != 0 {
            if (info & 0x02) != 0 {
                let _ = self.read_uint()?;
            } else {
                self.skip_string()?;
            }
        }
        if (info & 0x08) == 0 {
            let n_nibble = (info >> 4) as u64;
            let count = if n_nibble == 15 {
                self.read_uint()?
            } else {
                n_nibble
            };
            for _ in 0..count {
                let dtype = self.read_u8()?;
                match dtype {
                    0..=7 => {
                        let _ = self.read_real_by_type(dtype)?;
                    }
                    8 | 13..=15 => {
                        let _ = self.read_uint()?;
                    }
                    9 => {
                        let _ = self.read_int()?;
                    }
                    10..=12 => {
                        self.skip_string()?;
                    }
                    _ => return Err(format!("Invalid OASIS property value type {}.", dtype)),
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
enum Repetition {
    RectGrid {
        cols: u64,
        rows: u64,
        dx: i64,
        dy: i64,
    },
    Regular {
        cols: u64,
        rows: u64,
        v1: [i64; 2],
        v2: [i64; 2],
    },
    Explicit(Vec<[i64; 2]>),
}

impl Repetition {
    fn total_count(&self) -> Result<usize, String> {
        let count = match self {
            Repetition::RectGrid { cols, rows, .. } | Repetition::Regular { cols, rows, .. } => {
                let prod = cols
                    .checked_mul(*rows)
                    .ok_or_else(|| "OASIS repetition is too large to preview.".to_string())?;
                usize::try_from(prod)
                    .map_err(|_| "OASIS repetition is too large to preview.".to_string())?
            }
            Repetition::Explicit(v) => v.len(),
        };
        if count > MAX_ARRAY_INSTANCES {
            return Err("OASIS repetition is too large to preview.".to_string());
        }
        Ok(count)
    }

    fn expand_offsets(&self) -> Result<Vec<[i64; 2]>, String> {
        let count = self.total_count()?;
        match self {
            Repetition::RectGrid { cols, rows, dx, dy } => {
                let mut out = Vec::with_capacity(count);
                for r in 0..*rows {
                    let oy = (r as i64)
                        .checked_mul(*dy)
                        .ok_or_else(|| "OASIS repetition coordinate overflow.".to_string())?;
                    for c in 0..*cols {
                        let ox = (c as i64)
                            .checked_mul(*dx)
                            .ok_or_else(|| "OASIS repetition coordinate overflow.".to_string())?;
                        out.push([ox, oy]);
                    }
                }
                Ok(out)
            }
            Repetition::Regular { cols, rows, v1, v2 } => {
                let mut out = Vec::with_capacity(count);
                for r in 0..*rows {
                    let rx = (r as i64)
                        .checked_mul(v2[0])
                        .ok_or_else(|| "OASIS repetition coordinate overflow.".to_string())?;
                    let ry = (r as i64)
                        .checked_mul(v2[1])
                        .ok_or_else(|| "OASIS repetition coordinate overflow.".to_string())?;
                    for c in 0..*cols {
                        let cx = (c as i64)
                            .checked_mul(v1[0])
                            .ok_or_else(|| "OASIS repetition coordinate overflow.".to_string())?;
                        let cy = (c as i64)
                            .checked_mul(v1[1])
                            .ok_or_else(|| "OASIS repetition coordinate overflow.".to_string())?;
                        out.push(add_pt([cx, cy], [rx, ry])?);
                    }
                }
                Ok(out)
            }
            Repetition::Explicit(v) => Ok(v.clone()),
        }
    }
}

#[derive(Debug, Clone)]
enum NameRef {
    Literal(String),
    TableIndex(u64),
}

#[derive(Debug, Clone)]
struct RawElement {
    elem: Element,
    cell_ref: Option<NameRef>,
    text_ref: Option<NameRef>,
}

struct RawCell {
    name_ref: NameRef,
    elements: Vec<RawElement>,
}

#[derive(Default)]
struct NameTable {
    entries: HashMap<u64, String>,
    next_implicit: u64,
}

impl NameTable {
    fn insert_implicit(&mut self, value: String) {
        let idx = self.next_implicit;
        self.next_implicit = self.next_implicit.saturating_add(1);
        self.entries.insert(idx, value);
    }

    fn insert_explicit(&mut self, ref_num: u64, value: String) {
        self.entries.insert(ref_num, value);
    }

    fn resolve(&self, name_ref: &NameRef, kind: &str) -> Result<String, String> {
        match name_ref {
            NameRef::Literal(s) => Ok(s.clone()),
            NameRef::TableIndex(idx) => self
                .entries
                .get(idx)
                .cloned()
                .ok_or_else(|| format!("Unresolved OASIS {} reference {}.", kind, idx)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum PathExt {
    Zero,
    HalfWidth,
    Explicit(i64),
}

impl PathExt {
    fn resolve(self, half_width: i64) -> i64 {
        match self {
            PathExt::Zero => 0,
            PathExt::HalfWidth => half_width,
            PathExt::Explicit(v) => v,
        }
    }
}

struct ModalState {
    xy_absolute: bool,
    layer: i16,
    datatype: i16,
    text_layer: i16,
    text_type: i16,
    placement_pos: [i64; 2],
    placement_cell: Option<NameRef>,
    text_pos: [i64; 2],
    text_string: Option<NameRef>,
    geom_pos: [i64; 2],
    geom_w: i64,
    geom_h: i64,
    polygon_pts: Vec<[i64; 2]>,
    path_pts: Vec<[i64; 2]>,
    path_halfwidth: i64,
    path_start_ext: PathExt,
    path_end_ext: PathExt,
    ctrapezoid_type: u8,
    circle_radius: i64,
    repetition: Option<Repetition>,
}

impl ModalState {
    fn new() -> Self {
        Self {
            xy_absolute: true,
            layer: 0,
            datatype: 0,
            text_layer: 0,
            text_type: 0,
            placement_pos: [0, 0],
            placement_cell: None,
            text_pos: [0, 0],
            text_string: None,
            geom_pos: [0, 0],
            geom_w: 0,
            geom_h: 0,
            polygon_pts: Vec::new(),
            path_pts: Vec::new(),
            path_halfwidth: 0,
            path_start_ext: PathExt::Zero,
            path_end_ext: PathExt::Zero,
            ctrapezoid_type: 0,
            circle_radius: 0,
            repetition: None,
        }
    }

    fn reset_for_cell(&mut self) {
        self.xy_absolute = true;
        self.placement_pos = [0, 0];
        self.geom_pos = [0, 0];
        self.text_pos = [0, 0];
    }

    #[inline]
    fn update_coord(&self, current: i64, val: i64) -> Result<i64, String> {
        if self.xy_absolute {
            Ok(val)
        } else {
            current
                .checked_add(val)
                .ok_or_else(|| "OASIS coordinate overflow.".to_string())
        }
    }
}

#[inline]
fn add_pt(a: [i64; 2], b: [i64; 2]) -> Result<[i64; 2], String> {
    Ok([
        a[0].checked_add(b[0])
            .ok_or_else(|| "OASIS coordinate overflow.".to_string())?,
        a[1].checked_add(b[1])
            .ok_or_else(|| "OASIS coordinate overflow.".to_string())?,
    ])
}

#[inline]
fn to_i32(v: i64) -> Result<i32, String> {
    i32::try_from(v).map_err(|_| format!("OASIS coordinate {} exceeds 32-bit range.", v))
}

#[inline]
fn to_layer_i16(v: u64) -> Result<i16, String> {
    i16::try_from(v).map_err(|_| format!("OASIS layer/datatype {} exceeds 16-bit range.", v))
}

fn close_polygon_pts(raw_pts: &[[i64; 2]], offset: [i64; 2]) -> Result<Vec<[i32; 2]>, String> {
    let mut out: Vec<[i32; 2]> = Vec::with_capacity(raw_pts.len() + 1);
    for &p in raw_pts {
        let shifted = add_pt(p, offset)?;
        let pt = [to_i32(shifted[0])?, to_i32(shifted[1])?];
        if out.last().copied() != Some(pt) {
            out.push(pt);
        }
    }
    if out.len() >= 2 && out.first() == out.last() {
        out.pop();
    }
    if out.len() < 3 {
        return Err("Invalid OASIS polygon: fewer than 3 distinct vertices.".to_string());
    }
    let first = out[0];
    out.push(first);
    Ok(out)
}

fn build_trapezoid_pts(
    pos: [i64; 2],
    w: i64,
    h: i64,
    delta_a: i64,
    delta_b: i64,
    vertical: bool,
) -> Result<Vec<[i64; 2]>, String> {
    let x = pos[0];
    let y = pos[1];
    let x_w = x
        .checked_add(w)
        .ok_or_else(|| "OASIS trapezoid coordinate overflow.".to_string())?;
    let y_h = y
        .checked_add(h)
        .ok_or_else(|| "OASIS trapezoid coordinate overflow.".to_string())?;

    let (r, s, q, p) = if vertical {
        let (py, ry) = if delta_a < 0 {
            (
                y,
                y.checked_sub(delta_a)
                    .ok_or_else(|| "OASIS trapezoid delta_a overflow.".to_string())?,
            )
        } else {
            (
                y.checked_add(delta_a)
                    .ok_or_else(|| "OASIS trapezoid delta_a overflow.".to_string())?,
                y,
            )
        };
        let (sy, qy) = if delta_b < 0 {
            (
                y_h,
                y_h.checked_add(delta_b)
                    .ok_or_else(|| "OASIS trapezoid delta_b overflow.".to_string())?,
            )
        } else {
            (
                y_h.checked_sub(delta_b)
                    .ok_or_else(|| "OASIS trapezoid delta_b overflow.".to_string())?,
                y_h,
            )
        };
        ([x_w, ry], [x_w, sy], [x, qy], [x, py])
    } else {
        let (px, rx) = if delta_a < 0 {
            (
                x,
                x.checked_sub(delta_a)
                    .ok_or_else(|| "OASIS trapezoid delta_a overflow.".to_string())?,
            )
        } else {
            (
                x.checked_add(delta_a)
                    .ok_or_else(|| "OASIS trapezoid delta_a overflow.".to_string())?,
                x,
            )
        };
        let (sx, qx) = if delta_b < 0 {
            (
                x_w,
                x_w.checked_add(delta_b)
                    .ok_or_else(|| "OASIS trapezoid delta_b overflow.".to_string())?,
            )
        } else {
            (
                x_w.checked_sub(delta_b)
                    .ok_or_else(|| "OASIS trapezoid delta_b overflow.".to_string())?,
                x_w,
            )
        };
        ([rx, y], [sx, y], [qx, y_h], [px, y_h])
    };

    Ok(vec![r, s, q, p])
}

fn build_ctrapezoid_pts(
    ctype: u8,
    pos: [i64; 2],
    w: &mut i64,
    h: &mut i64,
) -> Result<Vec<[i64; 2]>, String> {
    let ovf = || "OASIS ctrapezoid coordinate overflow.".to_string();
    let add = |a: i64, b: i64| a.checked_add(b).ok_or_else(ovf);
    let sub = |a: i64, b: i64| a.checked_sub(b).ok_or_else(ovf);
    let dbl = |a: i64| a.checked_mul(2).ok_or_else(ovf);

    let x = pos[0];
    let y = pos[1];
    let pts = match ctype {
        0..=15 => {
            let xw = add(x, *w)?;
            let yh = add(y, *h)?;
            let mut v = [[x, y], [xw, y], [xw, yh], [x, yh]];
            match ctype {
                0 => v[2][0] = sub(v[2][0], *h)?,
                1 => v[1][0] = sub(v[1][0], *h)?,
                2 => v[3][0] = add(v[3][0], *h)?,
                3 => v[0][0] = add(v[0][0], *h)?,
                4 => {
                    v[2][0] = sub(v[2][0], *h)?;
                    v[3][0] = add(v[3][0], *h)?;
                }
                5 => {
                    v[0][0] = add(v[0][0], *h)?;
                    v[1][0] = sub(v[1][0], *h)?;
                }
                6 => {
                    v[1][0] = sub(v[1][0], *h)?;
                    v[3][0] = add(v[3][0], *h)?;
                }
                7 => {
                    v[0][0] = add(v[0][0], *h)?;
                    v[2][0] = sub(v[2][0], *h)?;
                }
                8 => v[2][1] = sub(v[2][1], *w)?,
                9 => v[3][1] = sub(v[3][1], *w)?,
                10 => v[1][1] = add(v[1][1], *w)?,
                11 => v[0][1] = add(v[0][1], *w)?,
                12 => {
                    v[1][1] = add(v[1][1], *w)?;
                    v[2][1] = sub(v[2][1], *w)?;
                }
                13 => {
                    v[0][1] = add(v[0][1], *w)?;
                    v[3][1] = sub(v[3][1], *w)?;
                }
                14 => {
                    v[1][1] = add(v[1][1], *w)?;
                    v[3][1] = sub(v[3][1], *w)?;
                }
                15 => {
                    v[0][1] = add(v[0][1], *w)?;
                    v[2][1] = sub(v[2][1], *w)?;
                }
                _ => unreachable!(),
            }
            v.to_vec()
        }
        16 => {
            *h = *w;
            vec![[x, y], [add(x, *w)?, y], [x, add(y, *w)?]]
        }
        17 => {
            *h = *w;
            vec![[x, y], [add(x, *w)?, add(y, *w)?], [x, add(y, *w)?]]
        }
        18 => {
            *h = *w;
            vec![[x, y], [add(x, *w)?, y], [add(x, *w)?, add(y, *w)?]]
        }
        19 => {
            *h = *w;
            vec![
                [add(x, *w)?, y],
                [add(x, *w)?, add(y, *w)?],
                [x, add(y, *w)?],
            ]
        }
        20 => {
            let w2 = dbl(*h)?;
            *w = w2;
            vec![[x, y], [add(x, w2)?, y], [add(x, *h)?, add(y, *h)?]]
        }
        21 => {
            let w2 = dbl(*h)?;
            *w = w2;
            vec![
                [add(x, *h)?, y],
                [add(x, w2)?, add(y, *h)?],
                [x, add(y, *h)?],
            ]
        }
        22 => {
            let h2 = dbl(*w)?;
            *h = h2;
            vec![[x, y], [add(x, *w)?, add(y, *w)?], [x, add(y, h2)?]]
        }
        23 => {
            let h2 = dbl(*w)?;
            *h = h2;
            vec![
                [add(x, *w)?, y],
                [add(x, *w)?, add(y, h2)?],
                [x, add(y, *w)?],
            ]
        }
        24 => {
            let xw = add(x, *w)?;
            let yh = add(y, *h)?;
            vec![[x, y], [xw, y], [xw, yh], [x, yh]]
        }
        25 => {
            *h = *w;
            let xw = add(x, *w)?;
            let yw = add(y, *w)?;
            vec![[x, y], [xw, y], [xw, yw], [x, yw]]
        }
        _ => return Err(format!("Invalid OASIS CTRAPEZOID type {}.", ctype)),
    };
    Ok(pts)
}

fn build_circle_pts(center: [i64; 2], radius: i64) -> Vec<[i64; 2]> {
    let r = radius as f64;
    let cx = center[0] as f64;
    let cy = center[1] as f64;
    let mut pts = Vec::with_capacity(CIRCLE_SEGMENTS);
    for i in 0..CIRCLE_SEGMENTS {
        let theta = (i as f64) * std::f64::consts::TAU / (CIRCLE_SEGMENTS as f64);
        let px = (cx + r * theta.cos()).round() as i64;
        let py = (cy + r * theta.sin()).round() as i64;
        pts.push([px, py]);
    }
    pts
}

fn push_repeated_boundary(
    out: &mut Vec<RawElement>,
    layer: i16,
    datatype: i16,
    base_pts: &[[i64; 2]],
    rep: Option<&Repetition>,
) -> Result<(), String> {
    let offsets = match rep {
        Some(r) => r.expand_offsets()?,
        None => vec![[0, 0]],
    };
    for off in offsets {
        let mut elem = Element::new(ElementKind::Boundary);
        elem.layer = layer;
        elem.datatype = datatype;
        elem.xy = close_polygon_pts(base_pts, off)?;
        out.push(RawElement {
            elem,
            cell_ref: None,
            text_ref: None,
        });
    }
    Ok(())
}

/// Strictly parses a binary OASIS (SEMI P39) stream into the shared `Layout` IR.
pub fn parse_oasis(bytes: &[u8]) -> Result<Layout, String> {
    if bytes.is_empty() {
        return Err("The OASIS file is empty.".to_string());
    }
    if !bytes.starts_with(OASIS_MAGIC) {
        return Err("Invalid OASIS header: expected %SEMI-OASIS\\r\\n.".to_string());
    }

    let mut r = OasisReader::new(bytes);
    r.pos = OASIS_MAGIC.len();

    let start_id = r.read_u8()?;
    if start_id != 1 {
        return Err("Missing OASIS START record.".to_string());
    }
    let version = r.read_string()?;
    if version != "1.0" {
        return Err(format!("Unsupported OASIS version: {}.", version));
    }
    let dbu_per_micron = r.read_real()?;
    if !dbu_per_micron.is_finite() || dbu_per_micron <= 0.0 {
        return Err("Invalid OASIS unit value in START record.".to_string());
    }
    // Map OASIS DBU/micron into GDSII-compatible [user_units_per_dbu, meters_per_dbu].
    let units = vec![1.0 / dbu_per_micron, 1e-6 / dbu_per_micron];

    let offset_flag = r.read_uint()?;
    if offset_flag == 0 {
        // Skip 6 table-offset pairs (strict-flag, byte-offset).
        for _ in 0..12 {
            let _ = r.read_uint()?;
        }
    } else if offset_flag != 1 {
        return Err(format!(
            "Invalid OASIS START offset-flag {}.",
            offset_flag
        ));
    }

    let mut cell_names = NameTable::default();
    let mut text_strings = NameTable::default();
    let mut prop_names = NameTable::default();
    let mut prop_strings = NameTable::default();

    let mut raw_cells: Vec<RawCell> = Vec::new();
    let mut current_cell: Option<RawCell> = None;
    let mut modal = ModalState::new();
    let mut ended = false;

    while !r.is_eof() {
        let rec_id = r.read_u8()?;
        match rec_id {
            0 => {
                // PAD
            }
            1 => return Err("Unexpected duplicate OASIS START record.".to_string()),
            2 => {
                if r.in_cblock() {
                    return Err("OASIS END record cannot appear inside a CBLOCK.".to_string());
                }
                // END occupies exactly 256 bytes including its record ID.  The
                // optional table offsets are present here when START says so.
                let end_start = r.pos - 1;
                if offset_flag == 1 {
                    for _ in 0..6 {
                        let strict = r.read_uint()?;
                        if strict > 1 { return Err("Invalid OASIS table strict flag.".into()); }
                        let _ = r.read_uint()?;
                    }
                }
                let padding_len = usize::try_from(r.read_uint()?)
                    .map_err(|_| "OASIS END padding length overflow.".to_string())?;
                r.skip_exact(padding_len)?;
                let scheme = r.read_uint()?;
                let signature_end = r.pos;
                match scheme {
                    0 => {},
                    1 | 2 => {
                        let expected = u32::from_le_bytes(r.read_fixed::<4>()?);
                        let data = &bytes[OASIS_MAGIC.len()..signature_end];
                        let actual = if scheme == 2 {
                            data.iter().fold(0u32, |sum, &b| sum.wrapping_add(b as u32))
                        } else {
                            let mut crc = !0u32;
                            for &byte in data {
                                crc ^= byte as u32;
                                for _ in 0..8 {
                                    crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1)));
                                }
                            }
                            !crc
                        };
                        if actual != expected { return Err("OASIS END validation signature mismatch.".into()); }
                    },
                    _ => return Err("Unsupported OASIS END validation scheme.".into()),
                }
                if r.pos - end_start != 256 || r.pos != bytes.len() {
                    return Err("Invalid OASIS END length or trailing bytes.".into());
                }
                if let Some(c) = current_cell.take() {
                    raw_cells.push(c);
                }
                ended = true;
                break;
            }
            3 => {
                let name = r.read_string()?;
                cell_names.insert_implicit(name);
            }
            4 => {
                let name = r.read_string()?;
                let ref_num = r.read_uint()?;
                cell_names.insert_explicit(ref_num, name);
            }
            5 => {
                let s = r.read_string()?;
                text_strings.insert_implicit(s);
            }
            6 => {
                let s = r.read_string()?;
                let ref_num = r.read_uint()?;
                text_strings.insert_explicit(ref_num, s);
            }
            7 => {
                let s = r.read_string()?;
                prop_names.insert_implicit(s);
            }
            8 => {
                let s = r.read_string()?;
                let ref_num = r.read_uint()?;
                prop_names.insert_explicit(ref_num, s);
            }
            9 => {
                let s = r.read_string()?;
                prop_strings.insert_implicit(s);
            }
            10 => {
                let s = r.read_string()?;
                let ref_num = r.read_uint()?;
                prop_strings.insert_explicit(ref_num, s);
            }
            11 | 12 => {
                // LAYERNAME (data / text)
                r.skip_string()?;
                r.skip_interval()?;
                r.skip_interval()?;
            }
            13 | 14 => {
                if let Some(prev) = current_cell.take() {
                    raw_cells.push(prev);
                }
                let name_ref = if rec_id == 13 {
                    NameRef::TableIndex(r.read_uint()?)
                } else {
                    NameRef::Literal(r.read_string()?)
                };
                modal.reset_for_cell();
                current_cell = Some(RawCell {
                    name_ref,
                    elements: Vec::new(),
                });
            }
            15 => modal.xy_absolute = true,
            16 => modal.xy_absolute = false,
            17 | 18 => {
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS PLACEMENT outside CELL.".to_string())?;
                let info = r.read_u8()?;
                let target_ref = if (info & 0x80) != 0 {
                    let nr = if (info & 0x40) != 0 {
                        NameRef::TableIndex(r.read_uint()?)
                    } else {
                        NameRef::Literal(r.read_string()?)
                    };
                    modal.placement_cell = Some(nr.clone());
                    nr
                } else {
                    modal
                        .placement_cell
                        .clone()
                        .ok_or_else(|| "OASIS PLACEMENT missing modal cell name.".to_string())?
                };

                let (mag, angle) = if rec_id == 17 {
                    let ang = match info & 0x06 {
                        0x02 => 90.0,
                        0x04 => 180.0,
                        0x06 => 270.0,
                        _ => 0.0,
                    };
                    (1.0, ang)
                } else {
                    let m = if (info & 0x04) != 0 {
                        r.read_real()?
                    } else {
                        1.0
                    };
                    let a = if (info & 0x02) != 0 {
                        r.read_real()?
                    } else {
                        0.0
                    };
                    (m, a)
                };
                let reflect = (info & 0x01) != 0;

                if (info & 0x20) != 0 {
                    let x = r.read_int()?;
                    modal.placement_pos[0] = modal.update_coord(modal.placement_pos[0], x)?;
                }
                if (info & 0x10) != 0 {
                    let y = r.read_int()?;
                    modal.placement_pos[1] = modal.update_coord(modal.placement_pos[1], y)?;
                }
                let rep = if (info & 0x08) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };

                match rep {
                    None => {
                        let mut elem = Element::new(ElementKind::Sref);
                        elem.reflect = reflect;
                        elem.mag = mag;
                        elem.angle = angle;
                        elem.xy = vec![[
                            to_i32(modal.placement_pos[0])?,
                            to_i32(modal.placement_pos[1])?,
                        ]];
                        cell.elements.push(RawElement {
                            elem,
                            cell_ref: Some(target_ref),
                            text_ref: None,
                        });
                    }
                    Some(rep_val) => {
                        // Prefer GPU-instanced AREF for regular 1D/2D grids when dimensions & endpoints fit.
                        let as_aref = match &rep_val {
                            Repetition::RectGrid { cols, rows, dx, dy } => {
                                Some((*cols, *rows, [*dx, 0], [0, *dy]))
                            }
                            Repetition::Regular { cols, rows, v1, v2 } => {
                                Some((*cols, *rows, *v1, *v2))
                            }
                            Repetition::Explicit(_) => None,
                        };
                        let mut emitted_aref = false;
                        if let Some((cols, rows, v1, v2)) = as_aref {
                            let _ = rep_val.total_count()?;
                            if cols <= i16::MAX as u64 && rows <= i16::MAX as u64 {
                                let ox = modal.placement_pos[0];
                                let oy = modal.placement_pos[1];
                                let col_end_x = (cols as i64)
                                    .checked_mul(v1[0])
                                    .and_then(|v| ox.checked_add(v));
                                let col_end_y = (cols as i64)
                                    .checked_mul(v1[1])
                                    .and_then(|v| oy.checked_add(v));
                                let row_end_x = (rows as i64)
                                    .checked_mul(v2[0])
                                    .and_then(|v| ox.checked_add(v));
                                let row_end_y = (rows as i64)
                                    .checked_mul(v2[1])
                                    .and_then(|v| oy.checked_add(v));
                                if let (
                                    Some(ox32),
                                    Some(oy32),
                                    Some(cx32),
                                    Some(cy32),
                                    Some(rx32),
                                    Some(ry32),
                                ) = (
                                    i32::try_from(ox).ok(),
                                    i32::try_from(oy).ok(),
                                    col_end_x.and_then(|v| i32::try_from(v).ok()),
                                    col_end_y.and_then(|v| i32::try_from(v).ok()),
                                    row_end_x.and_then(|v| i32::try_from(v).ok()),
                                    row_end_y.and_then(|v| i32::try_from(v).ok()),
                                ) {
                                    let mut elem = Element::new(ElementKind::Aref);
                                    elem.reflect = reflect;
                                    elem.mag = mag;
                                    elem.angle = angle;
                                    elem.cols = cols as i16;
                                    elem.rows = rows as i16;
                                    elem.xy = vec![[ox32, oy32], [cx32, cy32], [rx32, ry32]];
                                    cell.elements.push(RawElement {
                                        elem,
                                        cell_ref: Some(target_ref.clone()),
                                        text_ref: None,
                                    });
                                    emitted_aref = true;
                                }
                            }
                        }
                        if !emitted_aref {
                            for off in rep_val.expand_offsets()? {
                                let p = add_pt(modal.placement_pos, off)?;
                                let mut elem = Element::new(ElementKind::Sref);
                                elem.reflect = reflect;
                                elem.mag = mag;
                                elem.angle = angle;
                                elem.xy = vec![[to_i32(p[0])?, to_i32(p[1])?]];
                                cell.elements.push(RawElement {
                                    elem,
                                    cell_ref: Some(target_ref.clone()),
                                    text_ref: None,
                                });
                            }
                        }
                    }
                }
            }
            19 => {
                // TEXT
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS TEXT outside CELL.".to_string())?;
                let info = r.read_u8()?;
                let text_ref = if (info & 0x40) != 0 {
                    let tr = if (info & 0x20) != 0 {
                        NameRef::TableIndex(r.read_uint()?)
                    } else {
                        NameRef::Literal(r.read_string()?)
                    };
                    modal.text_string = Some(tr.clone());
                    tr
                } else {
                    modal
                        .text_string
                        .clone()
                        .ok_or_else(|| "OASIS TEXT missing modal text string.".to_string())?
                };
                if (info & 0x01) != 0 {
                    modal.text_layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.text_type = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.text_pos[0] = modal.update_coord(modal.text_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.text_pos[1] = modal.update_coord(modal.text_pos[1], y)?;
                }
                let rep = if (info & 0x04) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };
                let offsets = match rep {
                    Some(rv) => rv.expand_offsets()?,
                    None => vec![[0, 0]],
                };
                for off in offsets {
                    let p = add_pt(modal.text_pos, off)?;
                    let mut elem = Element::new(ElementKind::Text);
                    elem.layer = modal.text_layer;
                    elem.datatype = modal.text_type;
                    elem.xy = vec![[to_i32(p[0])?, to_i32(p[1])?]];
                    cell.elements.push(RawElement {
                        elem,
                        cell_ref: None,
                        text_ref: Some(text_ref.clone()),
                    });
                }
            }
            20 => {
                // RECTANGLE
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS RECTANGLE outside CELL.".to_string())?;
                let info = r.read_u8()?;
                if (info & 0x01) != 0 {
                    modal.layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.datatype = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x40) != 0 {
                    modal.geom_w = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS rectangle width overflow.".to_string())?;
                }
                if (info & 0x20) != 0 {
                    modal.geom_h = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS rectangle height overflow.".to_string())?;
                }
                let h = if (info & 0x80) != 0 {
                    modal.geom_w
                } else {
                    modal.geom_h
                };
                let w = modal.geom_w;
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.geom_pos[0] = modal.update_coord(modal.geom_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.geom_pos[1] = modal.update_coord(modal.geom_pos[1], y)?;
                }
                let rep = if (info & 0x04) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };
                let x0 = modal.geom_pos[0];
                let y0 = modal.geom_pos[1];
                let x1 = x0
                    .checked_add(w)
                    .ok_or_else(|| "OASIS rectangle coordinate overflow.".to_string())?;
                let y1 = y0
                    .checked_add(h)
                    .ok_or_else(|| "OASIS rectangle coordinate overflow.".to_string())?;
                let rect_pts = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
                push_repeated_boundary(
                    &mut cell.elements,
                    modal.layer,
                    modal.datatype,
                    &rect_pts,
                    rep.as_ref(),
                )?;
            }
            21 => {
                // POLYGON
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS POLYGON outside CELL.".to_string())?;
                let info = r.read_u8()?;
                if (info & 0x01) != 0 {
                    modal.layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.datatype = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x20) != 0 {
                    modal.polygon_pts = r.read_point_list(true)?;
                }
                if modal.polygon_pts.len() < 3 {
                    return Err("OASIS POLYGON missing modal point-list.".to_string());
                }
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.geom_pos[0] = modal.update_coord(modal.geom_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.geom_pos[1] = modal.update_coord(modal.geom_pos[1], y)?;
                }
                let rep = if (info & 0x04) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };
                let mut abs_pts = Vec::with_capacity(modal.polygon_pts.len());
                for &p in &modal.polygon_pts {
                    abs_pts.push(add_pt(p, modal.geom_pos)?);
                }
                push_repeated_boundary(
                    &mut cell.elements,
                    modal.layer,
                    modal.datatype,
                    &abs_pts,
                    rep.as_ref(),
                )?;
            }
            22 => {
                // PATH
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS PATH outside CELL.".to_string())?;
                let info = r.read_u8()?;
                if (info & 0x01) != 0 {
                    modal.layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.datatype = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x40) != 0 {
                    modal.path_halfwidth = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS path half-width overflow.".to_string())?;
                }
                if (info & 0x80) != 0 {
                    let ext = r.read_u8()?;
                    match ext & 0x0c {
                        0x04 => modal.path_start_ext = PathExt::Zero,
                        0x08 => modal.path_start_ext = PathExt::HalfWidth,
                        0x0c => modal.path_start_ext = PathExt::Explicit(r.read_int()?),
                        _ => {}
                    }
                    match ext & 0x03 {
                        0x01 => modal.path_end_ext = PathExt::Zero,
                        0x02 => modal.path_end_ext = PathExt::HalfWidth,
                        0x03 => modal.path_end_ext = PathExt::Explicit(r.read_int()?),
                        _ => {}
                    }
                }
                if (info & 0x20) != 0 {
                    modal.path_pts = r.read_point_list(false)?;
                }
                if modal.path_pts.len() < 2 {
                    return Err("OASIS PATH must have at least 2 points.".to_string());
                }
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.geom_pos[0] = modal.update_coord(modal.geom_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.geom_pos[1] = modal.update_coord(modal.geom_pos[1], y)?;
                }
                let rep = if (info & 0x04) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };
                let full_width = modal
                    .path_halfwidth
                    .checked_mul(2)
                    .ok_or_else(|| "OASIS path width overflow.".to_string())?;
                let width_i32 = to_i32(full_width)?;
                let start_ext = modal.path_start_ext.resolve(modal.path_halfwidth);
                let end_ext = modal.path_end_ext.resolve(modal.path_halfwidth);
                let (path_type, begin_ext, end_ext) = if start_ext == 0 && end_ext == 0 {
                    (0i16, 0i32, 0i32)
                } else if start_ext == modal.path_halfwidth && end_ext == modal.path_halfwidth {
                    (2i16, 0i32, 0i32)
                } else {
                    (4i16, to_i32(start_ext)?, to_i32(end_ext)?)
                };
                let offsets = match rep {
                    Some(rv) => rv.expand_offsets()?,
                    None => vec![[0, 0]],
                };
                for off in offsets {
                    let origin = add_pt(modal.geom_pos, off)?;
                    let mut xy = Vec::with_capacity(modal.path_pts.len());
                    for &p in &modal.path_pts {
                        let abs_p = add_pt(p, origin)?;
                        xy.push([to_i32(abs_p[0])?, to_i32(abs_p[1])?]);
                    }
                    let mut elem = Element::new(ElementKind::Path);
                    elem.layer = modal.layer;
                    elem.datatype = modal.datatype;
                    elem.width = width_i32;
                    elem.path_type = path_type;
                    elem.begin_ext = begin_ext;
                    elem.end_ext = end_ext;
                    elem.xy = xy;
                    cell.elements.push(RawElement {
                        elem,
                        cell_ref: None,
                        text_ref: None,
                    });
                }
            }
            23 | 24 | 25 => {
                // TRAPEZOID (AB = 23, A = 24, B = 25)
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS TRAPEZOID outside CELL.".to_string())?;
                let info = r.read_u8()?;
                if (info & 0x01) != 0 {
                    modal.layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.datatype = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x40) != 0 {
                    modal.geom_w = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS trapezoid width overflow.".to_string())?;
                }
                if (info & 0x20) != 0 {
                    modal.geom_h = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS trapezoid height overflow.".to_string())?;
                }
                let (delta_a, delta_b) = match rec_id {
                    23 => (r.read_int()?, r.read_int()?),
                    24 => (r.read_int()?, 0),
                    25 => (0, r.read_int()?),
                    _ => unreachable!(),
                };
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.geom_pos[0] = modal.update_coord(modal.geom_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.geom_pos[1] = modal.update_coord(modal.geom_pos[1], y)?;
                }
                let rep = if (info & 0x04) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };
                let pts = build_trapezoid_pts(
                    modal.geom_pos,
                    modal.geom_w,
                    modal.geom_h,
                    delta_a,
                    delta_b,
                    (info & 0x80) != 0,
                )?;
                push_repeated_boundary(
                    &mut cell.elements,
                    modal.layer,
                    modal.datatype,
                    &pts,
                    rep.as_ref(),
                )?;
            }
            26 => {
                // CTRAPEZOID
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS CTRAPEZOID outside CELL.".to_string())?;
                let info = r.read_u8()?;
                if (info & 0x01) != 0 {
                    modal.layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.datatype = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x80) != 0 {
                    modal.ctrapezoid_type = r.read_u8()?;
                }
                if (info & 0x40) != 0 {
                    modal.geom_w = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS ctrapezoid width overflow.".to_string())?;
                }
                if (info & 0x20) != 0 {
                    modal.geom_h = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS ctrapezoid height overflow.".to_string())?;
                }
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.geom_pos[0] = modal.update_coord(modal.geom_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.geom_pos[1] = modal.update_coord(modal.geom_pos[1], y)?;
                }
                let rep = if (info & 0x04) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };
                let pts = build_ctrapezoid_pts(
                    modal.ctrapezoid_type,
                    modal.geom_pos,
                    &mut modal.geom_w,
                    &mut modal.geom_h,
                )?;
                push_repeated_boundary(
                    &mut cell.elements,
                    modal.layer,
                    modal.datatype,
                    &pts,
                    rep.as_ref(),
                )?;
            }
            27 => {
                // CIRCLE
                let cell = current_cell
                    .as_mut()
                    .ok_or_else(|| "OASIS CIRCLE outside CELL.".to_string())?;
                let info = r.read_u8()?;
                if (info & 0x01) != 0 {
                    modal.layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.datatype = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x20) != 0 {
                    modal.circle_radius = i64::try_from(r.read_uint()?)
                        .map_err(|_| "OASIS circle radius overflow.".to_string())?;
                }
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.geom_pos[0] = modal.update_coord(modal.geom_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.geom_pos[1] = modal.update_coord(modal.geom_pos[1], y)?;
                }
                let rep = if (info & 0x04) != 0 {
                    Some(r.read_repetition(&mut modal.repetition)?)
                } else {
                    None
                };
                let pts = build_circle_pts(modal.geom_pos, modal.circle_radius);
                push_repeated_boundary(
                    &mut cell.elements,
                    modal.layer,
                    modal.datatype,
                    &pts,
                    rep.as_ref(),
                )?;
            }
            28 => {
                // PROPERTY
                r.skip_property()?;
            }
            29 => {
                // LAST_PROPERTY (no payload)
            }
            30 => {
                // XNAME implicit
                let _ = r.read_uint()?;
                r.skip_string()?;
            }
            31 => {
                // XNAME explicit
                let _ = r.read_uint()?;
                r.skip_string()?;
                let _ = r.read_uint()?;
            }
            32 => {
                // XELEMENT
                let _ = r.read_uint()?;
                r.skip_string()?;
            }
            33 => {
                // XGEOMETRY carries application-defined geometry; consume its payload without rendering it.
                let info = r.read_u8()?;
                let _ = r.read_uint()?;
                if (info & 0x01) != 0 {
                    modal.layer = to_layer_i16(r.read_uint()?)?;
                }
                if (info & 0x02) != 0 {
                    modal.datatype = to_layer_i16(r.read_uint()?)?;
                }
                r.skip_string()?;
                if (info & 0x10) != 0 {
                    let x = r.read_int()?;
                    modal.geom_pos[0] = modal.update_coord(modal.geom_pos[0], x)?;
                }
                if (info & 0x08) != 0 {
                    let y = r.read_int()?;
                    modal.geom_pos[1] = modal.update_coord(modal.geom_pos[1], y)?;
                }
                if (info & 0x04) != 0 {
                    let _ = r.read_repetition(&mut modal.repetition)?;
                }
            }
            34 => {
                // CBLOCK
                r.read_cblock()?;
            }
            _ => {
                return Err(format!("Unknown OASIS record ID {}.", rec_id));
            }
        }
    }

    if !ended {
        return Err("Incomplete OASIS stream: missing END record.".to_string());
    }
    if raw_cells.is_empty() {
        return Err("OASIS file contains no cells.".to_string());
    }

    // Resolve deferred cell names, placement targets, and text strings.
    let mut cells: Vec<Cell> = Vec::with_capacity(raw_cells.len());
    let mut cell_index: HashMap<String, usize> = HashMap::with_capacity(raw_cells.len());
    let mut layers_set: HashSet<(i16, i16)> = HashSet::new();
    let mut refs: HashSet<String> = HashSet::new();

    for raw_cell in raw_cells {
        let name = cell_names.resolve(&raw_cell.name_ref, "CELLNAME")?;
        if name.is_empty() || cell_index.contains_key(&name) {
            return Err(format!("Missing or duplicate OASIS cell name: {}", name));
        }
        let mut elements = Vec::with_capacity(raw_cell.elements.len());
        for mut re in raw_cell.elements {
            if let Some(ref cr) = re.cell_ref {
                let target = cell_names.resolve(cr, "CELLNAME")?;
                refs.insert(target.clone());
                re.elem.name = target;
            } else {
                if let Some(ref tr) = re.text_ref {
                    re.elem.text = text_strings.resolve(tr, "TEXTSTRING")?;
                }
                layers_set.insert(re.elem.layer_key());
            }
            elements.push(re.elem);
        }
        let idx = cells.len();
        cell_index.insert(name.clone(), idx);
        cells.push(Cell { name, elements });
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
