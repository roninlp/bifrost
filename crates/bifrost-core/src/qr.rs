//! Pure-Rust QR encoding (sharing) and decoding (scanning from images/screenshots).
//!
//! Encoding uses `qrcodegen`; decoding uses `rqrr` over an `image`-decoded luma buffer.
//! Both are dependency-light and work headless. The UI renders the module matrix through
//! Rune's RGBA `Pixels` image primitive (or a plain SVG string for exports/tests).

use qrcodegen::{QrCode, QrCodeEcc};

/// Maximum input bytes accepted for image decoding (guards against giant files).
pub const MAX_QR_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// A generated QR module matrix (row-major, `true` = dark module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn get(&self, x: usize, y: usize) -> bool {
        if x >= self.size || y >= self.size {
            return false;
        }
        self.modules.get(y * self.size + x).copied().unwrap_or(false)
    }

    /// Total pixel size including the quiet zone for a given module scale.
    pub fn pixel_size(&self, scale: u32, quiet: u32) -> u32 {
        let scale = scale.max(1);
        let quiet = quiet.max(0);
        (self.size as u32)
            .saturating_add(quiet.saturating_mul(2))
            .saturating_mul(scale)
    }

    /// Render straight-alpha sRGB RGBA8 (rows top first) with a quiet zone.
    pub fn render_rgba(
        &self,
        scale: u32,
        quiet: u32,
        dark: [u8; 3],
        light: [u8; 3],
    ) -> (u32, u32, Vec<u8>) {
        let scale = scale.max(1);
        let quiet = quiet.max(0);
        let cells = self.size as u32 + quiet * 2;
        let dim = cells.saturating_mul(scale);
        let mut rgba = Vec::with_capacity((dim as usize).saturating_mul(dim as usize).saturating_mul(4));
        for py in 0..dim {
            let cy = py / scale;
            for px in 0..dim {
                let cx = px / scale;
                let inside = cx >= quiet
                    && cy >= quiet
                    && (cx - quiet) < self.size as u32
                    && (cy - quiet) < self.size as u32;
                let is_dark = inside && self.get((cx - quiet) as usize, (cy - quiet) as usize);
                let c = if is_dark { dark } else { light };
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        (dim, dim, rgba)
    }

    /// Render a minimal SVG document (useful for tests / saving).
    pub fn render_svg(&self, scale: u32, quiet: u32, dark: &str, light: &str) -> String {
        let scale = scale.max(1);
        let quiet = quiet.max(0);
        let dim = self.pixel_size(scale, quiet);
        let mut out = String::new();
        out.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{dim}\" height=\"{dim}\" viewBox=\"0 0 {dim} {dim}\" shape-rendering=\"crispEdges\">"
        ));
        out.push_str(&format!(
            "<rect width=\"{dim}\" height=\"{dim}\" fill=\"{light}\"/><path fill=\"{dark}\" d=\""
        ));
        let off = quiet as usize;
        for y in 0..self.size {
            for x in 0..self.size {
                if self.get(x, y) {
                    let px = (x + off) as u32 * scale;
                    let py = (y + off) as u32 * scale;
                    out.push_str(&format!("M{px} {py}h{scale}v{scale}h-{scale}z"));
                }
            }
        }
        out.push_str("\"/></svg>");
        out
    }

    /// Encode the matrix as a PNG image (RGBA8).
    pub fn render_png(&self, scale: u32, quiet: u32) -> Result<Vec<u8>, String> {
        let (w, h, rgba) = self.render_rgba(scale, quiet, [0, 0, 0], [255, 255, 255]);
        let mut out = Vec::new();
        {
            let encoder = image::codecs::png::PngEncoder::new(&mut out);
            image::ImageEncoder::write_image(
                encoder,
                &rgba,
                w,
                h,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("PNG encode failed: {e}"))?;
        }
        Ok(out)
    }
}

/// Encode `text` as a Medium error-correction QR code.
pub fn encode_text(text: &str) -> Result<QrMatrix, String> {
    if text.is_empty() {
        return Err("Nothing to encode in a QR code".to_string());
    }
    let code = QrCode::encode_text(text, QrCodeEcc::Medium)
        .map_err(|_| format!("Text is too long for a QR code ({} bytes)", text.len()))?;
    let size = code.size() as usize;
    let mut modules = Vec::with_capacity(size * size);
    for y in 0..size as i32 {
        for x in 0..size as i32 {
            modules.push(code.get_module(x, y));
        }
    }
    Ok(QrMatrix { size, modules })
}

fn decode_gray(gray: image::GrayImage) -> Vec<String> {
    let (w, h) = gray.dimensions();
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(
        w as usize,
        h as usize,
        |x, y| gray.get_pixel(x as u32, y as u32)[0],
    );
    let grids = prepared.detect_grids();
    let mut out: Vec<String> = Vec::new();
    for grid in grids {
        if let Ok((_meta, content)) = grid.decode()
            && !content.is_empty()
            && !out.iter().any(|existing| existing == &content)
        {
            out.push(content);
        }
    }
    out
}

fn limit_dimensions(mut img: image::GrayImage) -> image::GrayImage {
    const MAX_DIM: u32 = 2048;
    let (w, h) = img.dimensions();
    if w <= MAX_DIM && h <= MAX_DIM {
        return img;
    }
    let ratio = (MAX_DIM as f32 / w.max(h) as f32).min(1.0);
    let nw = ((w as f32 * ratio).round() as u32).max(1);
    let nh = ((h as f32 * ratio).round() as u32).max(1);
    img = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle);
    img
}

/// Decode QR codes from raw RGBA pixels.
pub fn decode_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<String>, String> {
    if width == 0 || height == 0 {
        return Err("Image is empty".to_string());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "Image dimensions are too large".to_string())?;
    if rgba.len() < expected {
        return Err("RGBA buffer is smaller than the image dimensions".to_string());
    }
    let mut gray = image::GrayImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) as usize) * 4;
            let r = rgba[i] as f32;
            let g = rgba[i + 1] as f32;
            let b = rgba[i + 2] as f32;
            let a = rgba[i + 3] as f32 / 255.0;
            // Composite over white so transparent screenshots stay readable.
            let luma = ((0.299 * r + 0.587 * g + 0.114 * b) * a + 255.0 * (1.0 - a)).round();
            gray.put_pixel(x, y, image::Luma([luma.clamp(0.0, 255.0) as u8]));
        }
    }
    let gray = limit_dimensions(gray);
    let found = decode_gray(gray);
    if found.is_empty() {
        Err("No QR code found in image".to_string())
    } else {
        Ok(found)
    }
}

/// Decode QR codes from encoded image bytes (PNG, JPEG, GIF, WebP, BMP).
pub fn decode_image_bytes(bytes: &[u8]) -> Result<Vec<String>, String> {
    if bytes.is_empty() {
        return Err("Image file is empty".to_string());
    }
    if bytes.len() > MAX_QR_IMAGE_BYTES {
        return Err(format!(
            "Image is too large ({} bytes; limit {MAX_QR_IMAGE_BYTES})",
            bytes.len()
        ));
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format().map_err(|e| format!("Unsupported image: {e}"))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| format!("Unsupported image: {e}"))?;
    let gray = img.to_luma8();
    let gray = limit_dimensions(gray);
    let found = decode_gray(gray);
    if found.is_empty() {
        Err("No QR code found in image".to_string())
    } else {
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_render_png_decode_roundtrip() {
        let text = "vless://11111111-2222-3333-4444-555555555555@node.example.net:443?encryption=none&security=tls&type=tcp#Demo%20Node";
        let matrix = encode_text(text).unwrap();
        assert!(matrix.size >= 21);
        assert!(matrix.get(0, 0));
        let (w, h, rgba) = matrix.render_rgba(6, 4, [0, 0, 0], [255, 255, 255]);
        assert_eq!(w, h);
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        let decoded = decode_rgba(w, h, &rgba).unwrap();
        assert_eq!(decoded, vec![text.to_string()]);

        let png = matrix.render_png(6, 4).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        let decoded_png = decode_image_bytes(&png).unwrap();
        assert_eq!(decoded_png, vec![text.to_string()]);
    }

    #[test]
    fn svg_is_well_formed_and_contains_modules() {
        let matrix = encode_text("https://subs.example.net/api/v1/subscribe?token=demo").unwrap();
        let svg = matrix.render_svg(4, 2, "#000", "#fff");
        assert!(svg.starts_with("<svg"));
        assert!(svg.ends_with("</svg>"));
        assert!(svg.contains("<rect"));
        assert!(svg.contains("M"));
    }

    #[test]
    fn rejects_empty_and_non_qr_images() {
        assert!(encode_text("").is_err());
        let (w, h, rgba) = (8u32, 8u32, vec![255u8; 8 * 8 * 4]);
        assert!(decode_rgba(w, h, &rgba).is_err());
        assert!(decode_image_bytes(b"not an image").is_err());
        assert!(decode_rgba(0, 0, &[]).is_err());
    }
}
