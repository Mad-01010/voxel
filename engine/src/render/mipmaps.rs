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

/// The alpha a pixel needs to be drawn: the shader discards anything below half.
/// Must match the cutoff in `shader.wgsl`.
pub const ALPHA_CUTOFF: u8 = 128;

/// The fraction of an image's pixels that survive the alpha cutoff.
///
/// * `image`: RGBA bytes, row by row.
/// * `scale`: Multiplies every alpha before comparing (1.0 to measure the image as is).
fn coverage(image: &[u8], scale: f32) -> f32 {
    let pixels = image.len() / 4;
    let kept = image
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] as f32 * scale >= ALPHA_CUTOFF as f32)
        .count();
    kept as f32 / pixels as f32
}

/// Scales a mip level's alpha so that the same fraction of its pixels survives the
/// cutoff as in the full-size image.
///
/// Averaging thin blades with the transparent pixels around them drops their alpha
/// below the cutoff, so without this, cutout textures (grass, leaves) thin out with
/// distance and vanish. Finds the alpha scale that restores `target` coverage by
/// binary search (coverage only grows as the scale does), then applies it, clamped
/// to 255.
///
/// * `level`: The mip level to adjust, RGBA bytes.
/// * `target`: The full-size image's coverage, from [`coverage`].
///
/// Returns the adjusted level. Colour is unchanged.
pub fn preserve_coverage(level: &[u8], target: f32) -> Vec<u8> {
    let (mut low, mut high) = (0.0f32, 4.0f32);
    for _ in 0..16 {
        let mid = (low + high) / 2.0;
        if coverage(level, mid) < target {
            low = mid;
        } else {
            high = mid;
        }
    }
    let scale = high;
    let mut out = level.to_vec();
    for p in out.as_chunks_mut::<4>().0 {
        p[3] = (p[3] as f32 * scale).round().min(255.0) as u8;
    }
    out
}

/// Builds every mip level of an image, by halving it repeatedly down to 1x1.
///
/// Each level is halved from the one before as it came out of [`downsample`]. For
/// images with any transparency (cutout textures), the levels handed back then have
/// their alpha rescaled with [`preserve_coverage`], so they keep the full-size image's
/// coverage. Fully opaque images are untouched.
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
    let mut raw = vec![level0.to_vec()];
    let mut s = size;
    while s > 1 {
        let next = downsample(raw.last().unwrap(), s);
        raw.push(next);
        s /= 2;
    }

    let cutout = level0.as_chunks::<4>().0.iter().any(|p| p[3] < 255);
    if !cutout {
        return raw;
    }
    let target = coverage(level0, 1.0);
    let mut levels = vec![raw[0].clone()];
    levels.extend(
        raw[1..]
            .iter()
            .map(|level| preserve_coverage(level, target)),
    );
    levels
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    /// A 16x16 image: opaque white on columns where `blade(x)`, transparent elsewhere.
    fn blades(blade: impl Fn(u32) -> bool) -> Vec<u8> {
        let mut img = Vec::new();
        for _y in 0..16 {
            for x in 0..16 {
                img.extend_from_slice(if blade(x) {
                    &[255, 255, 255, 255]
                } else {
                    &[0, 0, 0, 0]
                });
            }
        }
        img
    }

    #[test]
    fn thin_blades_never_vanish_down_the_chain() {
        // One-pixel blades every fourth column: a quarter covered. Plain averaging gives
        // the 4x4 level alpha 64 everywhere, under the cutoff: the grass would vanish.
        let img = blades(|x| x % 4 == 0);
        let plain = downsample(&downsample(&img, 16), 8);
        assert_eq!(coverage(&plain, 1.0), 0.0, "the problem this fixes");

        for (i, level) in mip_chain(&img, 16).iter().enumerate() {
            let c = coverage(level, 1.0);
            assert!(c >= 0.25, "level {i} covers only {c}");
        }
    }

    #[test]
    fn coverage_is_matched_when_alpha_varies() {
        // A soft-edged level: alphas from 0 to 255 in steps. Asking for 30% coverage keeps
        // close to 30% (it can only overshoot by the pixels that share an alpha value).
        let level: Vec<u8> = (0..64u32).flat_map(|i| [0, 0, 0, (i * 4) as u8]).collect();
        let out = preserve_coverage(&level, 0.3);
        let c = coverage(&out, 1.0);
        assert!((0.3..0.35).contains(&c), "{c}");
    }

    #[test]
    fn opaque_images_are_untouched() {
        let img = blades(|_| true);
        let chain = mip_chain(&img, 16);
        for level in &chain {
            assert!(level.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        }
    }

    #[test]
    fn preserve_coverage_only_touches_alpha() {
        let level = vec![10, 20, 30, 100, 40, 50, 60, 0];
        let out = preserve_coverage(&level, 0.5);
        assert_eq!(&out[0..3], &[10, 20, 30]);
        assert_eq!(&out[4..7], &[40, 50, 60]);
        assert!(out[3] >= ALPHA_CUTOFF, "the one visible pixel passes");
        assert_eq!(out[7], 0, "zero alpha stays zero");
    }
}
