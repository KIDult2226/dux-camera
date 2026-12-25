//! BGRA8888 -> NV12 (BT.709 limited range) conversion for the Iris encoder.

fn workers_for(rows: usize) -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    (*CORES.get_or_init(|| {
        std::thread::available_parallelism()
            .map_or(1, |count| count.get())
            .clamp(1, 4)
    }))
    .min(rows.max(1))
}

pub fn bgra_to_nv12(bgra: &[u8], src_width: usize, src_height: usize) -> (usize, usize, Vec<u8>) {
    let mut out = Vec::new();
    let (width, height) = bgra_to_nv12_into(bgra, src_width, src_height, &mut out);
    (width, height, out)
}

/// Converts into a caller-owned NV12 buffer, reusing its allocation between
/// frames (recording / preview-stock conversion).
pub fn bgra_to_nv12_into(
    bgra: &[u8],
    src_width: usize,
    src_height: usize,
    out: &mut Vec<u8>,
) -> (usize, usize) {
    let width = src_width & !1;
    let height = src_height & !1;
    let stride = src_width * 4;
    let y_len = width * height;
    let uv_len = width * height / 2;
    let need = y_len + uv_len;
    if out.len() != need {
        out.clear();
        out.resize(need, 0);
    }
    if width == 0 || height == 0 || bgra.len() < stride * src_height {
        return (width, height);
    }
    let pairs = height / 2;
    let count = workers_for(pairs);
    let chunk = pairs.div_ceil(count).max(1);
    let (y_plane, uv_plane) = out.split_at_mut(y_len);
    std::thread::scope(|scope| {
        for (index, (y_chunk, uv_chunk)) in y_plane
            .chunks_mut(chunk * 2 * width)
            .zip(uv_plane.chunks_mut(chunk * width))
            .enumerate()
        {
            let pair0 = index * chunk;
            scope.spawn(move || {
                for (local_pair, uv_row) in uv_chunk.chunks_mut(width).enumerate() {
                    let pair = pair0 + local_pair;
                    let y_pair = &mut y_chunk[local_pair * 2 * width..][..2 * width];
                    let (y_top, y_bottom) = y_pair.split_at_mut(width);
                    let row = pair * 2;
                    let row0 = &bgra[row * stride..row * stride + width * 4];
                    let row1 = &bgra[(row + 1) * stride..(row + 1) * stride + width * 4];
                    let mut col = 0usize;
                    while col < width {
                        let o0 = col * 4;
                        let o1 = (col + 1) * 4;
                        let (b00, g00, r00) =
                            (row0[o0] as i32, row0[o0 + 1] as i32, row0[o0 + 2] as i32);
                        let (b01, g01, r01) =
                            (row0[o1] as i32, row0[o1 + 1] as i32, row0[o1 + 2] as i32);
                        let (b10, g10, r10) =
                            (row1[o0] as i32, row1[o0 + 1] as i32, row1[o0 + 2] as i32);
                        let (b11, g11, r11) =
                            (row1[o1] as i32, row1[o1 + 1] as i32, row1[o1 + 2] as i32);

                        y_top[col] =
                            clamp_u8(((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16);
                        y_top[col + 1] =
                            clamp_u8(((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16);
                        y_bottom[col] =
                            clamp_u8(((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16);
                        y_bottom[col + 1] =
                            clamp_u8(((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16);

                        let r = (r00 + r01 + r10 + r11 + 2) >> 2;
                        let g = (g00 + g01 + g10 + g11 + 2) >> 2;
                        let b = (b00 + b01 + b10 + b11 + 2) >> 2;
                        uv_row[col] =
                            clamp_u8(((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128);
                        uv_row[col + 1] =
                            clamp_u8(((112 * r - 102 * g - 10 * b + 128) >> 8) + 128);
                        col += 2;
                    }
                }
            });
        }
    });
    (width, height)
}

/// NV12 (BT.709 limited range) -> BGRA8888, matching `bgra_to_nv12`.
/// Odd source dimensions are cropped to even; output stride is `width`.
pub fn nv12_to_bgra(nv12: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; width * height * 4];
    nv12_to_bgra_into(nv12, width, height, &mut out);
    out
}

/// NV12 (BT.709 limited range) -> BGRA8888 into a caller-owned slice,
/// avoiding a full-frame allocation for live stock filter/bokeh.
pub fn nv12_to_bgra_into(nv12: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let need = width * height * 4;
    if out.len() < need {
        return;
    }
    out[..need].chunks_exact_mut(4).for_each(|px| px[3] = 255);
    let even_w = width & !1;
    let even_h = height & !1;
    if even_w == 0 || even_h == 0 {
        return;
    }
    let y_len = even_w * even_h;
    let uv_len = y_len / 2;
    if nv12.len() < y_len + uv_len {
        return;
    }
    let (y_plane, uv_plane) = nv12.split_at(y_len);
    let uv_stride = even_w;
    for y in 0..even_h {
        let yrow = &y_plane[y * even_w..y * even_w + even_w];
        let uvrow = &uv_plane[(y / 2) * uv_stride..(y / 2) * uv_stride + uv_stride];
        let orow = y * width * 4;
        for x in 0..even_w {
            let c = yrow[x] as i32 - 16;
            let d = uvrow[(x & !1)] as i32 - 128;
            let e = uvrow[(x & !1) + 1] as i32 - 128;
            let r = ((298 * c + 459 * e + 128) >> 8).clamp(0, 255) as u8;
            let g = ((298 * c - 55 * d - 136 * e + 128) >> 8).clamp(0, 255) as u8;
            let b = ((298 * c + 541 * d + 128) >> 8).clamp(0, 255) as u8;
            let o = orow + x * 4;
            out[o] = b;
            out[o + 1] = g;
            out[o + 2] = r;
        }
    }
}

#[inline]
fn clamp_u8(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}


/// BGRA8888 -> NV21 (BT.601 limited range), matching the stock Meishe beauty
/// effect frame format (`pixelFormat=NV21`, `isRec601=true`, limited range).
pub fn bgra_to_nv21_bt601(bgra: &[u8], src_width: usize, src_height: usize) -> (usize, usize, Vec<u8>) {
    let mut out = Vec::new();
    let (width, height) = bgra_to_nv21_bt601_into(bgra, src_width, src_height, &mut out);
    (width, height, out)
}

/// Converts BGRA8888 to BT.601 limited-range NV21 into a caller-owned buffer,
/// reusing the allocation between frames.
pub fn bgra_to_nv21_bt601_into(
    bgra: &[u8],
    src_width: usize,
    src_height: usize,
    out: &mut Vec<u8>,
) -> (usize, usize) {
    let width = src_width & !1;
    let height = src_height & !1;
    let stride = src_width * 4;
    let y_len = width * height;
    let uv_len = width * height / 2;
    let need = y_len + uv_len;
    if out.len() != need {
        out.clear();
        out.resize(need, 0);
    }
    if width == 0 || height == 0 || bgra.len() < stride * src_height {
        return (width, height);
    }
    let pairs = height / 2;
    let count = workers_for(pairs);
    let chunk = pairs.div_ceil(count).max(1);
    let (y_plane, uv_plane) = out.split_at_mut(y_len);
    std::thread::scope(|scope| {
        for (index, (y_chunk, uv_chunk)) in y_plane
            .chunks_mut(chunk * 2 * width)
            .zip(uv_plane.chunks_mut(chunk * width))
            .enumerate()
        {
            let pair0 = index * chunk;
            scope.spawn(move || {
                for (local_pair, uv_row) in uv_chunk.chunks_mut(width).enumerate() {
                    let pair = pair0 + local_pair;
                    let y_pair = &mut y_chunk[local_pair * 2 * width..][..2 * width];
                    let (y_top, y_bottom) = y_pair.split_at_mut(width);
                    let row = pair * 2;
                    let row0 = &bgra[row * stride..row * stride + width * 4];
                    let row1 = &bgra[(row + 1) * stride..(row + 1) * stride + width * 4];
                    let mut col = 0usize;
                    while col < width {
                        let o0 = col * 4;
                        let o1 = (col + 1) * 4;
                        let (b00, g00, r00) =
                            (row0[o0] as i32, row0[o0 + 1] as i32, row0[o0 + 2] as i32);
                        let (b01, g01, r01) =
                            (row0[o1] as i32, row0[o1 + 1] as i32, row0[o1 + 2] as i32);
                        let (b10, g10, r10) =
                            (row1[o0] as i32, row1[o0 + 1] as i32, row1[o0 + 2] as i32);
                        let (b11, g11, r11) =
                            (row1[o1] as i32, row1[o1 + 1] as i32, row1[o1 + 2] as i32);
                        y_top[col] =
                            clamp_u8(((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16);
                        y_top[col + 1] =
                            clamp_u8(((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16);
                        y_bottom[col] =
                            clamp_u8(((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16);
                        y_bottom[col + 1] =
                            clamp_u8(((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16);
                        let r = (r00 + r01 + r10 + r11 + 2) >> 2;
                        let g = (g00 + g01 + g10 + g11 + 2) >> 2;
                        let b = (b00 + b01 + b10 + b11 + 2) >> 2;
                        let u = clamp_u8(((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128);
                        let v = clamp_u8(((112 * r - 94 * g - 18 * b + 128) >> 8) + 128);
                        uv_row[col] = v;
                        uv_row[col + 1] = u;
                        col += 2;
                    }
                }
            });
        }
    });
    (width, height)
}

/// NV21 (BT.601 limited range) -> BGRA8888.
pub fn nv21_to_bgra_bt601(nv21: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; width * height * 4];
    nv21_to_bgra_bt601_into(nv21, width, height, &mut out);
    out
}

/// NV21 (BT.601 limited range) -> BGRA8888 into a caller-owned buffer.
pub fn nv21_to_bgra_bt601_into(nv21: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let need = width * height * 4;
    if out.len() < need {
        return;
    }
    out[..need].chunks_exact_mut(4).for_each(|px| px[3] = 255);
    let even_w = width & !1;
    let even_h = height & !1;
    if even_w == 0 || even_h == 0 {
        return;
    }
    let y_len = even_w * even_h;
    if nv21.len() < y_len + y_len / 2 {
        return;
    }
    let (y_plane, vu_plane) = nv21.split_at(y_len);
    let vu_stride = even_w;
    let count = workers_for(even_h);
    let chunk = even_h.div_ceil(count).max(1);
    let row_bytes = width * 4;
    std::thread::scope(|scope| {
        for (index, out_chunk) in out[..need].chunks_mut(chunk * row_bytes).enumerate() {
            let y0 = index * chunk;
            scope.spawn(move || {
                for (local_y, row) in out_chunk.chunks_mut(row_bytes).enumerate() {
                    let y = y0 + local_y;
                    let yrow = &y_plane[y * even_w..y * even_w + even_w];
                    let vurow = &vu_plane[(y / 2) * vu_stride..(y / 2) * vu_stride + vu_stride];
                    for x in 0..even_w {
                        let c = (yrow[x] as i32 - 16) * 298;
                        let v = vurow[x & !1] as i32 - 128;
                        let u = vurow[(x & !1) + 1] as i32 - 128;
                        let r = ((c + 409 * v + 128) >> 8).clamp(0, 255) as u8;
                        let g = ((c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
                        let b = ((c + 516 * u + 128) >> 8).clamp(0, 255) as u8;
                        let o = x * 4;
                        row[o] = b;
                        row[o + 1] = g;
                        row[o + 2] = r;
                        row[o + 3] = 255;
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_black_white_and_gray() {
        let width = 4;
        let height = 2;
        let mut bgra = vec![0u8; width * height * 4];
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let (w, h, nv12) = bgra_to_nv12(&bgra, width, height);
        assert_eq!((w, h), (4, 2));
        assert_eq!(nv12.len(), width * height * 3 / 2);
        assert!(nv12[..8].iter().all(|&y| y == 16));
        assert!(nv12[8..].iter().all(|&uv| uv == 128));

        for px in bgra.chunks_exact_mut(4) {
            px[0] = 255;
            px[1] = 255;
            px[2] = 255;
        }
        let (_, _, nv12) = bgra_to_nv12(&bgra, width, height);
        assert!(nv12[..8].iter().all(|&y| y == 235));
        assert!(nv12[8..].iter().all(|&uv| uv == 128));
    }

    #[test]
    fn crops_odd_dimensions() {
        let (w, h, nv12) = bgra_to_nv12(&vec![0u8; 5 * 3 * 4], 5, 3);
        assert_eq!((w, h), (4, 2));
        assert_eq!(nv12.len(), 4 * 2 * 3 / 2);
    }

    #[test]
    fn nv12_bgra_roundtrip_preserves_color() {
        let width = 8;
        let height = 4;
        let mut bgra = vec![0u8; width * height * 4];
        for (i, px) in bgra.chunks_exact_mut(4).enumerate() {
            let x = i % width;
            let y = i / width;
            let bx = x / 2;
            let by = y / 2;
            px[0] = (bx * 27) as u8;
            px[1] = (by * 63) as u8;
            px[2] = ((bx + by) * 19) as u8;
            px[3] = 255;
        }
        let (_, _, nv12) = bgra_to_nv12(&bgra, width, height);
        let back = nv12_to_bgra(&nv12, width, height);
        assert_eq!(back.len(), bgra.len());
        for (a, b) in bgra.chunks_exact(4).zip(back.chunks_exact(4)) {
            assert!((a[0] as i32 - b[0] as i32).abs() <= 2);
            assert!((a[1] as i32 - b[1] as i32).abs() <= 2);
            assert!((a[2] as i32 - b[2] as i32).abs() <= 2);
            assert_eq!(b[3], 255);
        }
    }
}
