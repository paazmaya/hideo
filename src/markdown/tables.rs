//! Table layout and emission.
//!
//! [`choose_layout`] estimates column widths from the cell text, picks the largest font size
//! that fits the text width and computes column fractions; [`emit`] turns the result into
//! Typst `#table` source. The header row is always emitted as `table.header(...)`: a plain
//! first row would be tagged `TD` in the PDF whatever its styling; only cells inside
//! `table.header` become `TH` with column scope.

use pulldown_cmark::Alignment;

/// Font sizes tried in order; the first where all minimum column widths fit wins.
pub const FONT_SIZES_PT: [f64; 3] = [8.5, 7.5, 7.0];
/// Horizontal cell inset on each side (4 pt, matching `set table(inset: 4pt)` in the template).
pub const CELL_INSET_PT: f64 = 4.0;
/// Average glyph width of Readex Pro relative to the font size. Readex Pro measures 0.48 em on
/// English prose; the constant is 0.58 em to allow for capitals, digits and wrapping slack.
/// Approximate; the hand-computed unit tests below pin the algorithm, not the constant.
pub const AVG_GLYPH_EM: f64 = 0.58;
/// Tokens at least this long get break opportunities.
pub const LONG_TOKEN_CHARS: usize = 16;
/// Zero-width space inserted as a break opportunity inside long tokens; never escaped.
pub const ZWSP: char = '\u{200B}';
/// Vertical glyph-box height of a line relative to the font size (Readex Pro metrics).
pub const GLYPH_LINE_EM: f64 = 1.2;
/// Paragraph leading between wrapped lines in `assets/template.typ` (`set par(leading: 0.75em)`).
pub const PAR_LEADING_EM: f64 = 0.75;
/// Vertical cell inset on each side.
pub const CELL_INSET_Y_PT: f64 = 4.0;
/// Extra lines from ragged wrapping, relative to the ideal count.
pub const WRAP_SLACK: f64 = 1.15;
/// A row estimated taller than this share of the page height remaining below the repeating
/// header may split across pages: the estimate is rough, and a row that exceeds a page
/// would otherwise be clipped and lose text. Shorter rows never split.
pub const TALL_ROW_SHARE: f64 = 0.85;

/// One table cell: escaped Typst markup plus the plain text used for width measuring.
#[derive(Debug, Clone, Default)]
pub struct Cell {
    /// Ready to paste between `[` and `]`.
    pub markup: String,
    /// Plain text, used only to measure widths.
    pub plain: String,
}

/// One row of a table (header or body).
#[derive(Debug, Clone, Default)]
pub struct TableRow {
    /// The row's cells; may be shorter than the column count (missing cells render empty).
    pub cells: Vec<Cell>,
    /// Markdown file line the row came from.
    pub line: usize,
}

/// A whole table collected from the Markdown events.
#[derive(Debug, Clone, Default)]
pub struct TableData {
    /// Column alignments from the `|:--|` separator row.
    pub aligns: Vec<Alignment>,
    /// The header row (always emitted inside `table.header`).
    pub header: TableRow,
    /// Body rows in document order.
    pub rows: Vec<TableRow>,
}

/// The chosen table layout: font size, column fractions and which rows may split.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// Font size in points used for every cell of the table.
    pub font_size_pt: f64,
    /// Column widths as fractions summing to 1.0.
    pub fractions: Vec<f64>,
    /// Even the smallest font does not fit the minimum widths (warning W004).
    pub overflow: bool,
    /// Indexes into `TableData::rows` of rows that may split across pages (see `TALL_ROW_SHARE`).
    pub tall_rows: Vec<usize>,
}

/// Insert U+200B after `.`, `/`, `_`, `-`, `?`, `=`, `&` in whitespace-delimited tokens of at
/// least 16 characters, so long URLs and identifiers can wrap. Applied **before** escaping; the
/// ZWSP itself is never escaped. The last character of a token never gets a break after it.
pub fn break_long_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if token.chars().count() >= LONG_TOKEN_CHARS {
            let chars: Vec<char> = token.chars().collect();
            for (i, c) in chars.iter().enumerate() {
                out.push(*c);
                if matches!(c, '.' | '/' | '_' | '-' | '?' | '=' | '&') && i + 1 < chars.len() {
                    out.push(ZWSP);
                }
            }
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in text.chars() {
        if c.is_whitespace() {
            flush(&mut token, &mut out);
            out.push(c);
        } else {
            token.push(c);
        }
    }
    flush(&mut token, &mut out);
    out
}

fn width(chars: usize, size_pt: f64) -> f64 {
    chars as f64 * AVG_GLYPH_EM * size_pt
}

fn longest_token_chars(text: &str) -> usize {
    text.split(|c: char| c.is_whitespace() || c == ZWSP)
        .map(|t| t.chars().count())
        .max()
        .unwrap_or(0)
}

fn column_count(data: &TableData) -> usize {
    data.rows
        .iter()
        .map(|r| r.cells.len())
        .chain([data.header.cells.len(), data.aligns.len()])
        .max()
        .unwrap_or(0)
}

/// (preferred, minimum) width per column at `size_pt`, including cell insets.
fn column_widths(data: &TableData, size_pt: f64) -> Vec<(f64, f64)> {
    let cols = column_count(data);
    let mut result = vec![(0.0f64, 0.0f64); cols];
    for row in std::iter::once(&data.header).chain(data.rows.iter()) {
        for (i, cell) in row.cells.iter().enumerate() {
            let pref = width(cell.plain.chars().count(), size_pt);
            let min = width(longest_token_chars(&cell.plain), size_pt);
            result[i].0 = result[i].0.max(pref);
            result[i].1 = result[i].1.max(min);
        }
    }
    for w in &mut result {
        w.0 += 2.0 * CELL_INSET_PT;
        w.1 += 2.0 * CELL_INSET_PT;
    }
    result
}

/// Choose the font size and column fractions for `text_width_pt`.
///
/// Tries [`FONT_SIZES_PT`] in order and keeps the first size whose minimum column widths fit;
/// when none fits, the smallest size is used and `overflow` is set (the caller warns). Column
/// widths interpolate between the minimum and preferred widths so fractions always sum to 1.
pub fn choose_layout(data: &TableData, text_width_pt: f64) -> Layout {
    let mut chosen = None;
    for size in FONT_SIZES_PT {
        let widths = column_widths(data, size);
        let sum_min: f64 = widths.iter().map(|w| w.1).sum();
        if sum_min <= text_width_pt {
            chosen = Some(size);
            break;
        }
    }
    let overflow = chosen.is_none();
    let font_size_pt = chosen.unwrap_or(*FONT_SIZES_PT.last().unwrap());
    let widths = column_widths(data, font_size_pt);
    let sum_pref: f64 = widths.iter().map(|w| w.0).sum();
    let sum_min: f64 = widths.iter().map(|w| w.1).sum();

    let target: Vec<f64> = if sum_pref <= text_width_pt {
        widths.iter().map(|w| w.0).collect()
    } else if sum_min >= text_width_pt || sum_pref <= sum_min {
        widths.iter().map(|w| w.1).collect()
    } else {
        let spare = (text_width_pt - sum_min) / (sum_pref - sum_min);
        widths.iter().map(|w| w.1 + (w.0 - w.1) * spare).collect()
    };
    let total: f64 = target.iter().sum();
    let fractions = if total > 0.0 {
        target.iter().map(|w| w / total).collect()
    } else {
        vec![1.0 / target.len().max(1) as f64; target.len()]
    };
    Layout {
        font_size_pt,
        fractions,
        overflow,
        tall_rows: Vec::new(),
    }
}

/// Estimated height of a row in points at the chosen font size and column widths.
fn estimated_row_height(row: &TableRow, layout: &Layout, text_width_pt: f64) -> f64 {
    let size = layout.font_size_pt;
    let lines = row
        .cells
        .iter()
        .enumerate()
        .map(|(i, cell)| {
            let fraction = layout.fractions.get(i).copied().unwrap_or(0.0);
            let usable = (fraction * text_width_pt - 2.0 * CELL_INSET_PT).max(size);
            let per_line = (usable / (AVG_GLYPH_EM * size)).max(1.0);
            if cell.plain.is_empty() {
                return 1.0;
            }
            cell.plain
                .split('\n')
                .map(|segment| {
                    let chars = segment.chars().count() as f64;
                    if chars == 0.0 {
                        1.0
                    } else {
                        (chars / per_line * WRAP_SLACK).ceil().max(1.0)
                    }
                })
                .sum::<f64>()
                .max(1.0)
        })
        .fold(1.0f64, f64::max);
    let text_height = (lines * GLYPH_LINE_EM + (lines - 1.0) * PAR_LEADING_EM) * size;
    text_height + 2.0 * CELL_INSET_Y_PT
}

/// Mark the rows that are probably taller than `TALL_ROW_SHARE` of the page height left below
/// the repeating `table.header` row.
pub fn mark_tall_rows(
    layout: &mut Layout,
    data: &TableData,
    text_width_pt: f64,
    text_height_pt: f64,
) {
    let header_height = if data.header.cells.is_empty() {
        0.0
    } else {
        estimated_row_height(&data.header, layout, text_width_pt)
    };
    let available = (text_height_pt - header_height).max(0.0);
    let limit = TALL_ROW_SHARE * available;
    layout.tall_rows = data
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| estimated_row_height(r, layout, text_width_pt) > limit)
        .map(|(i, _)| i)
        .collect();
}

fn align_name(a: Option<&Alignment>) -> &'static str {
    match a {
        Some(Alignment::Center) => "center",
        Some(Alignment::Right) => "right",
        _ => "left",
    }
}

/// Typst lines for the table with the Markdown line each came from.
pub fn emit(data: &TableData, layout: &Layout) -> Vec<(String, usize)> {
    let cols = layout.fractions.len();
    let mut lines: Vec<(String, usize)> = Vec::new();
    let first = data.header.line;
    lines.push(("#[".to_string(), first));
    lines.push((format!("#set text(size: {}pt)", layout.font_size_pt), first));
    lines.push(("#table(".to_string(), first));
    let columns = layout
        .fractions
        .iter()
        .map(|f| format!("{f:.4}fr"))
        .collect::<Vec<_>>()
        .join(", ");
    lines.push((format!("  columns: ({columns}),"), first));
    let aligns = (0..cols)
        .map(|i| align_name(data.aligns.get(i)))
        .collect::<Vec<_>>()
        .join(", ");
    // A one-element array needs a trailing comma in Typst.
    lines.push((format!("  align: ({aligns},),"), first));

    // `breakable` is only passed for rows that may be taller than a page; the template makes
    // every other cell unbreakable so that rows are never split across pages.
    let row_line = |cells: &[Cell], wrap: bool, breakable: bool| -> String {
        let mut parts: Vec<String> = cells
            .iter()
            .map(|c| {
                if breakable {
                    format!("table.cell(breakable: true)[{}]", c.markup)
                } else {
                    format!("[{}]", c.markup)
                }
            })
            .collect();
        while parts.len() < cols {
            parts.push("[]".to_string());
        }
        let joined = parts.join(", ");
        if wrap {
            format!("  table.header({joined}),")
        } else {
            format!("  {joined},")
        }
    };
    lines.push((row_line(&data.header.cells, true, false), data.header.line));
    for (i, row) in data.rows.iter().enumerate() {
        let tall = layout.tall_rows.contains(&i);
        lines.push((row_line(&row.cells, false, tall), row.line));
    }
    lines.push((")".to_string(), first));
    lines.push(("]".to_string(), first));
    lines
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
mod tests {
    use super::*;

    fn cell(text: &str) -> Cell {
        Cell {
            markup: text.to_string(),
            plain: text.to_string(),
        }
    }

    fn data(header: &[&str], rows: &[&[&str]]) -> TableData {
        TableData {
            aligns: vec![Alignment::None; header.len()],
            header: TableRow {
                cells: header.iter().map(|t| cell(t)).collect(),
                line: 10,
            },
            rows: rows
                .iter()
                .enumerate()
                .map(|(i, r)| TableRow {
                    cells: r.iter().map(|t| cell(t)).collect(),
                    line: 12 + i,
                })
                .collect(),
        }
    }

    const W: f64 = 453.5; // 170 mm text width in pt

    #[test]
    fn test_table_narrow_one_size() {
        // At 8.5 pt a glyph is AVG_GLYPH_EM * 8.5 pt wide and the inset is 8 pt in total.
        // col0: "ab" pref 2g+8, col1: "abcdef" pref 6g+8; their sum is far below W.
        let g = AVG_GLYPH_EM * 8.5;
        let (p0, p1) = (2.0 * g + 8.0, 6.0 * g + 8.0);
        let d = data(&["ab", "abcdef"], &[&["a", "b"]]);
        let l = choose_layout(&d, W);
        assert_eq!(l.font_size_pt, 8.5);
        assert!(!l.overflow);
        assert!(
            (l.fractions[0] - p0 / (p0 + p1)).abs() < 1e-9,
            "{:?}",
            l.fractions
        );
        assert!((l.fractions[1] - p1 / (p0 + p1)).abs() < 1e-9);
    }

    #[test]
    fn test_table_wide_reduced_font() {
        // A 15-char unbreakable word needs 15*g + 8 pt per column, g = AVG_GLYPH_EM * size.
        let word = "abcdefghijklmno";
        let min = |size: f64| 15.0 * AVG_GLYPH_EM * size + 8.0;
        // Eight columns: even at 7.0 pt 8 * min(7.0) > W, so nothing fits -> 7.0 pt and overflow.
        assert!(8.0 * min(7.0) > W);
        let d = data(&[word; 8], &[&[word; 8]]);
        let l = choose_layout(&d, W);
        assert_eq!(l.font_size_pt, 7.0);
        assert!(l.overflow);

        // Six columns: 8.5 pt does not fit, 7.5 pt does -> 7.5.
        assert!(6.0 * min(8.5) > W && 6.0 * min(7.5) <= W);
        let d = data(&[word; 6], &[&[word; 6]]);
        let l = choose_layout(&d, W);
        assert_eq!(l.font_size_pt, 7.5);
        assert!(!l.overflow);
    }

    #[test]
    fn test_table_mixed_widths_distribute_spare_space() {
        // col0 short, col1 long text with spaces: preferred > available, minimum small.
        let long = "word ".repeat(60);
        let d = data(&["id", "text"], &[&["1", long.trim()]]);
        let l = choose_layout(&d, W);
        let s = l.font_size_pt;
        assert_eq!(s, 8.5);
        let min0 = 2.0 * AVG_GLYPH_EM * 8.5 + 8.0; // "id"
        assert!((l.fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(
            l.fractions[1] > 0.8,
            "long column gets most of the width: {:?}",
            l.fractions
        );
        assert!(
            l.fractions[0] >= min0 / W - 1e-9,
            "short column keeps its minimum"
        );
    }

    #[test]
    fn test_table_long_word_breaks() {
        let t = "https://example.com/a/very/long/path?x=1&y=2";
        let broken = break_long_tokens(t);
        assert!(broken.contains(ZWSP));
        assert_eq!(broken.replace(ZWSP, ""), t);
        // after '/', '.', '?', '=', '&'
        assert!(broken.contains(&format!("/{ZWSP}example.{ZWSP}com")));
        // short tokens are untouched
        assert_eq!(break_long_tokens("a.b/c short"), "a.b/c short");
        // exactly 15 chars: untouched; 16 chars: broken
        assert_eq!(break_long_tokens("a.b.c.d.e.f.g.h"), "a.b.c.d.e.f.g.h");
        // the last character of a token never gets a break after it
        assert!(!break_long_tokens("a.b.c.d.e.f.g.h.").ends_with(ZWSP));
        assert!(break_long_tokens("a.b.c.d.e.f.g.hi").contains(ZWSP));
        // whitespace is preserved
        assert_eq!(break_long_tokens("x  y"), "x  y");
    }

    #[test]
    fn test_table_empty_data() {
        let d = TableData::default();
        let l = choose_layout(&d, W);
        assert!(l.fractions.is_empty());
    }

    #[test]
    fn test_table_zwsp_lets_columns_shrink() {
        let url = break_long_tokens("https://example.com/a/very/long/path");
        let d = TableData {
            aligns: vec![Alignment::None],
            header: TableRow {
                cells: vec![cell("u")],
                line: 1,
            },
            rows: vec![TableRow {
                cells: vec![Cell {
                    markup: url.clone(),
                    plain: url,
                }],
                line: 2,
            }],
        };
        let l = choose_layout(&d, 100.0);
        assert!(!l.overflow, "broken URL has short minimum width");
    }

    #[test]
    fn test_table_emit_uses_table_header_and_alignment() {
        let mut d = data(&["A", "B", "C"], &[&["1", "2", "3"], &["4", "5"]]);
        d.aligns = vec![Alignment::Left, Alignment::Center, Alignment::Right];
        let l = choose_layout(&d, W);
        let text: Vec<String> = emit(&d, &l).into_iter().map(|(t, _)| t).collect();
        let joined = text.join("\n");
        assert!(joined.contains("table.header([A], [B], [C]),"), "{joined}");
        assert!(joined.contains("align: (left, center, right,),"));
        assert!(joined.contains("  [1], [2], [3],"));
        assert!(
            joined.contains("  [4], [5], [],"),
            "short rows are padded: {joined}"
        );
        assert!(joined.contains("#set text(size: 8.5pt)"));
        // Exactly one table.header, never a plain first row.
        assert_eq!(joined.matches("table.header").count(), 1);
    }

    #[test]
    fn test_table_only_rows_taller_than_a_page_may_split() {
        let long = "word ".repeat(2500);
        let d = data(
            &["A", "B"],
            &[&["short", "also short"], &["huge", long.trim()]],
        );
        let mut layout = choose_layout(&d, 453.5);
        mark_tall_rows(&mut layout, &d, 453.5, 700.0);
        assert_eq!(layout.tall_rows, vec![1], "only the huge row");
        let out: Vec<String> = emit(&d, &layout).into_iter().map(|(t, _)| t).collect();
        let short = out.iter().find(|l| l.contains("short")).unwrap();
        assert!(!short.contains("breakable"), "{short}");
        let huge = out.iter().find(|l| l.contains("huge")).unwrap();
        assert!(huge.contains("table.cell(breakable: true)[huge]"), "{huge}");
        // Every cell of the tall row is wrapped, so the row splits as a whole.
        assert_eq!(huge.matches("table.cell(breakable: true)").count(), 2);
    }

    #[test]
    fn test_table_ordinary_rows_are_not_marked_tall() {
        let rows: Vec<Vec<String>> = (0..30)
            .map(|i| {
                vec![
                    format!("name {i}"),
                    "a sentence of ordinary length here".into(),
                ]
            })
            .collect();
        let refs: Vec<Vec<&str>> = rows
            .iter()
            .map(|r| r.iter().map(String::as_str).collect())
            .collect();
        let slices: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
        let d = data(&["Name", "Text"], &slices);
        let mut layout = choose_layout(&d, 453.5);
        mark_tall_rows(&mut layout, &d, 453.5, 700.0);
        assert!(layout.tall_rows.is_empty());
    }

    #[test]
    fn test_table_emit_line_map() {
        let d = data(&["A"], &[&["1"], &["2"]]);
        let l = choose_layout(&d, W);
        let lines = emit(&d, &l);
        let header_line = lines
            .iter()
            .find(|(t, _)| t.contains("table.header"))
            .unwrap()
            .1;
        assert_eq!(header_line, 10);
        let rows: Vec<usize> = lines
            .iter()
            .filter(|(t, _)| t.starts_with("  ["))
            .map(|(_, l)| *l)
            .collect();
        assert_eq!(rows, [12, 13]);
    }

    #[test]
    fn test_table_fractions_sum_to_one_for_degenerate_input() {
        let d = data(&["", ""], &[&["", ""]]);
        let l = choose_layout(&d, W);
        assert!((l.fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(l.fractions.iter().all(|f| *f >= 0.0));
    }

    #[test]
    fn test_table_single_column_and_header_only() {
        let d = data(&["Only"], &[]);
        let mut l = choose_layout(&d, W);
        mark_tall_rows(&mut l, &d, W, 700.0);
        assert_eq!(l.font_size_pt, 8.5);
        assert!(!l.overflow);
        assert_eq!(l.fractions.len(), 1);
        assert!((l.fractions[0] - 1.0).abs() < 1e-9);
        assert!(l.tall_rows.is_empty());

        let emitted: Vec<String> = emit(&d, &l).into_iter().map(|(t, _)| t).collect();
        let joined = emitted.join("\n");
        assert!(joined.contains("align: (left,),"), "{joined}");
        assert!(joined.contains("table.header([Only]),"), "{joined}");
    }

    #[test]
    fn test_table_many_columns_and_narrow_width_overflow() {
        let headers = ["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8", "C9", "C10"];
        let row = ["alpha"; 10];
        let d = data(&headers, &[&row]);
        let l = choose_layout(&d, 150.0);
        assert_eq!(l.font_size_pt, 7.0);
        assert!(l.overflow);
        assert_eq!(l.fractions.len(), 10);
        assert!((l.fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(l.fractions.iter().all(|f| *f > 0.0));
    }

    #[test]
    fn test_table_multiline_newlines_count_toward_tall_rows() {
        // Explicit line breaks with short lines still occupy many vertical lines.
        let many_lines = "short\n".repeat(45);
        let d = data(&["Key", "Value"], &[&["k", many_lines.trim_end()]]);
        let mut layout = choose_layout(&d, W);
        mark_tall_rows(&mut layout, &d, W, 700.0);
        assert_eq!(
            layout.tall_rows,
            vec![0],
            "45 explicit lines exceed safe single-page height"
        );
    }

    #[test]
    fn test_table_subpage_row_with_short_header_is_not_marked_tall() {
        // ~400 words in the wide column (~55-65% of an A4 text area at 8.5pt) should stay unbroken.
        let medium = "word ".repeat(400);
        let d = data(&["Item", "Description"], &[&["A", medium.trim()]]);
        let mut layout = choose_layout(&d, 481.9);
        mark_tall_rows(&mut layout, &d, 481.9, 739.8);
        assert!(
            layout.tall_rows.is_empty(),
            "a ~60-70% page row with a 1-line header should not be marked breakable: {:?}",
            layout.tall_rows
        );
    }

    #[test]
    fn test_table_tall_header_triggers_breakable_on_subpage_row() {
        // A tall repeating header takes ~250 pt, leaving ~490 pt; a ~520 pt body row (~70% of
        // full page, but >100% of remaining page) must become breakable so it is not clipped.
        let header_lines = "hdr\n".repeat(16);
        let body_lines = "row\n".repeat(33);
        let d = data(
            &["Col", header_lines.trim_end()],
            &[&["1", body_lines.trim_end()]],
        );
        let mut layout = choose_layout(&d, 481.9);
        mark_tall_rows(&mut layout, &d, 481.9, 739.8);
        assert_eq!(
            layout.tall_rows,
            vec![0],
            "row that exceeds page height minus repeating header must be breakable"
        );
    }

    // ---- property tests ------------------------------------------------------------------

    use proptest::prelude::*;

    proptest! {
        /// Random column counts (1-10) and cell texts: fractions sum to 1.0 and are >= 0.
        #[test]
        fn fractions_sum_to_one_and_are_non_negative(
            columns in 1usize..=10,
            rows in prop::collection::vec(prop::collection::vec("[a-z .]{0,80}", 10), 0..6),
            width in 50.0f64..600.0,
        ) {
            let header = TableRow { cells: (0..columns).map(|i| cell(&format!("h{i}"))).collect(), line: 1 };
            let rows = rows
                .iter()
                .enumerate()
                .map(|(r, cells)| TableRow { cells: cells.iter().take(columns).map(|t| cell(t)).collect(), line: 2 + r })
                .collect();
            let data = TableData { aligns: vec![Alignment::None; columns], header, rows };
            let layout = choose_layout(&data, width);
            prop_assert_eq!(layout.fractions.len(), columns);
            prop_assert!((layout.fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);
            prop_assert!(layout.fractions.iter().all(|f| *f >= 0.0 && f.is_finite()));
            prop_assert!(FONT_SIZES_PT.contains(&layout.font_size_pt));
        }

        /// Breaking tokens only ever inserts U+200B.
        #[test]
        fn break_long_tokens_only_inserts_zero_width_spaces(s in r"\PC{0,120}") {
            let broken = break_long_tokens(&s);
            prop_assert_eq!(broken.replace(ZWSP, ""), s.replace(ZWSP, ""));
        }
    }
}
