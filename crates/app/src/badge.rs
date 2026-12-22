//! The tray icon with the day's result in it. A tray icon is only 16 pixels wide on most
//! screens, so the digits are drawn on that grid instead of with a font.

use rust_decimal::{Decimal, RoundingStrategy};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// The icon is laid out on this many cells each way.
const GRID: usize = 16;
const ROWS: usize = 9;

/// The text colours of the light and the dark theme, as the taskbar shows through.
struct Colors {
    gain: [u8; 3],
    loss: [u8; 3],
    flat: [u8; 3],
}

const ON_LIGHT: Colors = Colors {
    gain: [0x12, 0x79, 0x4a],
    loss: [0xc6, 0x2f, 0x35],
    flat: [0x5d, 0x66, 0x77],
};
const ON_DARK: Colors = Colors {
    gain: [0x4c, 0xc3, 0x8a],
    loss: [0xff, 0x5c, 0x5c],
    flat: [0xb4, 0xbb, 0xc9],
};

/// A sign and at most two digits, such as `+0,4` or `-12`, from a fraction such as 0.0042.
fn text(fraction: Decimal) -> String {
    let round = |decimals| {
        (fraction * Decimal::ONE_HUNDRED)
            .round_dp_with_strategy(decimals, RoundingStrategy::MidpointAwayFromZero)
    };
    let tenths = round(1);
    let sign = match tenths {
        t if t.is_zero() => "",
        t if t.is_sign_negative() => "-",
        _ => "+",
    };
    let size = tenths.abs();
    if size < Decimal::TEN {
        format!("{sign}{size:.1}").replace('.', ",")
    } else {
        format!("{sign}{}", round(0).abs().min(Decimal::from(99)))
    }
}

/// The rows of a character, each a string of filled and empty cells.
fn glyph(c: char) -> [&'static str; ROWS] {
    match c {
        '0' => [
            "###", "#.#", "#.#", "#.#", "#.#", "#.#", "#.#", "#.#", "###",
        ],
        '1' => [
            ".#.", "##.", ".#.", ".#.", ".#.", ".#.", ".#.", ".#.", "###",
        ],
        '2' => [
            "###", "..#", "..#", "..#", "###", "#..", "#..", "#..", "###",
        ],
        '3' => [
            "###", "..#", "..#", "..#", "###", "..#", "..#", "..#", "###",
        ],
        '4' => [
            "#.#", "#.#", "#.#", "#.#", "###", "..#", "..#", "..#", "..#",
        ],
        '5' => [
            "###", "#..", "#..", "#..", "###", "..#", "..#", "..#", "###",
        ],
        '6' => [
            "###", "#..", "#..", "#..", "###", "#.#", "#.#", "#.#", "###",
        ],
        '7' => [
            "###", "..#", "..#", "..#", ".#.", ".#.", ".#.", ".#.", ".#.",
        ],
        '8' => [
            "###", "#.#", "#.#", "#.#", "###", "#.#", "#.#", "#.#", "###",
        ],
        '9' => [
            "###", "#.#", "#.#", "#.#", "###", "..#", "..#", "..#", "###",
        ],
        '+' => [
            "...", "...", "...", ".#.", "###", ".#.", "...", "...", "...",
        ],
        '-' => [
            "...", "...", "...", "...", "###", "...", "...", "...", "...",
        ],
        _ => [".", ".", ".", ".", ".", ".", ".", "#", "#"],
    }
}

/// Which cells are filled by the text, centred.
fn cells(text: &str) -> [[bool; GRID]; GRID] {
    let glyphs: Vec<_> = text.chars().map(glyph).collect();
    let width: usize = glyphs.iter().map(|g| g[0].len() + 1).sum::<usize>() - 1;
    let mut cells = [[false; GRID]; GRID];
    let mut left = (GRID - width) / 2;
    for glyph in glyphs {
        for (y, row) in glyph.iter().enumerate() {
            for (x, cell) in row.bytes().enumerate() {
                cells[(GRID - ROWS) / 2 + y][left + x] = cell == b'#';
            }
        }
        left += glyph[0].len() + 1;
    }
    cells
}

/// How much of pixel `(x, y)` is covered by cells for which `filled` holds, from 0 to 1.
fn coverage(x: u32, y: u32, size: u32, filled: impl Fn(usize, usize) -> bool) -> f32 {
    let scale = GRID as f32 / size as f32;
    let overlap = |pixel: u32, cell: usize| {
        let (start, end) = (pixel as f32 * scale, (pixel + 1) as f32 * scale);
        (end.min(cell as f32 + 1.0) - start.max(cell as f32)).max(0.0) / scale
    };
    let mut sum = 0.0;
    for row in 0..GRID {
        for column in 0..GRID {
            if filled(column, row) {
                sum += overlap(x, column) * overlap(y, row);
            }
        }
    }
    sum
}

/// The day's return, given as a fraction, as coloured text on a transparent square of `size`
/// pixels.
pub fn day_result(fraction: Decimal, size: u32, dark_taskbar: bool) -> Image {
    let text = text(fraction);
    let colors = if dark_taskbar { ON_DARK } else { ON_LIGHT };
    let [r, g, b] = match text.as_bytes()[0] {
        b'+' => colors.gain,
        b'-' => colors.loss,
        _ => colors.flat,
    };
    let cells = cells(&text);
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(size, size);
    for (i, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % size, i as u32 / size);
        let ink = coverage(x, y, size, |column, row| cells[row][column]);
        *pixel = Rgba8Pixel::new(r, g, b, (ink * 255.0).round() as u8);
    }
    Image::from_rgba8(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn the_text_fits_the_icon() {
        for (fraction, expected) in [
            (dec!(0.0042), "+0,4"),
            (dec!(-0.0125), "-1,3"),
            (dec!(0.0004), "0,0"),
            (dec!(-0.0004), "0,0"),
            (dec!(0), "0,0"),
            (dec!(0.0996), "+10"),
            (dec!(-0.124), "-12"),
            (dec!(3), "+99"),
        ] {
            assert_eq!(text(fraction), expected);
            // out of bounds would panic
            cells(expected);
        }
    }

    #[test]
    fn only_the_text_is_filled() {
        let seen = |fraction, size, dark| {
            let image = day_result(fraction, size, dark).to_rgba8().unwrap();
            assert_eq!(image.width(), size);
            // the edges above and below the text are empty
            let row = size as usize;
            let pixels = image.as_slice();
            assert!(pixels[..row].iter().all(|p| p.a == 0));
            assert!(pixels[pixels.len() - row..].iter().all(|p| p.a == 0));
            let p = pixels.iter().max_by_key(|p| p.a).unwrap();
            [p.r, p.g, p.b, p.a]
        };
        assert_eq!(seen(dec!(0.01), 16, false), [0x12, 0x79, 0x4a, 255]);
        assert_eq!(seen(dec!(-0.01), 20, false), [0xc6, 0x2f, 0x35, 255]);
        assert_eq!(seen(dec!(0.01), 24, true), [0x4c, 0xc3, 0x8a, 255]);
        assert_eq!(seen(dec!(-0.01), 32, true), [0xff, 0x5c, 0x5c, 255]);
    }
}
