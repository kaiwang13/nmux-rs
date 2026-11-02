//! A faint picture behind a session, `watermark.js`: the time in large figures, and under it the date, the time zone and
//! the session's name. It is drawn by tinting the background of empty cells only, so text always stands in front of it,
//! and they stay empty: copying gives nothing. What this decides is where those cells are: a picture is a list of runs of
//! cells, by row, not yet known to be empty.

use nmux_wire::Colors;

/// Large figures, 5 by 7. A pixel is two cells wide, because a cell is about twice as tall as it is wide.
const LARGE: &[(char, [&str; 7])] = &[
    ('0', ["01110", "10001", "10011", "10101", "11001", "10001", "01110"]),
    ('1', ["00100", "01100", "00100", "00100", "00100", "00100", "01110"]),
    ('2', ["01110", "10001", "00001", "00010", "00100", "01000", "11111"]),
    ('3', ["11111", "00010", "00100", "00010", "00001", "10001", "01110"]),
    ('4', ["00010", "00110", "01010", "10010", "11111", "00010", "00010"]),
    ('5', ["11111", "10000", "11110", "00001", "00001", "10001", "01110"]),
    ('6', ["00110", "01000", "10000", "11110", "10001", "10001", "01110"]),
    ('7', ["11111", "00001", "00010", "00100", "01000", "01000", "01000"]),
    ('8', ["01110", "10001", "10001", "01110", "10001", "10001", "01110"]),
    ('9', ["01110", "10001", "10001", "01111", "00001", "00010", "01100"]),
    (':', ["0", "0", "1", "0", "1", "0", "0"]),
];

/// Small letters and figures, 3 by 5.
const SMALL: &[(char, [&str; 5])] = &[
    ('A', ["010", "101", "111", "101", "101"]),
    ('B', ["110", "101", "110", "101", "110"]),
    ('C', ["011", "100", "100", "100", "011"]),
    ('D', ["110", "101", "101", "101", "110"]),
    ('E', ["111", "100", "110", "100", "111"]),
    ('F', ["111", "100", "110", "100", "100"]),
    ('G', ["011", "100", "101", "101", "011"]),
    ('H', ["101", "101", "111", "101", "101"]),
    ('I', ["111", "010", "010", "010", "111"]),
    ('J', ["001", "001", "001", "101", "010"]),
    ('K', ["101", "101", "110", "101", "101"]),
    ('L', ["100", "100", "100", "100", "111"]),
    ('M', ["101", "111", "111", "101", "101"]),
    ('N', ["110", "101", "101", "101", "101"]),
    ('O', ["010", "101", "101", "101", "010"]),
    ('P', ["110", "101", "110", "100", "100"]),
    ('Q', ["010", "101", "101", "110", "011"]),
    ('R', ["110", "101", "110", "101", "101"]),
    ('S', ["011", "100", "010", "001", "110"]),
    ('T', ["111", "010", "010", "010", "010"]),
    ('U', ["101", "101", "101", "101", "111"]),
    ('V', ["101", "101", "101", "101", "010"]),
    ('W', ["101", "101", "111", "111", "101"]),
    ('X', ["101", "101", "010", "101", "101"]),
    ('Y', ["101", "101", "010", "010", "010"]),
    ('Z', ["111", "001", "010", "100", "111"]),
    ('0', ["111", "101", "101", "101", "111"]),
    ('1', ["010", "110", "010", "010", "111"]),
    ('2', ["110", "001", "010", "100", "111"]),
    ('3', ["110", "001", "010", "001", "110"]),
    ('4', ["101", "101", "111", "001", "001"]),
    ('5', ["111", "100", "110", "001", "110"]),
    ('6', ["011", "100", "111", "101", "111"]),
    ('7', ["111", "001", "010", "010", "010"]),
    ('8', ["111", "101", "111", "101", "111"]),
    ('9', ["111", "101", "111", "001", "110"]),
    (' ', ["000", "000", "000", "000", "000"]),
    ('-', ["000", "000", "111", "000", "000"]),
    ('.', ["000", "000", "000", "000", "010"]),
    ('/', ["001", "001", "010", "100", "100"]),
    (':', ["000", "010", "000", "010", "000"]),
    ('+', ["000", "010", "111", "010", "000"]),
    ('_', ["000", "000", "000", "000", "111"]),
    ('?', ["110", "001", "010", "000", "010"]),
];

const PIXEL: usize = 2;
const MARGIN: usize = 2;
const GAP_ROWS: usize = 1;

/// Cells on one row, from a column, not yet known to be empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// The row, 0-based.
    pub row: usize,
    /// The first column, 0-based.
    pub col: usize,
    /// How many.
    pub len: usize,
}

/// What the picture says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    /// In large figures: `HH:MM`.
    pub time: String,
    /// Under it: `Mon 2 Nov`.
    pub date: String,
    /// Under that: the time zone and the session's name.
    pub detail: String,
}

/// A glyph of a font, the one for its capital, `?`, or `:`, in that order.
fn glyph<const N: usize>(font: &[(char, [&'static str; N])], ch: char) -> Option<[&'static str; N]> {
    let find = |c: char| font.iter().find(|(k, _)| *k == c).map(|(_, g)| *g);
    find(ch).or_else(|| ch.to_uppercase().next().and_then(find)).or_else(|| find('?')).or_else(|| find(':'))
}

/// A line of the picture as rows of pixels, `'0'` and `'1'`, a pixel of space between glyphs.
fn rasterize<const N: usize>(text: &str, font: &[(char, [&'static str; N])]) -> Vec<String> {
    let glyphs: Vec<[&str; N]> = text.chars().filter_map(|c| glyph(font, c)).collect();
    if glyphs.is_empty() {
        return Vec::new();
    }
    (0..N).map(|y| glyphs.iter().map(|g| g[y]).collect::<Vec<_>>().join("0")).collect()
}

/// Where the picture goes on a screen this size: against the right edge, in the lower part, and only the lines that fit.
/// Lines that do not fit are left out from the end, so the time is the last thing to go.
pub fn picture(text: &Text, cols: usize, rows: usize) -> Vec<Run> {
    let lines = [rasterize(&text.time, LARGE), rasterize(&text.date, SMALL), rasterize(&text.detail, SMALL)];
    let mut fitting: Vec<&Vec<String>> = Vec::new();
    let mut height = 0;
    for l in &lines {
        let extra = l.len() + if fitting.is_empty() { 0 } else { GAP_ROWS };
        if l.is_empty() || l[0].len() * PIXEL + MARGIN * 2 > cols || height + extra + MARGIN * 2 > rows {
            break;
        }
        fitting.push(l);
        height += extra;
    }
    let mut runs = Vec::new();
    if fitting.is_empty() {
        return runs;
    }
    let mut y = MARGIN.max(rows.saturating_sub(MARGIN + height + (rows - height) / 4));
    for l in fitting {
        let left = cols - MARGIN - l[0].len() * PIXEL;
        for bits in l {
            let mut at = 0;
            while let Some(start) = bits[at..].find('1').map(|i| i + at) {
                let end = bits[start..].find('0').map_or(bits.len(), |i| i + start);
                runs.push(Run { row: y, col: left + start * PIXEL, len: (end - start) * PIXEL });
                at = end;
            }
            y += 1;
        }
        y += GAP_ROWS;
    }
    runs
}

/// The colour of the tint: the terminal's background moved a little towards its foreground, so that it reads as faint on
/// a dark theme and a light one alike. `None` when either is not known: guessing would be visible. An SGR background.
pub fn tint(colors: Option<&Colors>, strength: f64) -> Option<String> {
    let parse = |c: Option<&str>| -> Option<[f64; 3]> {
        let rest = c?.strip_prefix("rgb:")?;
        let mut parts = rest.split('/');
        let mut out = [0.0; 3];
        for v in &mut out {
            let h = parts.next()?;
            if h.is_empty() || h.len() > 4 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let max = f64::from((1u32 << (4 * h.len())) - 1);
            *v = (f64::from(u32::from_str_radix(h, 16).ok()?) / max * 255.0).round();
        }
        parts.next().is_none().then_some(out)
    };
    let colors = colors?;
    let fg = parse(colors.fg.as_deref())?;
    let bg = parse(colors.bg.as_deref())?;
    let mix = |i: usize| (bg[i] + (fg[i] - bg[i]) * strength).round();
    Some(format!("48;2;{};{};{}", mix(0), mix(1), mix(2)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_figures_come_out_as_rows_of_pixels() {
        assert_eq!(rasterize("1", LARGE), LARGE[1].1.map(str::to_owned));
        assert_eq!(rasterize("12:34", LARGE)[0].len(), 5 * 4 + 1 + 4, "four figures, a colon, and a gap between each");
    }

    #[test]
    fn a_picture_fits_the_screen_or_the_parts_that_do_not_are_left_out_from_the_end() {
        let text = Text { time: "12:34".into(), date: "SUN 1 NOV".into(), detail: "PST API".into() };
        let wide = picture(&text, 120, 40);
        assert_ne!(wide, Vec::<Run>::new());
        assert!(wide.iter().all(|r| r.col + r.len <= 120 && r.row < 40));
        let short = picture(&text, 120, 12);
        let rows = |runs: &[Run]| {
            runs.iter().map(|r| r.row).max().unwrap_or(0) - runs.iter().map(|r| r.row).min().unwrap_or(0)
        };
        assert!(rows(&short) < 7, "only the time");
        assert_eq!(picture(&text, 30, 40), [], "nothing fits");
    }

    #[test]
    fn the_tint_is_the_background_moved_towards_the_foreground_and_nothing_without_both() {
        let colors = |fg: Option<&str>| Colors { fg: fg.map(str::to_owned), bg: Some("rgb:1e1e/1e1e/1e1e".into()) };
        assert_eq!(tint(Some(&colors(Some("rgb:cccc/cccc/cccc"))), 0.09).as_deref(), Some("48;2;46;46;46"));
        assert_eq!(tint(Some(&colors(None)), 0.09), None);
        assert_eq!(tint(Some(&colors(Some("red"))), 0.09), None);
    }
}
