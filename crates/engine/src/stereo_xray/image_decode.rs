//! Minimal zero-dependency image decoder producing 8-bit grayscale (`LumaImage`) buffers for
//! side-by-side stereo frame inspection.
//!
//! Supported input formats:
//! - Binary PPM (`P6`, 8-bit `maxval == 255` and 16-bit big-endian `maxval == 65535`).
//! - Uncompressed 24-bit and 32-bit BMP (`BM`, bottom-up and top-down).
//! - 8-bit non-interlaced PNG (color types `0` Gray, `2` RGB, `4` GrayAlpha, `6` RGBA) with
//!   CRC-32 chunk verification, multi-`IDAT` concatenation, zlib header + Adler-32 validation,
//!   full RFC 1951 DEFLATE (stored, fixed Huffman, dynamic Huffman), and all five PNG scanline
//!   filters (`None`, `Sub`, `Up`, `Average`, `Paeth`).
//!
//! All decoders enforce a hard 64 MiB uncompressed buffer cap and use checked arithmetic to
//! reject malformed or oversized headers safely.

use std::fs;
use std::path::Path;

/// Hard upper bound (64 MiB) on uncompressed pixel or scanline buffers.
const MAX_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

/// Standard 8-byte PNG file signature.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Decoded 8-bit single-channel luminance image in row-major order (`width * height` bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LumaImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major 8-bit luma samples (`pixels.len() == width * height`).
    pub pixels: Vec<u8>,
}

/// Converts an 8-bit RGB triple to 8-bit luma using the integer Rec.601 approximation.
#[inline]
pub fn rgb_to_luma(r: u8, g: u8, b: u8) -> u8 {
    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8
}

/// Reads an image file from disk and decodes it to an 8-bit [`LumaImage`].
pub fn decode_file(path: &Path) -> Result<LumaImage, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read `{}`: {e}", path.display()))?;
    decode_luma(&bytes).map_err(|e| format!("failed to decode `{}`: {e}", path.display()))
}

/// Decodes a PNG, BMP, or P6 PPM byte buffer into an 8-bit [`LumaImage`].
pub fn decode_luma(bytes: &[u8]) -> Result<LumaImage, String> {
    if bytes.starts_with(&PNG_SIGNATURE) {
        decode_png(bytes)
    } else if bytes.starts_with(b"BM") {
        decode_bmp(bytes)
    } else if bytes.starts_with(b"P6")
        && bytes
            .get(2)
            .is_some_and(|&b| b.is_ascii_whitespace() || b == b'#')
    {
        decode_ppm_p6(bytes)
    } else {
        Err("unsupported image format (expected PNG, 24/32-bit BMP, or P6 PPM)".to_string())
    }
}

/// Checked `width * height` pixel count enforcing non-zero dimensions and the 64 MiB cap.
fn checked_pixel_count(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err(format!("invalid image dimensions {width}x{height}"));
    }
    let count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| format!("image dimensions {width}x{height} overflow size"))?;
    if count > MAX_UNCOMPRESSED_BYTES {
        return Err(format!(
            "image dimensions {width}x{height} exceed 64 MiB limit"
        ));
    }
    Ok(count)
}

// ---------------------------------------------------------------------------
// P6 PPM decoder
// ---------------------------------------------------------------------------

fn decode_ppm_p6(bytes: &[u8]) -> Result<LumaImage, String> {
    let mut pos = 2usize;
    let width = ppm_next_u32(bytes, &mut pos, "width")?;
    let height = ppm_next_u32(bytes, &mut pos, "height")?;
    let maxval = ppm_next_u32(bytes, &mut pos, "maxval")?;

    let bytes_per_sample = match maxval {
        255 => 1usize,
        65535 => 2usize,
        _ => {
            return Err(format!(
                "unsupported PPM maxval {maxval} (expected 255 or 65535)"
            ));
        }
    };

    // Exactly one whitespace byte separates the header from binary pixel data.
    match bytes.get(pos) {
        Some(&b) if b.is_ascii_whitespace() => pos += 1,
        _ => return Err("PPM header missing terminating whitespace before pixel data".to_string()),
    }

    let pixel_count = checked_pixel_count(width, height)?;
    let raw_len = pixel_count
        .checked_mul(3)
        .and_then(|n| n.checked_mul(bytes_per_sample))
        .ok_or_else(|| "PPM pixel buffer size overflow".to_string())?;
    if raw_len > MAX_UNCOMPRESSED_BYTES {
        return Err(format!(
            "PPM pixel buffer ({raw_len} bytes) exceeds 64 MiB limit"
        ));
    }

    let data = bytes
        .get(pos..pos.checked_add(raw_len).ok_or("PPM slice overflow")?)
        .ok_or_else(|| {
            format!(
                "truncated PPM pixel data: expected {raw_len} bytes, found {}",
                bytes.len().saturating_sub(pos)
            )
        })?;

    let mut pixels = Vec::with_capacity(pixel_count);
    if bytes_per_sample == 1 {
        let (triples, _) = data.as_chunks::<3>();
        for &[r, g, b] in triples {
            pixels.push(rgb_to_luma(r, g, b));
        }
    } else {
        // 16-bit big-endian samples: the high byte equals (sample >> 8).
        let (sixes, _) = data.as_chunks::<6>();
        for &[rh, _, gh, _, bh, _] in sixes {
            pixels.push(rgb_to_luma(rh, gh, bh));
        }
    }

    Ok(LumaImage {
        width,
        height,
        pixels,
    })
}

fn ppm_next_u32(bytes: &[u8], pos: &mut usize, field: &str) -> Result<u32, String> {
    loop {
        while let Some(&b) = bytes.get(*pos) {
            if b.is_ascii_whitespace() {
                *pos += 1;
            } else {
                break;
            }
        }
        if bytes.get(*pos) == Some(&b'#') {
            while let Some(&b) = bytes.get(*pos) {
                *pos += 1;
                if b == b'\n' {
                    break;
                }
            }
            continue;
        }
        break;
    }

    let start = *pos;
    while let Some(&b) = bytes.get(*pos) {
        if b.is_ascii_digit() {
            *pos += 1;
        } else {
            break;
        }
    }
    if *pos == start {
        return Err(format!("PPM header missing {field}"));
    }
    let token = std::str::from_utf8(&bytes[start..*pos])
        .map_err(|_| format!("invalid UTF-8 in PPM {field}"))?;
    token
        .parse::<u32>()
        .map_err(|_| format!("invalid PPM {field}: `{token}`"))
}

// ---------------------------------------------------------------------------
// Uncompressed 24-bit and 32-bit BMP decoder
// ---------------------------------------------------------------------------

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "truncated BMP header".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "truncated BMP header".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32_le(bytes: &[u8], offset: usize) -> Result<i32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "truncated BMP header".to_string())?;
    Ok(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_bmp(bytes: &[u8]) -> Result<LumaImage, String> {
    if bytes.len() < 54 {
        return Err("BMP file too small for header".to_string());
    }
    let pixel_offset = read_u32_le(bytes, 10)? as usize;
    let dib_size = read_u32_le(bytes, 14)?;
    if dib_size < 40 {
        return Err(format!("unsupported BMP DIB header size {dib_size}"));
    }
    let width_i = read_i32_le(bytes, 18)?;
    let height_i = read_i32_le(bytes, 22)?;
    if width_i <= 0 || height_i == 0 {
        return Err(format!("invalid BMP dimensions {width_i}x{height_i}"));
    }
    let width = width_i as u32;
    let top_down = height_i < 0;
    let height = height_i.unsigned_abs();

    let planes = read_u16_le(bytes, 26)?;
    if planes != 1 {
        return Err(format!("unsupported BMP plane count {planes}"));
    }
    let bpp = read_u16_le(bytes, 28)?;
    if bpp != 24 && bpp != 32 {
        return Err(format!(
            "unsupported BMP bit depth {bpp} (expected 24 or 32)"
        ));
    }
    let compression = read_u32_le(bytes, 30)?;
    if compression != 0 {
        return Err(format!(
            "unsupported BMP compression {compression} (expected uncompressed BI_RGB)"
        ));
    }

    let pixel_count = checked_pixel_count(width, height)?;
    let bytes_per_pixel = usize::from(bpp / 8);
    let row_bytes = (width as usize)
        .checked_mul(bytes_per_pixel)
        .ok_or_else(|| "BMP row size overflow".to_string())?;
    let stride = row_bytes
        .checked_add(3)
        .map(|n| n & !3)
        .ok_or_else(|| "BMP stride overflow".to_string())?;
    let raw_len = stride
        .checked_mul(height as usize)
        .ok_or_else(|| "BMP pixel buffer overflow".to_string())?;
    if raw_len > MAX_UNCOMPRESSED_BYTES {
        return Err(format!(
            "BMP pixel buffer ({raw_len} bytes) exceeds 64 MiB limit"
        ));
    }
    let data_end = pixel_offset
        .checked_add(raw_len)
        .ok_or_else(|| "BMP pixel offset overflow".to_string())?;
    let data = bytes
        .get(pixel_offset..data_end)
        .ok_or_else(|| "truncated BMP pixel data".to_string())?;

    let mut pixels = Vec::with_capacity(pixel_count);
    let h = height as usize;
    for y in 0..h {
        let src_row = if top_down { y } else { h - 1 - y };
        let row_start = src_row * stride;
        let row = &data[row_start..row_start + row_bytes];
        if bytes_per_pixel == 3 {
            let (bgrs, _) = row.as_chunks::<3>();
            for &[b, g, r] in bgrs {
                pixels.push(rgb_to_luma(r, g, b));
            }
        } else {
            let (bgras, _) = row.as_chunks::<4>();
            for &[b, g, r, _a] in bgras {
                pixels.push(rgb_to_luma(r, g, b));
            }
        }
    }

    Ok(LumaImage {
        width,
        height,
        pixels,
    })
}

// ---------------------------------------------------------------------------
// 8-bit non-interlaced PNG decoder (CRC-32 + zlib/DEFLATE + 5 filters)
// ---------------------------------------------------------------------------

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0usize;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            if c & 1 != 0 {
                c = 0xEDB8_8320 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = CRC32_TABLE[idx] ^ (crc >> 8);
    }
    crc
}

fn png_chunk_crc(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
    let crc = crc32_update(0xFFFF_FFFF, chunk_type);
    crc32_update(crc, data) ^ 0xFFFF_FFFF
}

fn adler32(bytes: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in bytes {
        a = (a + u32::from(byte)) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "unexpected end of PNG data".to_string())?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_png(bytes: &[u8]) -> Result<LumaImage, String> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
        return Err("invalid PNG signature".to_string());
    }

    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut color_type = 0u8;
    let mut bpp = 0usize;
    let mut saw_ihdr = false;
    let mut saw_iend = false;
    let mut idat = Vec::new();

    while pos < bytes.len() {
        let chunk_len = read_u32_be(bytes, pos)? as usize;
        let type_slice = bytes
            .get(pos + 4..pos + 8)
            .ok_or_else(|| "truncated PNG chunk header".to_string())?;
        let chunk_type: [u8; 4] = [type_slice[0], type_slice[1], type_slice[2], type_slice[3]];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(chunk_len)
            .ok_or_else(|| "PNG chunk length overflow".to_string())?;
        let crc_end = data_end
            .checked_add(4)
            .ok_or_else(|| "PNG chunk CRC offset overflow".to_string())?;
        if crc_end > bytes.len() {
            return Err("truncated PNG chunk payload".to_string());
        }
        let data = &bytes[data_start..data_end];
        let expected_crc = read_u32_be(bytes, data_end)?;
        let actual_crc = png_chunk_crc(&chunk_type, data);
        if actual_crc != expected_crc {
            return Err(format!(
                "PNG CRC mismatch in chunk {:?}: expected {expected_crc:#010x}, got {actual_crc:#010x}",
                std::str::from_utf8(&chunk_type).unwrap_or("????")
            ));
        }
        pos = crc_end;

        if !saw_ihdr {
            if &chunk_type != b"IHDR" {
                return Err("first PNG chunk must be IHDR".to_string());
            }
            if data.len() != 13 {
                return Err(format!("invalid IHDR length {}", data.len()));
            }
            width = read_u32_be(data, 0)?;
            height = read_u32_be(data, 4)?;
            let bit_depth = data[8];
            color_type = data[9];
            let compression = data[10];
            let filter_method = data[11];
            let interlace = data[12];

            if bit_depth != 8 {
                return Err(format!(
                    "unsupported PNG bit depth {bit_depth} (only 8-bit is supported)"
                ));
            }
            bpp = match color_type {
                0 => 1,
                2 => 3,
                4 => 2,
                6 => 4,
                _ => {
                    return Err(format!(
                        "unsupported PNG color type {color_type} (supported: 0, 2, 4, 6)"
                    ));
                }
            };
            if compression != 0 || filter_method != 0 {
                return Err("unsupported PNG compression or filter method".to_string());
            }
            if interlace != 0 {
                return Err("interlaced PNG images are not supported".to_string());
            }
            let _ = checked_pixel_count(width, height)?;
            saw_ihdr = true;
            continue;
        }

        match &chunk_type {
            b"IDAT" => {
                if idat
                    .len()
                    .checked_add(data.len())
                    .is_none_or(|n| n > MAX_UNCOMPRESSED_BYTES)
                {
                    return Err("PNG IDAT stream exceeds 64 MiB limit".to_string());
                }
                idat.extend_from_slice(data);
            }
            b"IEND" => {
                if !data.is_empty() {
                    return Err("PNG IEND chunk must be empty".to_string());
                }
                saw_iend = true;
                break;
            }
            _ => {}
        }
    }

    if !saw_ihdr {
        return Err("PNG missing IHDR chunk".to_string());
    }
    if !saw_iend {
        return Err("PNG missing IEND chunk".to_string());
    }
    if idat.is_empty() {
        return Err("PNG missing IDAT data".to_string());
    }

    let pixel_count = checked_pixel_count(width, height)?;
    let stride = (width as usize)
        .checked_mul(bpp)
        .ok_or_else(|| "PNG stride overflow".to_string())?;
    let scanline_len = stride
        .checked_add(1)
        .ok_or_else(|| "PNG scanline length overflow".to_string())?;
    let raw_len = scanline_len
        .checked_mul(height as usize)
        .ok_or_else(|| "PNG uncompressed image size overflow".to_string())?;
    if raw_len > MAX_UNCOMPRESSED_BYTES {
        return Err(format!(
            "PNG uncompressed scanlines ({raw_len} bytes) exceed 64 MiB limit"
        ));
    }

    let raw = decompress_zlib(&idat, raw_len)?;
    if raw.len() != raw_len {
        return Err(format!(
            "PNG decompressed size mismatch: expected {raw_len} bytes, got {}",
            raw.len()
        ));
    }

    let mut prev_row = vec![0u8; stride];
    let mut curr_row = vec![0u8; stride];
    let mut pixels = Vec::with_capacity(pixel_count);

    for row_idx in 0..height as usize {
        let row_offset = row_idx * scanline_len;
        let filter = raw[row_offset];
        let src = &raw[row_offset + 1..row_offset + scanline_len];
        unfilter_scanline(filter, src, &prev_row, &mut curr_row, bpp)?;

        match color_type {
            0 => pixels.extend_from_slice(&curr_row),
            2 => {
                let (rgbs, _) = curr_row.as_chunks::<3>();
                for &[r, g, b] in rgbs {
                    pixels.push(rgb_to_luma(r, g, b));
                }
            }
            4 => {
                let (gas, _) = curr_row.as_chunks::<2>();
                for &[gray, _alpha] in gas {
                    pixels.push(gray);
                }
            }
            6 => {
                let (rgbas, _) = curr_row.as_chunks::<4>();
                for &[r, g, b, _a] in rgbas {
                    pixels.push(rgb_to_luma(r, g, b));
                }
            }
            _ => unreachable!("validated color_type"),
        }

        std::mem::swap(&mut prev_row, &mut curr_row);
    }

    Ok(LumaImage {
        width,
        height,
        pixels,
    })
}

fn unfilter_scanline(
    filter: u8,
    src: &[u8],
    prev: &[u8],
    curr: &mut [u8],
    bpp: usize,
) -> Result<(), String> {
    match filter {
        0 => curr.copy_from_slice(src),
        1 => {
            for (i, &s) in src.iter().enumerate() {
                let a = if i >= bpp { curr[i - bpp] } else { 0 };
                curr[i] = s.wrapping_add(a);
            }
        }
        2 => {
            for (i, (&s, &b)) in src.iter().zip(prev.iter()).enumerate() {
                curr[i] = s.wrapping_add(b);
            }
        }
        3 => {
            for (i, (&s, &b)) in src.iter().zip(prev.iter()).enumerate() {
                let a = if i >= bpp { curr[i - bpp] } else { 0 };
                let avg = ((u16::from(a) + u16::from(b)) >> 1) as u8;
                curr[i] = s.wrapping_add(avg);
            }
        }
        4 => {
            for (i, (&s, &b)) in src.iter().zip(prev.iter()).enumerate() {
                let a = if i >= bpp { curr[i - bpp] } else { 0 };
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                curr[i] = s.wrapping_add(paeth_predictor(a, b, c));
            }
        }
        _ => return Err(format!("unsupported PNG scanline filter {filter}")),
    }
    Ok(())
}

#[inline]
fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a_i = i32::from(a);
    let b_i = i32::from(b);
    let c_i = i32::from(c);
    let p = a_i + b_i - c_i;
    let pa = (p - a_i).abs();
    let pb = (p - b_i).abs();
    let pc = (p - c_i).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

// ---------------------------------------------------------------------------
// Zlib + RFC 1951 DEFLATE decompressor
// ---------------------------------------------------------------------------

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure_bits(&mut self, n: u32) -> Result<(), String> {
        while self.bit_count < n {
            let byte = *self
                .data
                .get(self.byte_pos)
                .ok_or_else(|| "unexpected end of DEFLATE stream".to_string())?;
            self.byte_pos += 1;
            self.bit_buf |= u64::from(byte) << self.bit_count;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure_bits(n)?;
        let mask = (1u64 << n) - 1;
        let val = (self.bit_buf & mask) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_to_byte(&mut self) {
        let discard = self.bit_count % 8;
        if discard > 0 {
            self.bit_buf >>= discard;
            self.bit_count -= discard;
        }
    }

    fn read_aligned_byte(&mut self) -> Result<u8, String> {
        if self.bit_count >= 8 {
            let val = (self.bit_buf & 0xFF) as u8;
            self.bit_buf >>= 8;
            self.bit_count -= 8;
            Ok(val)
        } else {
            let byte = *self
                .data
                .get(self.byte_pos)
                .ok_or_else(|| "unexpected end of DEFLATE stream".to_string())?;
            self.byte_pos += 1;
            Ok(byte)
        }
    }

    fn read_u16_le_aligned(&mut self) -> Result<u16, String> {
        let lo = self.read_aligned_byte()?;
        let hi = self.read_aligned_byte()?;
        Ok(u16::from_le_bytes([lo, hi]))
    }

    fn read_u32_be_aligned(&mut self) -> Result<u32, String> {
        let b0 = self.read_aligned_byte()?;
        let b1 = self.read_aligned_byte()?;
        let b2 = self.read_aligned_byte()?;
        let b3 = self.read_aligned_byte()?;
        Ok(u32::from_be_bytes([b0, b1, b2, b3]))
    }
}

/// Canonical Huffman table supporting up to 15-bit DEFLATE codes.
struct HuffmanTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffmanTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len > 15 {
                return Err(format!("invalid Huffman code length {len}"));
            }
            if len > 0 {
                counts[usize::from(len)] += 1;
            }
        }

        // Verify the code length distribution is not oversubscribed.
        let mut left: i32 = 1;
        for &count in &counts[1..] {
            left = (left << 1) - i32::from(count);
            if left < 0 {
                return Err("oversubscribed Huffman tree".to_string());
            }
        }

        let mut offsets = [0usize; 16];
        let mut total = 0usize;
        for (offset, &count) in offsets.iter_mut().zip(&counts).skip(1) {
            *offset = total;
            total += usize::from(count);
        }

        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = usize::from(len);
                symbols[offsets[idx]] = sym as u16;
                offsets[idx] += 1;
            }
        }

        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: usize = 0;
        for &count in &self.counts[1..] {
            code |= reader.read_bits(1)? as i32;
            let c = i32::from(count);
            if code - c < first {
                let sym_idx = index + (code - first) as usize;
                return self
                    .symbols
                    .get(sym_idx)
                    .copied()
                    .ok_or_else(|| "invalid Huffman symbol index".to_string());
            }
            index += usize::from(count);
            first = (first + c) << 1;
            code <<= 1;
        }
        Err("invalid Huffman code in DEFLATE stream".to_string())
    }
}

const LEN_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn decompress_zlib(data: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    if data.len() < 6 {
        return Err("zlib stream too short".to_string());
    }
    let cmf = data[0];
    let flg = data[1];
    if (cmf & 0x0F) != 8 {
        return Err(format!(
            "unsupported zlib compression method {}",
            cmf & 0x0F
        ));
    }
    if (cmf >> 4) > 7 {
        return Err(format!("invalid zlib window size {}", cmf >> 4));
    }
    if !(u16::from(cmf) * 256 + u16::from(flg)).is_multiple_of(31) {
        return Err("invalid zlib header checksum".to_string());
    }
    if (flg & 0x20) != 0 {
        return Err("zlib preset dictionary is not supported".to_string());
    }

    let max_out = expected_len.min(MAX_UNCOMPRESSED_BYTES);
    let mut out = Vec::with_capacity(max_out);
    let mut reader = BitReader::new(&data[2..]);

    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                reader.align_to_byte();
                let len = reader.read_u16_le_aligned()?;
                let nlen = reader.read_u16_le_aligned()?;
                if len != !nlen {
                    return Err("DEFLATE stored block length complement mismatch".to_string());
                }
                let block_len = usize::from(len);
                if out.len().saturating_add(block_len) > max_out {
                    return Err("DEFLATE output exceeds expected image buffer size".to_string());
                }
                for _ in 0..block_len {
                    out.push(reader.read_aligned_byte()?);
                }
            }
            1 => {
                let mut lit_lengths = [0u8; 288];
                lit_lengths[0..=143].fill(8);
                lit_lengths[144..=255].fill(9);
                lit_lengths[256..=279].fill(7);
                lit_lengths[280..=287].fill(8);
                let dist_lengths = [5u8; 32];
                let lit_tree = HuffmanTree::from_lengths(&lit_lengths)?;
                let dist_tree = HuffmanTree::from_lengths(&dist_lengths)?;
                inflate_huffman_block(&mut reader, &lit_tree, &dist_tree, &mut out, max_out)?;
            }
            2 => {
                let hlit = reader.read_bits(5)? as usize + 257;
                let hdist = reader.read_bits(5)? as usize + 1;
                let hclen = reader.read_bits(4)? as usize + 4;
                if hlit > 286 || hdist > 32 {
                    return Err("invalid DEFLATE dynamic Huffman header counts".to_string());
                }
                let mut cl_lengths = [0u8; 19];
                for &idx in &CODE_LEN_ORDER[..hclen] {
                    cl_lengths[idx] = reader.read_bits(3)? as u8;
                }
                let cl_tree = HuffmanTree::from_lengths(&cl_lengths)?;

                let total_codes = hlit + hdist;
                let mut lengths = Vec::with_capacity(total_codes);
                while lengths.len() < total_codes {
                    let sym = cl_tree.decode(&mut reader)?;
                    match sym {
                        0..=15 => lengths.push(sym as u8),
                        16 => {
                            let prev = *lengths.last().ok_or_else(|| {
                                "DEFLATE code-length repeat with no previous length".to_string()
                            })?;
                            let repeat = reader.read_bits(2)? as usize + 3;
                            if lengths.len() + repeat > total_codes {
                                return Err("DEFLATE code-length repeat overflow".to_string());
                            }
                            lengths.resize(lengths.len() + repeat, prev);
                        }
                        17 => {
                            let repeat = reader.read_bits(3)? as usize + 3;
                            if lengths.len() + repeat > total_codes {
                                return Err("DEFLATE zero-length repeat overflow".to_string());
                            }
                            lengths.resize(lengths.len() + repeat, 0);
                        }
                        18 => {
                            let repeat = reader.read_bits(7)? as usize + 11;
                            if lengths.len() + repeat > total_codes {
                                return Err("DEFLATE long zero-length repeat overflow".to_string());
                            }
                            lengths.resize(lengths.len() + repeat, 0);
                        }
                        _ => return Err(format!("invalid DEFLATE code-length symbol {sym}")),
                    }
                }

                let lit_tree = HuffmanTree::from_lengths(&lengths[..hlit])?;
                let dist_tree = HuffmanTree::from_lengths(&lengths[hlit..])?;
                inflate_huffman_block(&mut reader, &lit_tree, &dist_tree, &mut out, max_out)?;
            }
            _ => return Err("invalid DEFLATE block type 3".to_string()),
        }

        if bfinal != 0 {
            break;
        }
    }

    reader.align_to_byte();
    let expected_adler = reader.read_u32_be_aligned()?;
    let actual_adler = adler32(&out);
    if actual_adler != expected_adler {
        return Err(format!(
            "zlib Adler-32 mismatch: expected {expected_adler:#010x}, got {actual_adler:#010x}"
        ));
    }

    Ok(out)
}

fn inflate_huffman_block(
    reader: &mut BitReader<'_>,
    lit_tree: &HuffmanTree,
    dist_tree: &HuffmanTree,
    out: &mut Vec<u8>,
    max_out: usize,
) -> Result<(), String> {
    loop {
        let sym = lit_tree.decode(reader)?;
        match sym {
            0..=255 => {
                if out.len() >= max_out {
                    return Err("DEFLATE output exceeds expected image buffer size".to_string());
                }
                out.push(sym as u8);
            }
            256 => break,
            257..=285 => {
                let len_idx = usize::from(sym - 257);
                let length = LEN_BASE[len_idx] + reader.read_bits(LEN_EXTRA[len_idx])? as usize;
                let dist_sym = dist_tree.decode(reader)? as usize;
                if dist_sym >= 30 {
                    return Err(format!("invalid DEFLATE distance symbol {dist_sym}"));
                }
                let distance =
                    DIST_BASE[dist_sym] + reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
                if distance == 0 || distance > out.len() {
                    return Err("DEFLATE back-reference distance out of bounds".to_string());
                }
                if out.len().saturating_add(length) > max_out {
                    return Err("DEFLATE back-reference exceeds expected buffer size".to_string());
                }
                for _ in 0..length {
                    let b = out[out.len() - distance];
                    out.push(b);
                }
            }
            _ => return Err(format!("invalid DEFLATE literal/length symbol {sym}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_png_chunk(chunk_type: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(data);
        out.extend_from_slice(&png_chunk_crc(chunk_type, data).to_be_bytes());
        out
    }

    fn zlib_stored(raw: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let mut offset = 0usize;
        if raw.is_empty() {
            out.push(0x01);
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&(!0u16).to_le_bytes());
        } else {
            while offset < raw.len() {
                let chunk_len = (raw.len() - offset).min(65535);
                let is_last = offset + chunk_len == raw.len();
                out.push(u8::from(is_last));
                let len_u16 = chunk_len as u16;
                out.extend_from_slice(&len_u16.to_le_bytes());
                out.extend_from_slice(&(!len_u16).to_le_bytes());
                out.extend_from_slice(&raw[offset..offset + chunk_len]);
                offset += chunk_len;
            }
        }
        out.extend_from_slice(&adler32(raw).to_be_bytes());
        out
    }

    struct BitWriter {
        out: Vec<u8>,
        buf: u64,
        bits: u32,
    }

    impl BitWriter {
        fn new() -> Self {
            Self {
                out: Vec::new(),
                buf: 0,
                bits: 0,
            }
        }

        fn write_bits(&mut self, val: u32, count: u32) {
            self.buf |= u64::from(val) << self.bits;
            self.bits += count;
            while self.bits >= 8 {
                self.out.push((self.buf & 0xFF) as u8);
                self.buf >>= 8;
                self.bits -= 8;
            }
        }

        fn write_fixed_symbol(&mut self, sym: u16) {
            let (code, len) = match sym {
                0..=143 => (0x30 + u32::from(sym), 8),
                144..=255 => (0x190 + u32::from(sym - 144), 9),
                256..=279 => (u32::from(sym - 256), 7),
                280..=287 => (0xC0 + u32::from(sym - 280), 8),
                _ => unreachable!(),
            };
            // Huffman codes are emitted MSB-first into the LSB-first bitstream.
            let mut rev = 0u32;
            for i in 0..len {
                if (code >> (len - 1 - i)) & 1 != 0 {
                    rev |= 1 << i;
                }
            }
            self.write_bits(rev, len);
        }

        fn finish(mut self) -> Vec<u8> {
            if self.bits > 0 {
                self.out.push((self.buf & 0xFF) as u8);
            }
            self.out
        }
    }

    fn zlib_fixed_huffman(raw: &[u8]) -> Vec<u8> {
        let mut bw = BitWriter::new();
        bw.write_bits(1, 1); // bfinal = 1
        bw.write_bits(1, 2); // btype = 1 (fixed Huffman)
        for &b in raw {
            bw.write_fixed_symbol(u16::from(b));
        }
        bw.write_fixed_symbol(256); // end-of-block
        let mut out = vec![0x78, 0x9C];
        out.extend_from_slice(&bw.finish());
        out.extend_from_slice(&adler32(raw).to_be_bytes());
        out
    }

    fn encode_png(
        width: u32,
        height: u32,
        color_type: u8,
        raw_scanlines: &[u8],
        use_fixed_huffman: bool,
        split_idat_at: Option<usize>,
    ) -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(&PNG_SIGNATURE);

        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.push(8); // bit depth
        ihdr.push(color_type);
        ihdr.push(0); // compression
        ihdr.push(0); // filter
        ihdr.push(0); // interlace
        png.extend_from_slice(&build_png_chunk(b"IHDR", &ihdr));

        let zdata = if use_fixed_huffman {
            zlib_fixed_huffman(raw_scanlines)
        } else {
            zlib_stored(raw_scanlines)
        };
        if let Some(mid) = split_idat_at {
            let cut = mid.min(zdata.len());
            png.extend_from_slice(&build_png_chunk(b"IDAT", &zdata[..cut]));
            png.extend_from_slice(&build_png_chunk(b"IDAT", &zdata[cut..]));
        } else {
            png.extend_from_slice(&build_png_chunk(b"IDAT", &zdata));
        }
        png.extend_from_slice(&build_png_chunk(b"IEND", &[]));
        png
    }

    fn encode_bmp(width: u32, height: u32, bpp: u16, top_down: bool, rgb: &[[u8; 3]]) -> Vec<u8> {
        let bytes_per_pixel = usize::from(bpp / 8);
        let row_bytes = width as usize * bytes_per_pixel;
        let stride = (row_bytes + 3) & !3;
        let pixel_bytes = stride * height as usize;
        let file_size = 54 + pixel_bytes;

        let mut out = vec![0u8; file_size];
        out[0..2].copy_from_slice(b"BM");
        out[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
        out[10..14].copy_from_slice(&54u32.to_le_bytes());
        out[14..18].copy_from_slice(&40u32.to_le_bytes());
        out[18..22].copy_from_slice(&(width as i32).to_le_bytes());
        let h_i32 = if top_down {
            -(height as i32)
        } else {
            height as i32
        };
        out[22..26].copy_from_slice(&h_i32.to_le_bytes());
        out[26..28].copy_from_slice(&1u16.to_le_bytes());
        out[28..30].copy_from_slice(&bpp.to_le_bytes());

        for y in 0..height as usize {
            let dst_row = if top_down { y } else { height as usize - 1 - y };
            let base = 54 + dst_row * stride;
            for x in 0..width as usize {
                let [r, g, b] = rgb[y * width as usize + x];
                let p = base + x * bytes_per_pixel;
                out[p] = b;
                out[p + 1] = g;
                out[p + 2] = r;
                if bytes_per_pixel == 4 {
                    out[p + 3] = 255;
                }
            }
        }
        out
    }

    #[test]
    fn ppm_p6_8bit_and_16bit_with_comments() {
        let mut ppm8 = b"P6\n# stereo test\n2 2 # dims\n255\n".to_vec();
        let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [200, 200, 200]];
        for c in colors {
            ppm8.extend_from_slice(&c);
        }
        let img8 = decode_luma(&ppm8).expect("decode 8-bit PPM");
        assert_eq!(img8.width, 2);
        assert_eq!(img8.height, 2);
        assert_eq!(
            img8.pixels,
            colors
                .iter()
                .map(|&[r, g, b]| rgb_to_luma(r, g, b))
                .collect::<Vec<_>>()
        );

        let mut ppm16 = b"P6\n2 1\n65535\n".to_vec();
        for [r, g, b] in [[0x80u8, 0x40, 0x20], [0xFF, 0xFF, 0xFF]] {
            ppm16.extend_from_slice(&[r, 0x00, g, 0x00, b, 0x00]);
        }
        let img16 = decode_luma(&ppm16).expect("decode 16-bit PPM");
        assert_eq!(
            img16.pixels,
            vec![rgb_to_luma(0x80, 0x40, 0x20), rgb_to_luma(255, 255, 255)]
        );
    }

    #[test]
    fn bmp_24bit_bottom_up_and_32bit_top_down() {
        let rgb = vec![
            [10, 20, 30],
            [40, 50, 60],
            [70, 80, 90],
            [100, 110, 120],
            [130, 140, 150],
            [160, 170, 180],
        ];
        let expected: Vec<u8> = rgb.iter().map(|&[r, g, b]| rgb_to_luma(r, g, b)).collect();

        let bmp24 = encode_bmp(3, 2, 24, false, &rgb);
        let img24 = decode_luma(&bmp24).expect("decode 24-bit bottom-up BMP");
        assert_eq!(img24.width, 3);
        assert_eq!(img24.height, 2);
        assert_eq!(img24.pixels, expected);

        let bmp32 = encode_bmp(3, 2, 32, true, &rgb);
        let img32 = decode_luma(&bmp32).expect("decode 32-bit top-down BMP");
        assert_eq!(img32.width, 3);
        assert_eq!(img32.height, 2);
        assert_eq!(img32.pixels, expected);
    }

    #[test]
    fn png_stored_zlib_and_multi_idat() {
        let raw = vec![
            0, 10, 20, 30, // row 0 (None)
            0, 40, 50, 60, // row 1 (None)
        ];
        let png = encode_png(3, 2, 0, &raw, false, Some(7));
        let img = decode_luma(&png).expect("decode multi-IDAT stored PNG");
        assert_eq!(img.width, 3);
        assert_eq!(img.height, 2);
        assert_eq!(img.pixels, vec![10, 20, 30, 40, 50, 60]);
    }

    #[test]
    fn png_fixed_huffman_all_five_filters_and_color_types() {
        // 4x5 grayscale exercising filter types 0, 1, 2, 3, 4 on consecutive rows.
        let rows: [[u8; 4]; 5] = [
            [10, 20, 30, 40],
            [15, 35, 65, 105],
            [25, 45, 75, 115],
            [30, 50, 80, 120],
            [42, 67, 91, 133],
        ];
        let mut raw = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            let filter = y as u8;
            raw.push(filter);
            for (x, &px) in row.iter().enumerate() {
                let a = if x > 0 { row[x - 1] } else { 0 };
                let b = if y > 0 { rows[y - 1][x] } else { 0 };
                let c = if x > 0 && y > 0 {
                    rows[y - 1][x - 1]
                } else {
                    0
                };
                let encoded = match filter {
                    0 => px,
                    1 => px.wrapping_sub(a),
                    2 => px.wrapping_sub(b),
                    3 => px.wrapping_sub(((u16::from(a) + u16::from(b)) >> 1) as u8),
                    4 => px.wrapping_sub(paeth_predictor(a, b, c)),
                    _ => unreachable!(),
                };
                raw.push(encoded);
            }
        }
        let png_gray = encode_png(4, 5, 0, &raw, true, None);
        let decoded_gray = decode_luma(&png_gray).expect("decode fixed-Huffman 5-filter Gray PNG");
        let expected_gray: Vec<u8> = rows.iter().flat_map(|r| r.iter().copied()).collect();
        assert_eq!(decoded_gray.pixels, expected_gray);

        // RGB (color_type = 2) and RGBA (color_type = 6)
        let rgb_raw = vec![0, 255, 0, 0, 0, 255, 0];
        let png_rgb = encode_png(2, 1, 2, &rgb_raw, true, None);
        let img_rgb = decode_luma(&png_rgb).expect("decode RGB PNG");
        assert_eq!(
            img_rgb.pixels,
            vec![rgb_to_luma(255, 0, 0), rgb_to_luma(0, 255, 0)]
        );

        let rgba_raw = vec![0, 0, 0, 255, 128, 120, 180, 60, 255];
        let png_rgba = encode_png(2, 1, 6, &rgba_raw, true, None);
        let img_rgba = decode_luma(&png_rgba).expect("decode RGBA PNG");
        assert_eq!(
            img_rgba.pixels,
            vec![rgb_to_luma(0, 0, 255), rgb_to_luma(120, 180, 60)]
        );
    }

    #[test]
    fn rejects_malformed_and_oversized_headers() {
        assert!(decode_luma(b"not an image").is_err());

        // Oversized PPM dimensions (> 64 MiB).
        let huge_ppm = b"P6\n10000 10000\n255\n";
        assert!(decode_luma(huge_ppm).is_err());

        // Oversized BMP dimensions.
        let mut huge_bmp = vec![0u8; 54];
        huge_bmp[0..2].copy_from_slice(b"BM");
        huge_bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        huge_bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        huge_bmp[18..22].copy_from_slice(&20000i32.to_le_bytes());
        huge_bmp[22..26].copy_from_slice(&20000i32.to_le_bytes());
        huge_bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        huge_bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        assert!(decode_luma(&huge_bmp).is_err());

        // PNG with corrupted CRC.
        let raw = vec![0, 10, 20];
        let mut bad_crc_png = encode_png(2, 1, 0, &raw, false, None);
        let last = bad_crc_png.len() - 1;
        bad_crc_png[last] ^= 0xFF;
        assert!(decode_luma(&bad_crc_png).is_err());

        // PNG with oversized IHDR (> 64 MiB).
        let mut huge_png = Vec::new();
        huge_png.extend_from_slice(&PNG_SIGNATURE);
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&30_000u32.to_be_bytes());
        ihdr.extend_from_slice(&30_000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        huge_png.extend_from_slice(&build_png_chunk(b"IHDR", &ihdr));
        huge_png.extend_from_slice(&build_png_chunk(b"IEND", &[]));
        assert!(decode_luma(&huge_png).is_err());
    }
}
