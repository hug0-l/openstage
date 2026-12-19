//! Deterministic still-snapshot slate generator (std-only PNG writer).
//!
//! `Create Snapshot` renders an OpenStage-owned slate image (dark gradient,
//! accent bars derived from the document/shot name, title, timecode and hash)
//! and writes a real `.png` file into `settings.snapshots_dir`. No external
//! crates are used: the PNG is encoded with a stored-block zlib stream.
use std::path::{Path, PathBuf};

const FONT: &[(char, [&str; 7])] = &[
    ('A', ["01110", "10001", "10001", "11111", "10001", "10001", "10001"]),
    ('B', ["11110", "10001", "10001", "11110", "10001", "10001", "11110"]),
    ('C', ["01110", "10001", "10000", "10000", "10000", "10001", "01110"]),
    ('D', ["11110", "10001", "10001", "10001", "10001", "10001", "11110"]),
    ('E', ["11111", "10000", "10000", "11110", "10000", "10000", "11111"]),
    ('F', ["11111", "10000", "10000", "11110", "10000", "10000", "10000"]),
    ('G', ["01110", "10001", "10000", "10111", "10001", "10001", "01111"]),
    ('H', ["10001", "10001", "10001", "11111", "10001", "10001", "10001"]),
    ('I', ["11111", "00100", "00100", "00100", "00100", "00100", "11111"]),
    ('J', ["00111", "00010", "00010", "00010", "00010", "10010", "01100"]),
    ('K', ["10001", "10010", "10100", "11000", "10100", "10010", "10001"]),
    ('L', ["10000", "10000", "10000", "10000", "10000", "10000", "11111"]),
    ('M', ["10001", "11011", "10101", "10101", "10001", "10001", "10001"]),
    ('N', ["10001", "11001", "10101", "10011", "10001", "10001", "10001"]),
    ('O', ["01110", "10001", "10001", "10001", "10001", "10001", "01110"]),
    ('P', ["11110", "10001", "10001", "11110", "10000", "10000", "10000"]),
    ('Q', ["01110", "10001", "10001", "10001", "10101", "10010", "01101"]),
    ('R', ["11110", "10001", "10001", "11110", "10100", "10010", "10001"]),
    ('S', ["01111", "10000", "10000", "01110", "00001", "00001", "11110"]),
    ('T', ["11111", "00100", "00100", "00100", "00100", "00100", "00100"]),
    ('U', ["10001", "10001", "10001", "10001", "10001", "10001", "01110"]),
    ('V', ["10001", "10001", "10001", "10001", "10001", "01010", "00100"]),
    ('W', ["10001", "10001", "10001", "10101", "10101", "10101", "01010"]),
    ('X', ["10001", "10001", "01010", "00100", "01010", "10001", "10001"]),
    ('Y', ["10001", "10001", "01010", "00100", "00100", "00100", "00100"]),
    ('Z', ["11111", "00001", "00010", "00100", "01000", "10000", "11111"]),
    ('0', ["01110", "10001", "10011", "10101", "11001", "10001", "01110"]),
    ('1', ["00100", "01100", "00100", "00100", "00100", "00100", "01110"]),
    ('2', ["01110", "10001", "00001", "00010", "00100", "01000", "11111"]),
    ('3', ["11110", "00001", "00001", "01110", "00001", "00001", "11110"]),
    ('4', ["00010", "00110", "01010", "10010", "11111", "00010", "00010"]),
    ('5', ["11111", "10000", "11110", "00001", "00001", "10001", "01110"]),
    ('6', ["00110", "01000", "10000", "11110", "10001", "10001", "01110"]),
    ('7', ["11111", "00001", "00010", "00100", "01000", "01000", "01000"]),
    ('8', ["01110", "10001", "10001", "01110", "10001", "10001", "01110"]),
    ('9', ["01110", "10001", "10001", "01111", "00001", "00010", "01100"]),
    ('.', ["00000", "00000", "00000", "00000", "00000", "00110", "00110"]),
    (':', ["00000", "00110", "00110", "00000", "00110", "00110", "00000"]),
    ('-', ["00000", "00000", "00000", "11111", "00000", "00000", "00000"]),
    ('_', ["00000", "00000", "00000", "00000", "00000", "00000", "11111"]),
    ('/', ["00001", "00010", "00010", "00100", "01000", "01000", "10000"]),
    ('+', ["00000", "00100", "00100", "11111", "00100", "00100", "00000"]),
    ('#', ["01010", "01010", "11111", "01010", "11111", "01010", "01010"]),
    ('(', ["00010", "00100", "01000", "01000", "01000", "00100", "00010"]),
    (')', ["01000", "00100", "00010", "00010", "00010", "00100", "01000"]),
    ('!', ["00100", "00100", "00100", "00100", "00100", "00000", "00100"]),
    ('?', ["01110", "10001", "00001", "00010", "00100", "00000", "00100"]),
    ('%', ["11001", "11010", "00010", "00100", "01000", "01011", "10011"]),
    ('|', ["00100", "00100", "00100", "00100", "00100", "00100", "00100"]),
    ('=', ["00000", "00000", "11111", "00000", "11111", "00000", "00000"]),
    (',', ["00000", "00000", "00000", "00000", "00110", "00110", "01100"]),
    ('>', ["10000", "01000", "00100", "00010", "00100", "01000", "10000"]),
    ('<', ["00001", "00010", "00100", "01000", "00100", "00010", "00001"]),
    ('*', ["00000", "10101", "01110", "11111", "01110", "10101", "00000"]),
    ('&', ["01100", "10010", "10100", "01000", "10101", "10010", "01101"]),
    ('\'', ["00100", "00100", "01000", "00000", "00000", "00000", "00000"]),
];

fn glyph(c: char) -> Option<&'static [&'static str; 7]> {
    let up = c.to_ascii_uppercase();
    FONT.iter().find(|(ch, _)| *ch == up).map(|(_, rows)| rows)
}

/// Width in pixels of `text` rendered at `scale` (glyph 5 wide + 1 gap).
pub fn text_width(text: &str, scale: u32) -> u32 {
    let n = text.chars().count() as u32;
    if n == 0 { 0 } else { (n * 6 - 1) * scale }
}

struct Canvas {
    w: i32,
    h: i32,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Self { w: w as i32, h: h as i32, px: vec![0; (w as usize) * (h as usize) * 3] }
    }

    fn set(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h { return; }
        let i = ((y * self.w + x) as usize) * 3;
        self.px[i] = c[0];
        self.px[i + 1] = c[1];
        self.px[i + 2] = c[2];
    }

    fn blend(&mut self, x: i32, y: i32, c: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h { return; }
        let i = ((y * self.w + x) as usize) * 3;
        for k in 0..3 {
            let dst = self.px[i + k] as f32;
            self.px[i + k] = (dst * (1.0 - a) + c[k] as f32 * a).round().clamp(0.0, 255.0) as u8;
        }
    }

    fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        for yy in y.max(0)..(y + h).min(self.h) {
            for xx in x.max(0)..(x + w).min(self.w) {
                self.set(xx, yy, c);
            }
        }
    }

    fn blend_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3], a: f32) {
        for yy in y.max(0)..(y + h).min(self.h) {
            for xx in x.max(0)..(x + w).min(self.w) {
                self.blend(xx, yy, c, a);
            }
        }
    }

    /// Draw `text` with its top-left corner at (x, y). Returns the width drawn.
    fn text(&mut self, x: i32, y: i32, scale: i32, text: &str, color: [u8; 3]) -> i32 {
        let mut cursor = x;
        for ch in text.chars() {
            if ch == ' ' { cursor += 6 * scale; continue; }
            if let Some(g) = glyph(ch) {
                for (ry, row) in g.iter().enumerate() {
                    for (cx, b) in row.bytes().enumerate() {
                        if b == b'1' {
                            self.fill_rect(cursor + cx as i32 * scale, y + ry as i32 * scale, scale, scale, color);
                        }
                    }
                }
            }
            cursor += 6 * scale;
        }
        cursor - x - scale
    }
}

/// Colours of the generated slate's accent bar (OpenStage-owned palette).
const PALETTE: [[u8; 3]; 5] = [
    [255, 90, 54],
    [255, 176, 32],
    [46, 204, 143],
    [88, 120, 255],
    [236, 72, 153],
];

/// Fit a single line of text into `max_w` at the largest integer scale in `scales`.
fn fit_scale(text: &str, max_w: u32, scales: &[u32]) -> u32 {
    for &s in scales {
        if text_width(text, s) <= max_w { return s.max(1); }
    }
    *scales.last().unwrap_or(&1)
}

fn truncate_to_width(text: &str, max_w: u32, scale: u32) -> String {
    let max_chars = (max_w / (6 * scale.max(1))) as usize;
    if max_chars == 0 { return String::new(); }
    let mut out: String = text.chars().take(max_chars).collect();
    while out.chars().count() > 1 && text_width(&out, scale) > max_w {
        out.pop();
    }
    out
}

/// Render the slate image as RGB8 pixels (`width * height * 3` bytes).
pub fn slate_rgb(width: u32, height: u32, title: &str, subtitle: &str, seed: u64) -> Vec<u8> {
    let w = width.clamp(64, 1920);
    let h = height.clamp(36, 1920);
    let mut c = Canvas::new(w, h);
    let wf = w as f32;
    let hf = h as f32;

    // Vertical navy -> plum gradient.
    for y in 0..h as i32 {
        let t = y as f32 / (hf - 1.0).max(1.0);
        let r = 10.0 + 26.0 * t;
        let g = 15.0 + 9.0 * t;
        let b = 30.0 + 28.0 * t;
        for x in 0..w as i32 {
            c.set(x, y, [r.round() as u8, g.round() as u8, b.round() as u8]);
        }
    }

    // Diagonal accent bands picked from the palette by the seed.
    let band_w = (wf * 0.11).max(8.0) as i32;
    let band_count = 6usize;
    for i in 0..band_count {
        let idx = ((seed >> (i * 8)) as usize + i * 2) % PALETTE.len();
        let color = PALETTE[idx];
        let base_x = (wf * (0.08 + 0.16 * i as f32)) as i32 - (h as f32 * 0.35) as i32;
        let alpha = if i % 2 == 0 { 0.16 } else { 0.09 };
        for yy in 0..h as i32 {
            let slant = ((h as i32 - yy) as f32 * 0.45) as i32;
            let x0 = base_x + slant;
            c.blend_rect(x0, yy, band_w, 1, color, alpha);
        }
    }

    // Subtle grid.
    let grid_step = (w / 20).max(16) as i32;
    let mut gx = 0;
    while gx < w as i32 {
        for yy in 0..h as i32 {
            c.blend(gx, yy, [255, 255, 255], 0.035);
        }
        gx += grid_step;
    }
    let mut gy = 0;
    while gy < h as i32 {
        for xx in 0..w as i32 {
            c.blend(xx, gy, [255, 255, 255], 0.035);
        }
        gy += grid_step;
    }

    let pad = ((wf * 0.06).round() as i32).max(10);
    let top_scale = ((w as f32 / 420.0).round() as i32).clamp(1, 3);
    let bar_h = ((hf * 0.055).round() as i32).max(4);

    // Header: brand mark + label.
    let mut hx = pad;
    let mark_s = (top_scale + 1).max(2);
    let mark_top = pad / 2 + 2;
    // Upward chevron mark (three blocks) + dot.
    for i in 0..mark_s {
        c.fill_rect(hx + i * mark_s / 2, mark_top + (mark_s - i) * 2, mark_s / 2 + 1, mark_s / 2 + 1, PALETTE[0]);
        c.fill_rect(hx + (mark_s * 2) - i * mark_s / 2, mark_top + (mark_s - i) * 2, mark_s / 2 + 1, mark_s / 2 + 1, PALETTE[0]);
    }
    c.fill_rect(hx + mark_s, mark_top + mark_s * 2 + 2, mark_s + 1, mark_s / 2 + 1, [255, 255, 255]);
    hx += mark_s * 3 + top_scale * 5;
    let header = "OPENSTAGE  SNAPSHOT";
    c.text(hx, mark_top + 2, top_scale, header, [232, 238, 248]);
    let hash = format!("{:08X}", (seed ^ (seed >> 32)) as u32);
    let hash_w = text_width(&hash, top_scale as u32) as i32;
    c.text((w as i32 - pad - hash_w).max(hx), mark_top + 2, top_scale, &hash, [255, 210, 122]);

    // Accent rule under header.
    let rule_y = mark_top + 7 * top_scale + top_scale * 3 + 4;
    if rule_y < (h as i32) - bar_h - 4 {
        let rule_w = w as i32 - pad * 2;
        c.fill_rect(pad, rule_y, rule_w, 2, [255, 90, 54]);
        c.fill_rect(pad, rule_y, rule_w / 3, 2, [255, 176, 32]);
    }

    // Title block centred vertically between rule and footer.
    let footer_top = h as i32 - bar_h - pad / 2;
    let region_top = rule_y + 6;
    let region_h = (footer_top - region_top).max(8);
    let title_clean: String = if title.trim().is_empty() { "UNTITLED DOCUMENT".to_string() } else { title.trim().to_string() };
    let max_text_w = (w - 2 * pad as u32).max(16);
    let t_scale = fit_scale(&title_clean, max_text_w, &[12, 10, 8, 6, 5, 4, 3, 2, 1]);
    let t_scale = t_scale.min(((region_h as f32 * 0.34) / 7.0).max(1.0) as u32);
    let title_line = truncate_to_width(&title_clean, max_text_w, t_scale);
    let t_w = text_width(&title_line, t_scale) as i32;
    let t_h = 7 * t_scale as i32;
    let sub_scale = fit_scale(subtitle, max_text_w, &[4, 3, 2, 1]).min((t_scale / 2).max(1));
    let sub_line = truncate_to_width(subtitle, max_text_w, sub_scale);
    let s_h = 7 * sub_scale as i32;
    let gap = (region_h as f32 * 0.08).max(6.0) as i32;
    let total = t_h + gap + s_h;
    let start_y = region_top + ((region_h - total) / 2).max(0);
    c.blend_rect((w as i32 - t_w) / 2 - 6, start_y - 4, t_w + 12, t_h + 8, [5, 8, 14], 0.35);
    c.text((w as i32 - t_w) / 2, start_y, t_scale as i32, &title_line, [255, 255, 255]);
    if !sub_line.is_empty() {
        c.text((w as i32 - text_width(&sub_line, sub_scale) as i32) / 2, start_y + t_h + gap, sub_scale as i32, &sub_line, [255, 210, 122]);
    }

    // Bottom accent bar built from palette blocks seeded by the hash.
    let mut x = 0;
    let mut i = 0usize;
    while x < w as i32 {
        let seg_w = ((w as f32 * 0.09) as i32 + (((seed >> ((i * 5) % 48)) & 7) as i32) * (w as i32 / 160).max(1)).max(4);
        let color = PALETTE[((seed >> ((i * 7) % 48)) as usize + i) % PALETTE.len()];
        c.fill_rect(x, footer_top, seg_w, bar_h, color);
        x += seg_w;
        i += 1;
    }
    c.px
}

// ---------- PNG encoding (RGB8, stored deflate blocks) ----------

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encode RGB8 pixels as a PNG file (bit depth 8, colour type 2).
pub fn encode_png(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    assert_eq!(rgb.len(), width as usize * height as usize * 3, "rgb buffer size mismatch");
    // Raw scanlines with filter byte 0.
    let mut raw = Vec::with_capacity((width as usize * 3 + 1) * height as usize);
    for row in 0..height as usize {
        raw.push(0u8);
        let start = row * width as usize * 3;
        raw.extend_from_slice(&rgb[start..start + width as usize * 3]);
    }
    // zlib stream: header + stored deflate blocks + adler32.
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    z.push(0x78);
    z.push(0x01);
    let mut offset = 0usize;
    loop {
        let remaining = raw.len() - offset;
        let len = remaining.min(65535);
        let last = offset + len == raw.len();
        z.push(if last { 0x01 } else { 0x00 });
        z.extend_from_slice(&(len as u16).to_le_bytes());
        z.extend_from_slice(&(!(len as u16)).to_le_bytes());
        z.extend_from_slice(&raw[offset..offset + len]);
        offset += len;
        if last { break; }
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = Vec::with_capacity(z.len() + 64);
    out.extend_from_slice(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(&mut out, b"IDAT", &z);
    push_chunk(&mut out, b"IEND", &[]);
    out
}

/// Render a slate PNG for `title` / `subtitle`.
pub fn slate_png(width: u32, height: u32, title: &str, subtitle: &str, seed: u64) -> Vec<u8> {
    let rgb = slate_rgb(width, height, title, subtitle, seed);
    encode_png(width, height, &rgb)
}

/// Fit `(width, height)` into `max_dim` (longest side) keeping the aspect ratio.
pub fn fit_snapshot_size(width: u32, height: u32, max_dim: u32) -> (u32, u32) {
    let w = width.max(16);
    let h = height.max(9);
    let longest = w.max(h);
    if longest <= max_dim { return (w, h); }
    let scale = max_dim as f64 / longest as f64;
    (((w as f64 * scale).round() as u32).max(16), ((h as f64 * scale).round() as u32).max(9))
}

/// Write a generated slate PNG named `file_name` into `dir` (created when missing).
/// Returns the written path and the byte length. `file_name` must be a bare file name.
pub fn write_snapshot(
    dir: &str,
    file_name: &str,
    title: &str,
    subtitle: &str,
    seed: u64,
    width: u32,
    height: u32,
) -> Result<(PathBuf, usize), String> {
    let dir = dir.trim();
    if dir.is_empty() {
        return Err("snapshots_dir is empty".into());
    }
    let name = Path::new(file_name);
    if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") || name.file_name().is_none() {
        return Err(format!("invalid snapshot file name '{file_name}'"));
    }
    let dir_path = PathBuf::from(dir);
    std::fs::create_dir_all(&dir_path)
        .map_err(|e| format!("cannot create snapshots directory {}: {e}", dir_path.display()))?;
    let path = dir_path.join(file_name);
    let png = slate_png(width, height, title, subtitle, seed);
    std::fs::write(&path, &png).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok((path, png.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_chunks(png: &[u8]) -> Vec<(String, Vec<u8>)> {
        assert_eq!(&png[..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut pos = 8;
        let mut chunks = Vec::new();
        while pos + 12 <= png.len() {
            let len = u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
            let kind = String::from_utf8(png[pos + 4..pos + 8].to_vec()).unwrap();
            let data = png[pos + 8..pos + 8 + len].to_vec();
            let crc_at = pos + 8 + len;
            let crc = u32::from_be_bytes([png[crc_at], png[crc_at + 1], png[crc_at + 2], png[crc_at + 3]]);
            assert_eq!(crc, crc32(&png[pos + 4..crc_at]), "crc mismatch for chunk {kind}");
            chunks.push((kind, data));
            pos = crc_at + 4;
        }
        assert_eq!(pos, png.len(), "trailing bytes after IEND");
        chunks
    }

    #[test]
    fn checksums_known_vectors() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_has_valid_structure_and_dimensions() {
        let png = slate_png(160, 90, "Demo Night", "T=0.000S", 0x1234_5678_9ABC_DEF0);
        let chunks = read_chunks(&png);
        let kinds: Vec<&str> = chunks.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(kinds, vec!["IHDR", "IDAT", "IEND"]);
        let ihdr = &chunks[0].1;
        assert_eq!(&ihdr[0..4], &160u32.to_be_bytes());
        assert_eq!(&ihdr[4..8], &90u32.to_be_bytes());
        assert_eq!(&ihdr[8..13], &[8, 2, 0, 0, 0]);
        // zlib header + adler at the end
        let z = &chunks[1].1;
        assert_eq!(&z[0..2], &[0x78, 0x01]);
        assert_eq!(z.len(), 2 + 5 + (160 * 3 + 1) * 90 + 4);
        // deterministic
        assert_eq!(png, slate_png(160, 90, "Demo Night", "T=0.000S", 0x1234_5678_9ABC_DEF0));
        // different seed changes pixels / bytes
        assert_ne!(png, slate_png(160, 90, "Demo Night", "T=0.000S", 0x0FED_CBA9_8765_4321));
    }

    #[test]
    fn multi_block_stored_deflate() {
        // 200x120 RGB raw = 200*3+1=601 bytes/row * 120 = 72120 bytes -> 2 stored blocks
        let rgb = vec![0x55u8; 200 * 120 * 3];
        let png = encode_png(200, 120, &rgb);
        let chunks = read_chunks(&png);
        let z = &chunks[1].1;
        // header 2 + (5 + 65535) + (5 + (72120-65535)) + adler 4
        assert_eq!(z.len(), 2 + 5 + 65535 + 5 + (72120 - 65535) + 4);
        assert_eq!(z[2], 0x00, "first block is not final");
        assert_eq!(z[2 + 5 + 65535], 0x01, "second block is final");
    }

    #[test]
    fn slate_drawing_produces_varied_pixels_and_text() {
        let rgb = slate_rgb(320, 180, "Live Show 01", "T=1.500S", 42);
        assert_eq!(rgb.len(), 320 * 180 * 3);
        // not a flat image
        let first = &rgb[0..3];
        assert!(rgb.chunks(3).any(|p| p != first));
        assert_eq!(text_width("AB", 2), (2 * 6 - 1) * 2);
        assert_eq!(fit_snapshot_size(1920, 1080, 640), (640, 360));
        assert_eq!(fit_snapshot_size(1080, 1920, 640), (360, 640));
        assert_eq!(fit_snapshot_size(320, 180, 640), (320, 180));
    }

    #[test]
    fn write_snapshot_creates_directory_and_file() {
        let dir = std::env::temp_dir().join(format!("openstage_snapshot_unit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (path, len) = write_snapshot(dir.to_str().unwrap(), "live_001.png", "Demo", "T=0.000S", 7, 320, 180).unwrap();
        assert!(path.is_file());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), len);
        read_chunks(&bytes);
        // traversal / empty dir rejected
        assert!(write_snapshot("", "a.png", "t", "s", 1, 160, 90).is_err());
        assert!(write_snapshot(dir.to_str().unwrap(), "../escape.png", "t", "s", 1, 160, 90).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
