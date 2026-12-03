//! Text found on a page, with where each glyph sits, for selection, search
//! and copying.

use atelier_raster::Point;

/// One shown glyph.
#[derive(Debug, Clone, PartialEq)]
pub struct TextGlyph {
    /// The text the glyph stands for; empty when the font gives no way to
    /// know.
    pub text: String,
    /// The glyph's box in default user space (PDF points, y up): bottom
    /// left, bottom right, top right, top left, along the baseline direction.
    pub quad: [Point; 4],
    /// Start and end of the glyph's advance along its baseline.
    pub baseline: (Point, Point),
    /// The font size in user space units.
    pub size: f64,
    pub font: String,
    /// Drawn with text render mode 3 (as OCR layers are), so not visible.
    pub invisible: bool,
}

/// The text of a page in content order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageText {
    pub glyphs: Vec<TextGlyph>,
}

impl PageText {
    /// The page's text as plain lines. Glyphs are kept in content order; a
    /// new line starts when the baseline moves off the current line, and a
    /// space is added at gaps wider than a fraction of the font size.
    pub fn plain_text(&self) -> String {
        self.plain_text_range(0, self.glyphs.len()).0
    }

    /// The plain text of glyphs `start..end`, and for each character of it
    /// the glyph it came from (`None` for spaces and line breaks added
    /// between glyphs).
    pub fn plain_text_range(&self, start: usize, end: usize) -> (String, Vec<Option<usize>>) {
        let mut out = String::new();
        let mut map = Vec::new();
        let mut prev: Option<&TextGlyph> = None;
        let end = end.min(self.glyphs.len());
        for (i, g) in self.glyphs.iter().enumerate().take(end).skip(start) {
            // Glyphs without text do not count, so a gap is measured across them.
            if g.text.is_empty() {
                continue;
            }
            if let Some(p) = prev {
                let dir = (p.baseline.1 - p.baseline.0).normalize();
                let dir = if dir.length() == 0.0 {
                    Point::new(1.0, 0.0)
                } else {
                    dir
                };
                let delta = g.baseline.0 - p.baseline.1;
                let along = delta.dot(dir);
                let across = delta.cross(dir).abs();
                let size = p.size.max(g.size).max(1e-6);
                if across > size * 0.5 || along < -size * 2.0 {
                    out.push('\n');
                    map.push(None);
                } else if along > size * 0.15 && !out.ends_with(' ') && !g.text.starts_with(' ') {
                    out.push(' ');
                    map.push(None);
                }
            }
            for c in g.text.chars() {
                out.push(c);
                map.push(Some(i));
            }
            prev = Some(g);
        }
        (out, map)
    }
}

/// Wraps text at measured widths, preserving explicit line breaks.
pub fn wrap_measured(text: &str, width: f64, w: impl Fn(&str) -> f64) -> Vec<String> {
    wrap_measured_ranges(text, width, w)
        .into_iter()
        .map(|range| text[range].trim_end().to_owned())
        .collect()
}

/// Wraps text at measured widths and returns byte ranges into the original text.
/// A range includes its trailing spaces so editors can position the caret there.
pub fn wrap_measured_ranges(
    text: &str,
    width: f64,
    w: impl Fn(&str) -> f64,
) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut offset = 0;
    loop {
        let tail = &text[offset..];
        let end = offset + tail.find(['\r', '\n']).unwrap_or(tail.len());
        let mut start = offset;
        let mut cursor = start;
        for word in text[offset..end].split_inclusive(' ') {
            let next = cursor + word.len();
            let trimmed = word.trim_end();
            if !trimmed.is_empty() && w(text[start..next].trim_end()) > width {
                if start < cursor {
                    lines.push(start..cursor);
                    start = cursor;
                }
                if w(trimmed) > width {
                    for (i, ch) in word.char_indices() {
                        let boundary = cursor + i;
                        if start < boundary
                            && w(text[start..boundary + ch.len_utf8()].trim_end()) > width
                        {
                            lines.push(start..boundary);
                            start = boundary;
                        }
                    }
                }
            }
            cursor = next;
        }
        lines.push(start..end);
        if end == text.len() {
            break;
        }
        offset = end
            + if text[end..].starts_with("\r\n") {
                2
            } else {
                1
            };
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(text: &str, x: f64, y: f64, w: f64) -> TextGlyph {
        let p = |x, y| Point::new(x, y);
        TextGlyph {
            text: text.into(),
            quad: [
                p(x, y - 2.0),
                p(x + w, y - 2.0),
                p(x + w, y + 8.0),
                p(x, y + 8.0),
            ],
            baseline: (p(x, y), p(x + w, y)),
            size: 10.0,
            font: "F".into(),
            invisible: false,
        }
    }

    #[test]
    fn plain_text_adds_spaces_and_lines() {
        let t = PageText {
            glyphs: vec![
                glyph("a", 0.0, 100.0, 5.0),
                glyph("b", 5.0, 100.0, 5.0),
                // An unmapped glyph in the gap does not hide the gap.
                glyph("", 10.0, 100.0, 3.0),
                glyph("c", 13.0, 100.0, 5.0),
                glyph("d", 0.0, 88.0, 5.0),
            ],
        };
        assert_eq!(t.plain_text(), "ab c\nd");
    }

    #[test]
    fn wrapping_retains_input_offsets_for_soft_wraps_and_crlf() {
        let text = "Aé  B\r\nC\r\n";
        let width = |line: &str| line.chars().count() as f64;
        let lines = wrap_measured_ranges(text, 2.0, width);
        assert_eq!(lines, [0..5, 5..6, 8..9, 11..11]);
        assert_eq!(wrap_measured(text, 2.0, width), ["Aé", "B", "C", ""]);
    }
}
