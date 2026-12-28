//! Selection uses byte ranges into the original OCR text, in reading order.
//! All geometry is in image pixels, independent of screen position and DPI.
use super::*;
use std::ops::Range;

struct Row {
    bounds: LineBox,
    // UTF-8 boundary, x coordinate, including a final stop after the last glyph.
    stops: Vec<(usize, i32)>,
}

impl Row {
    fn span(&self) -> Range<usize> {
        self.stops[0].0..self.stops.last().unwrap().0
    }

    fn glyph(&self, x: i32) -> Range<usize> {
        let i = self
            .stops
            .partition_point(|&(_, px)| px <= x)
            .saturating_sub(1)
            .min(self.stops.len() - 2);
        self.stops[i].0..self.stops[i + 1].0
    }

    fn xpos(&self, byte: usize) -> i32 {
        self.stops[self.stops.partition_point(|&(offset, _)| offset < byte)].1
    }
}

pub(super) struct TextLayer {
    text: String,
    rows: Vec<Row>,
    anchor: Option<(i32, i32, Range<usize>)>,
    range: Option<Range<usize>>,
}

impl TextLayer {
    pub(super) unsafe fn new(text: &str, boxes: &[LineBox], font: HFONT) -> Self {
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, font);
        let mut rows = Vec::new();
        let mut offset = 0;
        for (line, &bounds) in text.split_inclusive('\n').zip(boxes) {
            let start = offset;
            offset += line.len();
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() || bounds.right <= bounds.left || bounds.bottom <= bounds.top {
                continue;
            }
            // RapidOCR returns line boxes. Fit the measured glyph advances to
            // each box so narrow Latin characters don't consume a full CJK cell.
            let wide: Vec<_> = line.encode_utf16().collect();
            let mut widths = vec![0; wide.len()];
            let mut size: SIZE = zeroed();
            let measured = GetTextExtentExPointW(
                dc,
                wide.as_ptr(),
                wide.len() as i32,
                i32::MAX,
                null_mut(),
                widths.as_mut_ptr(),
                &mut size,
            ) != 0
                && size.cx > 0;
            let total = if measured {
                size.cx
            } else {
                line.chars().count() as i32
            };
            let mut stops = vec![(start, bounds.left)];
            let mut units = 0;
            for (i, (byte, c)) in line.char_indices().enumerate() {
                units += c.len_utf16();
                let advance = if measured {
                    widths[units - 1]
                } else {
                    i as i32 + 1
                };
                let x = bounds.left
                    + ((bounds.right - bounds.left) as i64 * advance as i64 / total as i64) as i32;
                let end = start + byte + c.len_utf8();
                if stops.len() > 1
                    && (matches!(c, '\u{0300}'..='\u{036f}' | '\u{fe00}'..='\u{fe0f}')
                        || x == stops.last().unwrap().1)
                {
                    *stops.last_mut().unwrap() = (end, x);
                } else {
                    stops.push((end, x));
                }
            }
            rows.push(Row { bounds, stops });
        }
        SelectObject(dc, old);
        DeleteDC(dc);
        Self {
            text: text.to_owned(),
            rows,
            anchor: None,
            range: None,
        }
    }

    fn nearest(&self, x: i32, y: i32, dragging: bool) -> Option<&Row> {
        self.rows
            .iter()
            .filter_map(|row| {
                let b = row.bounds;
                let dx = x.abs_diff(x.clamp(b.left, b.right));
                let dy = y.abs_diff(y.clamp(b.top, b.bottom));
                if !dragging && (dx > 5 || dy > 3) {
                    return None;
                }
                Some(((dy, dx, y.abs_diff((b.top + b.bottom) / 2)), row))
            })
            .min_by_key(|p| p.0)
            .map(|p| p.1)
    }

    pub(super) fn hit(&self, x: i32, y: i32) -> bool {
        self.nearest(x, y, false).is_some()
    }

    pub(super) fn start(&mut self, x: i32, y: i32) -> bool {
        self.range = None;
        self.anchor = self.nearest(x, y, false).map(|row| (x, y, row.glyph(x)));
        self.anchor.is_some()
    }

    pub(super) fn extend(&mut self, x: i32, y: i32) {
        let Some((sx, sy, from)) = &self.anchor else {
            return;
        };
        self.range = if sx.abs_diff(x) < 2 && sy.abs_diff(y) < 2 {
            None
        } else {
            self.nearest(x, y, true).map(|row| {
                let to = row.glyph(x);
                from.start.min(to.start)..from.end.max(to.end)
            })
        };
    }

    pub(super) fn finish(&mut self, x: i32, y: i32, canceled: bool) -> Option<String> {
        if canceled {
            self.range = None;
        } else {
            self.extend(x, y);
        }
        self.anchor = None;
        self.selected().map(str::to_owned)
    }

    pub(super) fn select_line(&mut self, x: i32, y: i32) -> Option<String> {
        self.range = self.nearest(x, y, false).map(Row::span);
        self.selected().map(str::to_owned)
    }

    pub(super) fn cancel_drag(&mut self) {
        if self.anchor.take().is_some() {
            self.range = None;
        }
    }

    pub(super) fn select_all(&mut self) {
        self.range = Some(0..self.text.len());
    }

    fn selected(&self) -> Option<&str> {
        self.range
            .clone()
            .map(|range| &self.text[range])
            .filter(|s| !s.trim().is_empty())
    }

    pub(super) fn copy_value(&self) -> &str {
        self.selected().unwrap_or(&self.text)
    }

    fn highlights(&self) -> impl Iterator<Item = RECT> + '_ {
        self.rows.iter().filter_map(|row| {
            let range = self.range.as_ref()?;
            let start = row.span().start.max(range.start);
            let end = row.span().end.min(range.end);
            (start < end).then(|| RECT {
                left: row.xpos(start),
                right: row.xpos(end),
                top: row.bounds.top,
                bottom: row.bounds.bottom,
            })
        })
    }

    pub(super) unsafe fn paint(&self, dc: HDC, left: i32, top: i32) {
        for mut r in self.highlights() {
            OffsetRect(&mut r, left, top);
            tint(dc, r, BLUE, 88);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(text: &str, boxes: &[LineBox]) -> TextLayer {
        unsafe {
            let f = font(16, 400, w!("Microsoft YaHei UI"), 96);
            let result = TextLayer::new(text, boxes, f);
            DeleteObject(f);
            result
        }
    }

    fn row(y: i32) -> LineBox {
        LineBox {
            left: 20,
            top: y,
            right: 100,
            bottom: y + 16,
        }
    }

    #[test]
    fn drag_both_directions_preserves_lines_and_highlights_only_selected_glyphs() {
        let mut l = layer("设备状态\r\n运行正常", &[row(10), row(40)]);
        for (x, y, tx, ty) in [(50, 18, 70, 48), (70, 48, 50, 18)] {
            assert!(l.start(x, y));
            l.extend(tx, ty);
            let rects: Vec<_> = l
                .highlights()
                .map(|r| (r.left, r.top, r.right, r.bottom))
                .collect();
            assert_eq!(rects, [(40, 10, 100, 26), (20, 40, 80, 56)]);
            assert_eq!(l.finish(tx, ty, false).as_deref(), Some("备状态\r\n运行正"));
            assert_eq!(l.copy_value(), "备状态\r\n运行正");
        }
        l.select_all();
        assert_eq!(l.copy_value(), "设备状态\r\n运行正常");
        assert_eq!(l.select_line(45, 50).as_deref(), Some("运行正常"));
    }

    #[test]
    fn clicks_gaps_and_lost_capture_do_not_copy() {
        let mut l = layer("设备状态", &[row(10)]);
        assert!(!l.start(50, 80));
        assert!(l.start(30, 18));
        assert_eq!(l.finish(30, 18, false), None);
        assert!(l.start(30, 18));
        l.extend(110, 18);
        assert_eq!(l.finish(110, 18, true), None);
        assert_eq!(l.highlights().count(), 0);
        assert!(l.start(50, 18));
        assert_eq!(l.finish(400, 18, false).as_deref(), Some("备状态"));
    }

    #[test]
    fn utf8_and_blank_rows_keep_original_offsets() {
        let mut l = layer(
            "中文🚀e\u{301}PLC\n\n状态正常",
            &[row(10), LineBox::default(), row(80)],
        );
        assert!(l.start(25, 12));
        assert_eq!(
            l.finish(30, 88, false).as_deref(),
            Some("中文🚀e\u{301}PLC\n\n状")
        );
        assert_eq!(l.highlights().count(), 2);
        assert_eq!(l.select_line(40, 85).as_deref(), Some("状态正常"));
        for x in 20..100 {
            l.start(x, 12);
            l.finish(x + 3, 12, false);
            assert!(!l.copy_value().starts_with('\u{301}'));
            assert_eq!(l.highlights().count(), 1);
        }
    }

    #[test]
    fn missing_coordinates_allow_full_text_copy() {
        let mut l = layer("PLC 运行", &[]);
        assert!(l.rows.is_empty());
        assert!(!l.start(0, 0));
        l.select_all();
        assert_eq!(l.copy_value(), "PLC 运行");
        assert_eq!(l.highlights().count(), 0);
    }
}
