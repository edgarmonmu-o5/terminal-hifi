//! Swatches for the desktop backdrop. Run once on the cover worker, never on
//! the render thread or the UI's telemetry path.
use image::RgbaImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Palette {
    pub primary: [u8; 3],
    pub secondary: [u8; 3],
}

#[derive(Default, Copy, Clone)]
struct Bin {
    sum: [u64; 3],
    weight: u64,
}

impl Bin {
    fn add(&mut self, rgb: [u8; 3], weight: u64) {
        self.weight += weight;
        for (sum, channel) in self.sum.iter_mut().zip(rgb) {
            *sum += weight * u64::from(channel);
        }
    }
    fn color(self) -> [u8; 3] {
        self.sum.map(|v| (v / self.weight.max(1)) as u8)
    }
}

const HUES: usize = 36;
pub(crate) fn extract(image: &RgbaImage) -> Option<Palette> {
    let mut bins = [Bin::default(); HUES];
    let mut neutral = Bin::default();
    let mut shadows = Bin::default();
    let mut total = 0;
    for &image::Rgba([r, g, b, a]) in image.pixels() {
        if a < 64 {
            continue;
        }
        let rgb = [r, g, b];
        let top = r.max(g).max(b);
        let chroma = top - r.min(g).min(b);
        total += u64::from(a);
        if top < 42 && chroma < 22 {
            shadows.add(rgb, u64::from(a));
        }
        if top < 30 || chroma < 18 || chroma < top / 8 {
            neutral.add(rgb, u64::from(a));
            continue;
        }
        let [rf, gf, bf] = rgb.map(f32::from);
        let delta = f32::from(chroma);
        let sector = if top == r {
            (gf - bf) / delta
        } else if top == g {
            2. + (bf - rf) / delta
        } else {
            4. + (rf - gf) / delta
        };
        let hue = ((sector * 6.).round() as i32).rem_euclid(HUES as i32) as usize;
        let weight = u64::from(a);
        // Overlapping windows keep nearby shades together, including reds
        // straddling the 0/360 degree boundary.
        for (offset, factor) in [(HUES - 2, 1), (HUES - 1, 3), (0, 4), (1, 3), (2, 1)] {
            bins[(hue + offset) % HUES].add(rgb, weight * factor);
        }
    }
    if total > 0 && shadows.weight * 2 > total {
        let dark = shadows.color();
        return Some(Palette {
            primary: dark,
            secondary: dark,
        });
    }
    let first = (0..HUES).max_by_key(|&i| bins[i].weight)?;
    if bins[first].weight <= neutral.weight * 2 {
        let gray = neutral.color();
        return (neutral.weight > 0).then_some(Palette {
            primary: gray,
            secondary: gray,
        });
    }
    let primary = bins[first].color();
    let secondary = (0..HUES)
        .filter(|&i| (5..=HUES - 5).contains(&i.abs_diff(first)))
        .max_by_key(|&i| bins[i].weight)
        .filter(|&i| bins[i].weight * 8 >= bins[first].weight)
        .map_or(primary, |i| bins[i].color());
    Some(Palette { primary, secondary })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn black_field_outweighs_bright_stripe() {
        let img = RgbaImage::from_fn(100, 10, |x, _| {
            Rgba(if x < 86 {
                [4, 4, 6, 255]
            } else {
                [255, 115, 0, 255]
            })
        });
        let p = extract(&img).unwrap();
        assert_eq!(p.primary, [4, 4, 6]);
        assert_eq!(p.secondary, p.primary);
    }

    #[test]
    fn border_and_highlights_do_not_turn_burgundy_into_brown() {
        let img = RgbaImage::from_fn(100, 20, |x, _| {
            Rgba(match x {
                0..=39 => [0, 0, 0, 255],
                40..=71 => [137, 33, 49, 255],
                72..=89 => [255, 225, 0, 255],
                _ => [255; 4],
            })
        });
        let colors = extract(&img).unwrap();
        assert_eq!(colors.primary, [137, 33, 49]);
        assert_eq!(colors.secondary, [255, 225, 0]);
    }

    #[test]
    fn same_hue_at_different_brightness_beats_one_bright_spot() {
        let img = RgbaImage::from_fn(100, 4, |x, _| {
            Rgba(match x {
                0..=35 => [12, 92, 38, 255],
                36..=69 => [35, 190, 77, 255],
                _ => [234, 20, 75, 255],
            })
        });
        let [r, g, b] = extract(&img).unwrap().primary;
        assert!(g > r * 2 && g > b * 2);
    }

    #[test]
    fn no_transparent_color_leak_and_grayscale_is_stable() {
        let mut img = RgbaImage::from_pixel(10, 10, Rgba([255, 25, 0, 0]));
        assert!(extract(&img).is_none());
        img.put_pixel(1, 1, Rgba([122, 122, 122, 255]));
        assert_eq!(extract(&img).unwrap().primary, [122; 3]);
    }
}
