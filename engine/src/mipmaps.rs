//! Mip chain generation. Pure functions on RGBA8 byte buffers: no wgpu, no image crate.
//!
//! Input convention: colour is sRGB-encoded, alpha is straight (not premultiplied)
//! and linear. That's what a PNG decodes to.

/// Converts one sRGB-encoded colour byte to linear light.
///
/// The standard sRGB curve: a short straight segment near black and a power curve
/// above it.
///
/// * `v`: The encoded channel value, 0..=255.
///
/// Returns the linear intensity, from 0.0 to 1.0.
fn srgb_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts linear light to one sRGB-encoded colour byte. The inverse of
/// [`srgb_to_linear`].
///
/// * `l`: The linear intensity. Values outside 0.0..=1.0 are clamped.
///
/// Returns the encoded channel value, rounded to the nearest byte.
fn linear_to_srgb(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

/// Halves an RGBA8 image.
///
/// Each output pixel is the average of a 2x2 block of input pixels, done in LINEAR
/// light and weighted by alpha. Averaging the sRGB bytes directly would darken
/// the result, and counting transparent pixels' colour would bleed it in, so both
/// are avoided. Alpha itself is a plain average.
///
/// * `src`: The image, as RGBA bytes row by row, `size * size * 4` of them.
/// * `size`: The image's width and height in pixels (it must be square).
///
/// Returns the half-size image in the same layout, `size / 2` pixels on a side.
///
/// # Panics
///
/// Panics if `size` is odd or less than 2, or if `src` isn't `size * size * 4`
/// bytes long.
pub fn downsample(src: &[u8], size: u32) -> Vec<u8> {
    assert!(
        size >= 2 && size.is_multiple_of(2),
        "can only halve an even size"
    );
    assert_eq!(src.len(), (size * size * 4) as usize);

    let out_size = size / 2;
    let mut out = Vec::with_capacity((out_size * out_size * 4) as usize);

    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [src[i], src[i + 1], src[i + 2], src[i + 3]]
    };

    for y in 0..out_size {
        for x in 0..out_size {
            let block = [
                pixel(2 * x, 2 * y),
                pixel(2 * x + 1, 2 * y),
                pixel(2 * x, 2 * y + 1),
                pixel(2 * x + 1, 2 * y + 1),
            ];

            // Trap 1: average in linear light, not in the sRGB bytes.
            // Trap 2: weight each pixel's colour by its alpha, so transparent
            //         pixels (whose colour is meaningless) don't contribute.
            let mut weighted = [0.0f32; 3];
            let mut alpha_sum = 0.0f32;
            for p in block {
                let a = p[3] as f32 / 255.0;
                for c in 0..3 {
                    weighted[c] += srgb_to_linear(p[c]) * a;
                }
                alpha_sum += a;
            }

            if alpha_sum > 0.0 {
                #[allow(clippy::needless_range_loop)]
                for c in 0..3 {
                    out.push(linear_to_srgb(weighted[c] / alpha_sum));
                }
            } else {
                // Fully transparent block: no colour information exists.
                out.extend_from_slice(&[0, 0, 0]);
            }
            // Alpha itself is a plain average.
            out.push((alpha_sum / 4.0 * 255.0).round() as u8);
        }
    }
    out
}

/// Builds every mip level of an image, by halving it repeatedly down to 1x1.
///
/// * `level0`: The full-size image, as RGBA bytes row by row.
/// * `size`: The image's width and height in pixels. Must be a power of two, so
///   that every level halves evenly.
///
/// Returns the levels, largest first: for a 16x16 image, 16, 8, 4, 2, 1. The first
/// is a copy of `level0`.
///
/// # Panics
///
/// Panics if `size` isn't a power of two, or if `level0` isn't `size * size * 4`
/// bytes long (see [`downsample`]).
pub fn mip_chain(level0: &[u8], size: u32) -> Vec<Vec<u8>> {
    assert!(
        size.is_power_of_two(),
        "mip chain size {size} isn't a power of two"
    );
    assert_eq!(level0.len(), (size * size * 4) as usize);
    let mut levels = vec![level0.to_vec()];
    let mut s = size;
    while s > 1 {
        let next = downsample(levels.last().unwrap(), s);
        levels.push(next);
        s /= 2;
    }
    levels
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::catch_unwind;

    fn image_2x2(p: [[u8; 4]; 4]) -> Vec<u8> {
        p.iter().flatten().copied().collect()
    }

    /// A square image where every pixel is `colour`.
    fn flat(size: u32, colour: [u8; 4]) -> Vec<u8> {
        colour.repeat((size * size) as usize)
    }

    fn pixel(img: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        img[i..i + 4].try_into().unwrap()
    }

    // ---- the sRGB curve ----

    #[test]
    fn srgb_round_trips_for_every_byte() {
        for v in 0..=255u8 {
            assert_eq!(linear_to_srgb(srgb_to_linear(v)), v);
        }
    }

    #[test]
    fn srgb_curve_ends_at_0_and_1_and_only_rises() {
        assert_eq!(srgb_to_linear(0), 0.0);
        assert_eq!(srgb_to_linear(255), 1.0);
        for v in 0..255u8 {
            assert!(srgb_to_linear(v + 1) > srgb_to_linear(v), "at {v}");
        }
    }

    #[test]
    fn linear_to_srgb_clamps_out_of_range_light() {
        assert_eq!(linear_to_srgb(-0.5), 0);
        assert_eq!(linear_to_srgb(1.5), 255);
    }

    // ---- downsample ----

    #[test]
    fn flat_colour_stays_the_same() {
        let img = image_2x2([[200, 100, 50, 255]; 4]);
        assert_eq!(downsample(&img, 2), vec![200, 100, 50, 255]);
    }

    #[test]
    fn black_and_white_average_to_188_not_127() {
        // Half the light, in linear terms, is about 188 in sRGB bytes.
        // Averaging the raw bytes would give 127: visibly too dark.
        let img = image_2x2([
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 255],
        ]);
        let out = downsample(&img, 2);
        assert!((187..=188).contains(&out[0]), "got {}", out[0]);
    }

    #[test]
    fn transparent_pixels_do_not_darken_the_colour() {
        // Two opaque red pixels and two transparent black ones.
        let img = image_2x2([
            [255, 0, 0, 255],
            [0, 0, 0, 0],
            [255, 0, 0, 255],
            [0, 0, 0, 0],
        ]);
        let out = downsample(&img, 2);
        assert_eq!(&out[0..3], &[255, 0, 0]); // still pure red, not dark red
        assert!((127..=128).contains(&out[3])); // half covered
    }

    #[test]
    fn partly_transparent_pixels_count_in_proportion_to_their_alpha() {
        // Opaque red and one-third-opaque blue: red carries 3/4 of the weight.
        let img = image_2x2([
            [255, 0, 0, 255],
            [0, 0, 255, 85],
            [0, 0, 0, 0],
            [0, 0, 0, 0],
        ]);
        let out = downsample(&img, 2);
        assert_eq!(out[0], linear_to_srgb(0.75));
        assert_eq!(out[1], 0);
        assert_eq!(out[2], linear_to_srgb(0.25));
    }

    #[test]
    fn alpha_is_averaged_as_is_not_through_the_srgb_curve() {
        let img = image_2x2([[0, 0, 0, 255], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]]);
        assert_eq!(downsample(&img, 2)[3], 64); // 255 / 4, rounded
    }

    #[test]
    fn fully_transparent_block_stays_transparent() {
        let img = image_2x2([[9, 9, 9, 0]; 4]);
        assert_eq!(downsample(&img, 2), vec![0, 0, 0, 0]);
    }

    #[test]
    fn downsample_halves_each_side() {
        let img = vec![128u8; 16 * 16 * 4];
        assert_eq!(downsample(&img, 16).len(), 8 * 8 * 4);
    }

    #[test]
    fn each_output_pixel_comes_from_its_own_2x2_block() {
        // A 4x4 image in four 2x2 quadrants of different colours. Every other test
        // uses a flat or a 2x2 image, where a row/column mix-up can't show.
        let colours = [
            [255, 0, 0, 255],   // top left
            [0, 255, 0, 255],   // top right
            [0, 0, 255, 255],   // bottom left
            [255, 255, 0, 255], // bottom right
        ];
        let mut img = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                img.extend_from_slice(&colours[(y / 2) * 2 + x / 2]);
            }
        }
        let out = downsample(&img, 4);
        for (i, colour) in colours.iter().enumerate() {
            let (x, y) = (i as u32 % 2, i as u32 / 2);
            assert_eq!(pixel(&out, 2, x, y), *colour, "output pixel ({x}, {y})");
        }
    }

    #[test]
    fn downsample_refuses_sizes_it_cannot_halve() {
        for size in [0, 1, 3, 5] {
            let img = vec![0u8; (size * size * 4) as usize];
            assert!(
                catch_unwind(|| downsample(&img, size)).is_err(),
                "size {size}"
            );
        }
    }

    #[test]
    #[should_panic]
    fn downsample_refuses_a_buffer_of_the_wrong_length() {
        downsample(&[0u8; 4 * 4 * 4 - 1], 4);
    }

    // ---- mip_chain ----

    #[test]
    fn a_16x16_chain_has_five_levels_down_to_one_pixel() {
        let chain = mip_chain(&vec![128u8; 16 * 16 * 4], 16);
        let sizes: Vec<usize> = chain.iter().map(|l| l.len() / 4).collect();
        assert_eq!(sizes, vec![256, 64, 16, 4, 1]);
    }

    #[test]
    fn the_first_level_is_the_original_and_each_next_one_halves_the_last() {
        let mut level0 = flat(8, [10, 20, 30, 255]);
        level0[0] = 250; // something to tell the levels apart
        let chain = mip_chain(&level0, 8);
        assert_eq!(chain[0], level0);
        let mut size = 8;
        for pair in chain.windows(2) {
            assert_eq!(pair[1], downsample(&pair[0], size));
            size /= 2;
        }
    }

    #[test]
    fn a_flat_image_stays_flat_all_the_way_down() {
        let colour = [200, 100, 50, 255];
        let chain = mip_chain(&flat(16, colour), 16);
        assert_eq!(chain.last().unwrap(), &colour.to_vec());
    }

    #[test]
    fn a_1x1_image_is_its_own_chain() {
        assert_eq!(mip_chain(&[1, 2, 3, 4], 1), vec![vec![1, 2, 3, 4]]);
    }

    #[test]
    fn mip_chain_refuses_sizes_that_are_not_powers_of_two() {
        for size in [0, 6, 12] {
            let img = vec![0u8; (size * size * 4) as usize];
            assert!(
                catch_unwind(|| mip_chain(&img, size)).is_err(),
                "size {size}"
            );
        }
    }

    #[test]
    #[should_panic]
    fn mip_chain_refuses_a_buffer_of_the_wrong_length() {
        mip_chain(&[0u8; 8], 1);
    }
}
