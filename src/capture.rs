//! Screen-capture helpers (wlr-screencopy): shared-memory buffers and pixel-format
//! conversion to RGBA8.
use anyhow::{anyhow, Result};
use memmap2::{MmapMut, MmapOptions};
use rustix::fs::{ftruncate, memfd_create, MemfdFlags};
use std::os::fd::OwnedFd;
use wayland_client::protocol::wl_shm;

pub struct ShmBuf {
    pub fd: OwnedFd,
    pub map: MmapMut,
}

pub fn alloc(size: usize) -> Result<ShmBuf> {
    let fd = memfd_create("glassdock-capture", MemfdFlags::CLOEXEC)?;
    ftruncate(&fd, size as u64)?;
    let map = unsafe { MmapOptions::new().len(size).map_mut(&fd) }.map_err(|e| anyhow!("mmap: {e}"))?;
    Ok(ShmBuf { fd, map })
}

/// Converts the contents of a shm buffer to RGBA8 (alpha = 255), top row first.
pub fn to_rgba(fmt: wl_shm::Format, w: usize, h: usize, stride: usize, data: &[u8], y_invert: bool) -> Option<Vec<u8>> {
    if data.len() < stride * h {
        return None;
    }
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let src_y = if y_invert { h - 1 - y } else { y };
        let row = &data[src_y * stride..src_y * stride + w * 4];
        let dst = &mut out[y * w * 4..(y + 1) * w * 4];
        match fmt {
            wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888 => {
                for x in 0..w {
                    dst[x * 4] = row[x * 4 + 2];
                    dst[x * 4 + 1] = row[x * 4 + 1];
                    dst[x * 4 + 2] = row[x * 4];
                }
            }
            wl_shm::Format::Abgr8888 | wl_shm::Format::Xbgr8888 => {
                for x in 0..w {
                    dst[x * 4] = row[x * 4];
                    dst[x * 4 + 1] = row[x * 4 + 1];
                    dst[x * 4 + 2] = row[x * 4 + 2];
                }
            }
            wl_shm::Format::Xrgb2101010 | wl_shm::Format::Argb2101010 => {
                for x in 0..w {
                    let v = u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]);
                    dst[x * 4] = ((v >> 22) & 0xff) as u8;
                    dst[x * 4 + 1] = ((v >> 12) & 0xff) as u8;
                    dst[x * 4 + 2] = ((v >> 2) & 0xff) as u8;
                }
            }
            wl_shm::Format::Xbgr2101010 | wl_shm::Format::Abgr2101010 => {
                for x in 0..w {
                    let v = u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]);
                    dst[x * 4] = ((v >> 2) & 0xff) as u8;
                    dst[x * 4 + 1] = ((v >> 12) & 0xff) as u8;
                    dst[x * 4 + 2] = ((v >> 22) & 0xff) as u8;
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Mean luminance (0..1) of the lower part of the image (the panel area), subsampled.
pub fn mean_luma(rgba: &[u8], w: usize, h: usize) -> f32 {
    let y0 = (h as f32 * 0.40) as usize;
    let mut sum = 0.0f64;
    let mut n = 0u64;
    let mut y = y0;
    while y < h {
        let mut x = 0;
        while x < w {
            let i = (y * w + x) * 4;
            sum += 0.2126 * rgba[i] as f64 + 0.7152 * rgba[i + 1] as f64 + 0.0722 * rgba[i + 2] as f64;
            n += 1;
            x += 4;
        }
        y += 4;
    }
    if n == 0 {
        0.3
    } else {
        (sum / n as f64 / 255.0) as f32
    }
}

/// Decodes one pixel at `x` into opaque `[r, g, b, 255]`. `hyprland_toplevel_export` can export
/// XRGB client buffers as ARGB8888 with zeroed alpha bytes, so RGB is always treated as opaque.
#[inline]
fn decode_px(fmt: wl_shm::Format, row: &[u8], x: usize) -> Option<[u8; 4]> {
    let i = x * 4;
    Some(match fmt {
        wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888 => [row[i + 2], row[i + 1], row[i], 255],
        wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888 => [row[i], row[i + 1], row[i + 2], 255],
        wl_shm::Format::Xrgb2101010 | wl_shm::Format::Argb2101010 => {
            let v = u32::from_le_bytes([row[i], row[i + 1], row[i + 2], row[i + 3]]);
            [
                ((v >> 22) & 0xff) as u8,
                ((v >> 12) & 0xff) as u8,
                ((v >> 2) & 0xff) as u8,
                255,
            ]
        }
        wl_shm::Format::Xbgr2101010 | wl_shm::Format::Abgr2101010 => {
            let v = u32::from_le_bytes([row[i], row[i + 1], row[i + 2], row[i + 3]]);
            [
                ((v >> 2) & 0xff) as u8,
                ((v >> 12) & 0xff) as u8,
                ((v >> 22) & 0xff) as u8,
                255,
            ]
        }
        _ => return None,
    })
}

/// Converts and downscales a window capture buffer into RGBA8 (alpha = 255, at most `max_side` px
/// on its longer edge).
pub fn to_rgba_thumbnail(
    fmt: wl_shm::Format,
    w: usize,
    h: usize,
    stride: usize,
    data: &[u8],
    y_invert: bool,
    max_side: usize,
) -> Option<(Vec<u8>, i32, i32)> {
    if w == 0 || h == 0 || max_side == 0 || stride < w * 4 || data.len() < stride * h {
        return None;
    }
    decode_px(fmt, &data[..w * 4], 0)?;

    let (tw, th) = if w <= max_side && h <= max_side {
        (w, h)
    } else if w >= h {
        (
            max_side,
            ((h as f64 * max_side as f64 / w as f64).round() as usize).max(1),
        )
    } else {
        (
            ((w as f64 * max_side as f64 / h as f64).round() as usize).max(1),
            max_side,
        )
    };

    let mut out = vec![255u8; tw * th * 4];
    for oy in 0..th {
        let sy0 = oy * h / th;
        let sy1 = ((oy + 1) * h).div_ceil(th).min(h).max(sy0 + 1);
        let step_y = ((sy1 - sy0) / 4).max(1);
        for ox in 0..tw {
            let sx0 = ox * w / tw;
            let sx1 = ((ox + 1) * w).div_ceil(tw).min(w).max(sx0 + 1);
            let step_x = ((sx1 - sx0) / 4).max(1);
            let mut acc = [0u32; 3];
            let mut n = 0u32;
            let mut sy = sy0;
            while sy < sy1 {
                let raw_y = if y_invert { h - 1 - sy } else { sy };
                let row = &data[raw_y * stride..raw_y * stride + w * 4];
                let mut sx = sx0;
                while sx < sx1 {
                    if let Some(p) = decode_px(fmt, row, sx) {
                        acc[0] += p[0] as u32;
                        acc[1] += p[1] as u32;
                        acc[2] += p[2] as u32;
                        n += 1;
                    }
                    sx += step_x;
                }
                sy += step_y;
            }
            let d = n.max(1);
            let di = (oy * tw + ox) * 4;
            out[di] = ((acc[0] + d / 2) / d) as u8;
            out[di + 1] = ((acc[1] + d / 2) / d) as u8;
            out[di + 2] = ((acc[2] + d / 2) / d) as u8;
        }
    }
    Some((out, tw as i32, th as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_downscales_and_keeps_aspect() {
        let (w, h) = (800, 400);
        let mut raw = vec![0u8; w * h * 4];
        for px in raw.chunks_exact_mut(4) {
            // Argb8888 with zeroed alpha (as XRGB surfaces can export): still opaque RGB.
            px.copy_from_slice(&[40, 120, 220, 0]);
        }
        let (rgba, tw, th) = to_rgba_thumbnail(wl_shm::Format::Argb8888, w, h, w * 4, &raw, false, 200).unwrap();
        assert_eq!((tw, th), (200, 100));
        assert_eq!(&rgba[..4], &[220, 120, 40, 255]);
    }

    #[test]
    fn thumbnail_flips_y_when_requested() {
        let (w, h) = (4, 2);
        let mut raw = vec![0u8; w * h * 4];
        for x in 0..w {
            raw[x * 4..x * 4 + 4].copy_from_slice(&[0, 0, 10, 255]);
            raw[(w + x) * 4..(w + x) * 4 + 4].copy_from_slice(&[0, 0, 200, 255]);
        }
        let (rgba, _, _) = to_rgba_thumbnail(wl_shm::Format::Xrgb8888, w, h, w * 4, &raw, true, 200).unwrap();
        assert_eq!(rgba[0], 200, "bottom row becomes top row when y_invert is true");
        assert_eq!(rgba[w * 4], 10);
    }
}
