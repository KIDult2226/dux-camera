//! BGRA8888 -> NV12 (BT.709 limited range) conversion for the Iris encoder.

pub fn bgra_to_nv12(bgra: &[u8], src_width: usize, src_height: usize) -> (usize, usize, Vec<u8>) {
    let width = src_width & !1;
    let height = src_height & !1;
    let stride = src_width * 4;
    let y_len = width * height;
    let uv_len = width * height / 2;
    let mut out = vec![0u8; y_len + uv_len];
    if width == 0 || height == 0 || bgra.len() < stride * src_height {
        return (width, height, out);
    }
    let (y_plane, uv_plane) = out.split_at_mut(y_len);
    let mut y = 0usize;
    let mut uv = 0usize;
    let mut row = 0usize;
    while row < height {
        let row0 = &bgra[row * stride..row * stride + width * 4];
        let row1 = &bgra[(row + 1) * stride..(row + 1) * stride + width * 4];
        let mut col = 0usize;
        while col < width {
            let o0 = col * 4;
            let o1 = (col + 1) * 4;
            let (b00, g00, r00) = (row0[o0] as i32, row0[o0 + 1] as i32, row0[o0 + 2] as i32);
            let (b01, g01, r01) = (row0[o1] as i32, row0[o1 + 1] as i32, row0[o1 + 2] as i32);
            let (b10, g10, r10) = (row1[o0] as i32, row1[o0 + 1] as i32, row1[o0 + 2] as i32);
            let (b11, g11, r11) = (row1[o1] as i32, row1[o1 + 1] as i32, row1[o1 + 2] as i32);

            y_plane[y + col] =
                clamp_u8(((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16);
            y_plane[y + col + 1] =
                clamp_u8(((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16);
            y_plane[y + width + col] =
                clamp_u8(((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16);
            y_plane[y + width + col + 1] =
                clamp_u8(((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16);

            let r = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b = (b00 + b01 + b10 + b11 + 2) >> 2;
            uv_plane[uv] = clamp_u8(((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128);
            uv_plane[uv + 1] = clamp_u8(((112 * r - 102 * g - 10 * b + 128) >> 8) + 128);
            uv += 2;
            col += 2;
        }
        y += width * 2;
        row += 2;
    }
    (width, height, out)
}

#[inline]
fn clamp_u8(value: i32) -> u8 {
    value.clamp(0, 255) as u8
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
}
