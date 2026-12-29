//! A small, dependency-free Markdown renderer for wiki bodies.
//!
//! The wiki shows two prose sources: campaign-note bodies (vault
//! markdown) and SRD/pack `desc` paragraphs (mostly plain prose, but
//! pack content increasingly carries `**bold**`, `- lists`, and
//! `### headings`). Rather than pull a markdown crate into a
//! lean-deps workspace, this module parses the ledger's working subset
//! into a typed block tree the GUI renders with theme tokens:
//!
//! - headings `#`..`####` (deeper levels clamp to h4)
//! - unordered lists `-`/`*` and ordered `1.`
//! - blockquotes `>`
//! - fenced code blocks ``` and inline `` `code` ``
//! - `**bold**`, `*italic*`/`_italic_`
//! - `[[wikilink]]` spans, kept verbatim and flagged so the GUI can
//!   make them clickable (campaign plan C3 semantics survive)
//! - `[text](url)` links render as `text (url)` — honest, not hidden
//!
//! Anything unrecognized stays literal text: a bad parse must never
//! eat content. No tables, no HTML, no nested emphasis (the ledger
//! subset; nested cases degrade to literal, never wrong).

/// Inline run: one styled piece of a line.
#[derive(Debug, Clone, PartialEq)]
pub struct Inline {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    /// Some when this run is a `[[wikilink]]`: the anchor-stripped
    /// target, for the GUI's clickability check. The text keeps the
    /// brackets so unresolved links render honestly as written.
    pub wikilink: Option<String>,
    /// Inline code (monospace in the GUI).
    pub code: bool,
}

/// One block of a rendered body.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        runs: Vec<Inline>,
    },
    Paragraph {
        runs: Vec<Inline>,
    },
    ListItem {
        ordered: Option<u32>,
        runs: Vec<Inline>,
    },
    Quote {
        runs: Vec<Inline>,
    },
    Code {
        lines: Vec<String>,
    },
    /// Pipe table (GFM subset): header cells, per-column alignment,
    /// and body rows. Cells hold inline runs like every other block.
    Table {
        headers: Vec<Vec<Inline>>,
        aligns: Vec<Align>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
}

/// Column alignment from the separator row (`:--`, `--:`, `:-:`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// The separator row of a table: `| --- | :--: |`-style cells, at
/// least two, every cell dashes with optional edge colons.
fn is_table_sep(t: &str) -> bool {
    let cells = split_cells(t);
    cells.len() >= 2
        && cells.iter().all(|c| {
            let c = c.trim();
            let core = c.trim_start_matches(':').trim_end_matches(':');
            !core.is_empty() && core.chars().all(|ch| ch == '-')
        })
}

/// Split a table row into trimmed cells (outer pipes dropped).
fn split_cells(t: &str) -> Vec<String> {
    let t = t.trim();
    let inner = t.strip_prefix('|').unwrap_or(t);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner
        .split('|')
        .map(str::trim)
        .map(str::to_string)
        .collect()
}

/// Render `body` into blocks. Blank lines separate paragraphs; a
/// fenced code block keeps its lines verbatim (no inline parsing).
#[must_use]
pub fn render(body: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            blocks.push(Block::Paragraph {
                runs: inline(&para.join(" ")),
            });
            para.clear();
        }
    };

    let lines: Vec<&str> = body.lines().collect();
    let mut in_fence: Option<Vec<String>> = None;
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let line = raw.trim_end();
        // Fenced code: everything until the closing fence stays literal.
        if line.trim().starts_with("```") {
            let open = in_fence.take();
            match open {
                None => {
                    flush(&mut para, &mut blocks);
                    in_fence = Some(Vec::new());
                }
                Some(fenced) => blocks.push(Block::Code { lines: fenced }),
            }
            i += 1;
            continue;
        }
        if let Some(fence) = in_fence.as_mut() {
            fence.push(raw.to_string());
            i += 1;
            continue;
        }
        let t = line.trim();
        if t.is_empty() {
            flush(&mut para, &mut blocks);
            i += 1;
            continue;
        }
        // Pipe table: a header row (contains `|`) followed by a
        // separator row. SRD `desc` paragraphs join with blank lines,
        // which split the header from its separator and every row
        // from the next — so one blank line is tolerated between
        // header and separator, and blank lines between body rows
        // keep the table open as long as the next non-blank line is
        // another pipe row.
        if t.contains('|') {
            let sep_at = if i + 1 < lines.len() && is_table_sep(lines[i + 1].trim()) {
                Some(i + 1)
            } else if i + 2 < lines.len()
                && lines[i + 1].trim().is_empty()
                && is_table_sep(lines[i + 2].trim())
            {
                Some(i + 2)
            } else {
                None
            };
            if let Some(sp) = sep_at {
                flush(&mut para, &mut blocks);
                let headers = split_cells(t);
                let aligns: Vec<Align> = split_cells(lines[sp].trim())
                    .iter()
                    .map(|c| {
                        let l = c.starts_with(':');
                        let r = c.ends_with(':');
                        match (l, r) {
                            (true, true) => Align::Center,
                            (_, true) => Align::Right,
                            _ => Align::Left,
                        }
                    })
                    .collect();
                let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
                i = sp + 1;
                while i < lines.len() {
                    let row = lines[i].trim();
                    if row.is_empty() {
                        // A blank line only ends the table when the
                        // next non-blank line is not another row.
                        if lines
                            .get(i + 1)
                            .is_some_and(|n| !n.trim().is_empty() && !n.trim().contains('|'))
                        {
                            break;
                        }
                        i += 1;
                        continue;
                    }
                    if !row.contains('|') {
                        break;
                    }
                    rows.push(split_cells(row).into_iter().map(|c| inline(&c)).collect());
                    i += 1;
                }
                blocks.push(Block::Table {
                    headers: headers.into_iter().map(|h| inline(&h)).collect(),
                    aligns,
                    rows,
                });
                continue;
            }
        }
        // Headings: `#`..`####` followed by a space (a bare `#5` stays
        // literal text).
        if let Some(rest) = t.strip_prefix('#') {
            let hashes = 1 + rest.chars().take_while(|c| *c == '#').count();
            if (1..=5).contains(&hashes) && rest[hashes - 1..].starts_with(' ') {
                let text = rest[hashes - 1..].trim();
                if !text.is_empty() {
                    flush(&mut para, &mut blocks);
                    blocks.push(Block::Heading {
                        level: hashes.min(4) as u8,
                        runs: inline(text),
                    });
                    i += 1;
                    continue;
                }
            }
        }
        // Blockquote.
        if let Some(rest) = t.strip_prefix("> ") {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Quote { runs: inline(rest) });
            i += 1;
            continue;
        }
        // Unordered list.
        if t.starts_with("- ") || t.starts_with("* ") {
            flush(&mut para, &mut blocks);
            blocks.push(Block::ListItem {
                ordered: None,
                runs: inline(&t[2..]),
            });
            i += 1;
            continue;
        }
        // Ordered list: `1.` .. `99.`
        if let Some(dots) = t.find(". ") {
            let num_part = &t[..dots];
            if !num_part.is_empty()
                && num_part.chars().all(|c| c.is_ascii_digit())
                && num_part.len() <= 2
            {
                flush(&mut para, &mut blocks);
                blocks.push(Block::ListItem {
                    ordered: num_part.parse().ok(),
                    runs: inline(&t[dots + 2..]),
                });
                i += 1;
                continue;
            }
        }
        // Otherwise: paragraph continuation.
        para.push(t.to_string());
        i += 1;
    }
    // An unterminated fence still renders its lines.
    if let Some(fence) = in_fence {
        blocks.push(Block::Code { lines: fence });
    }
    flush(&mut para, &mut blocks);
    blocks
}

/// Parse inline spans: bold, italic, code, wikilinks, md links.
#[must_use]
pub fn inline(text: &str) -> Vec<Inline> {
    let mut runs: Vec<Inline> = Vec::new();
    let mut rest = text;
    let mut plain = String::new();
    let push_plain = |runs: &mut Vec<Inline>, plain: &mut String| {
        if !plain.is_empty() {
            runs.push(Inline {
                text: std::mem::take(plain),
                bold: false,
                italic: false,
                wikilink: None,
                code: false,
            });
        }
    };
    while !rest.is_empty() {
        // Find the earliest marker.
        let marks = [
            rest.find("[[").map(|p| (p, 2usize)),
            rest.find("```").map(|p| (p, 3usize)),
            rest.find('`').map(|p| (p, 1usize)),
            rest.find("**").map(|p| (p, 2usize)),
            rest.find('[').map(|p| (p, 1usize)),
            rest.find(['*', '_']).map(|p| (p, 1usize)),
        ];
        let Some((pos, _)) = marks.into_iter().flatten().min_by_key(|(p, _)| *p) else {
            plain.push_str(rest);
            break;
        };
        plain.push_str(&rest[..pos]);
        rest = &rest[pos..];
        if rest.starts_with("[[") {
            let after = &rest[2..];
            if let Some(close) = after.find("]]") {
                let inner = &after[..close];
                // Alias and anchor both fold away: [[Path|label#anchor]]
                // resolves to Path.
                let target = inner
                    .split(['#', '|'])
                    .next()
                    .unwrap_or(inner)
                    .trim()
                    .to_string();
                push_plain(&mut runs, &mut plain);
                runs.push(Inline {
                    text: format!("[[{inner}]]"),
                    bold: false,
                    italic: false,
                    wikilink: (!target.is_empty()).then_some(target),
                    code: false,
                });
                rest = &after[close + 2..];
                continue;
            }
        }
        if rest.starts_with("```") || rest.starts_with('`') {
            let fence = if rest.starts_with("```") { 3 } else { 1 };
            let after = &rest[fence..];
            if let Some(close) = after.find(&"`".repeat(fence)) {
                push_plain(&mut runs, &mut plain);
                runs.push(Inline {
                    text: after[..close].to_string(),
                    bold: false,
                    italic: false,
                    wikilink: None,
                    code: true,
                });
                rest = &after[close + fence..];
                continue;
            }
        }
        if rest.starts_with("**") {
            let after = &rest[2..];
            if let Some(close) = after.find("**") {
                push_plain(&mut runs, &mut plain);
                runs.push(Inline {
                    text: after[..close].to_string(),
                    bold: true,
                    italic: false,
                    wikilink: None,
                    code: false,
                });
                rest = &after[close + 2..];
                continue;
            }
        }
        if rest.starts_with('[') {
            // [text](url) -> "text (url)"; a bare [text] stays literal.
            if let Some(close) = rest.find(']') {
                let label = &rest[1..close];
                let tail = &rest[close + 1..];
                if let Some(paren_end) = tail.strip_prefix('(').and_then(|t| t.find(')')) {
                    let url = &tail[1..paren_end + 1];
                    push_plain(&mut runs, &mut plain);
                    runs.push(Inline {
                        text: format!("{label} ({url})"),
                        bold: false,
                        italic: false,
                        wikilink: None,
                        code: false,
                    });
                    rest = &tail[paren_end + 2..];
                    continue;
                }
            }
        }
        if let Some(c) = rest.chars().next().filter(|c| *c == '*' || *c == '_') {
            let marker = c.to_string();
            let after = &rest[1..];
            // Require a non-space opener, a non-empty body, and a
            // matching closer; a stray `**` with no closer stays literal.
            if let Some(close) = after
                .find(&marker)
                .filter(|c| *c > 0 && !after.starts_with(' '))
            {
                push_plain(&mut runs, &mut plain);
                runs.push(Inline {
                    text: after[..close].to_string(),
                    bold: false,
                    italic: true,
                    wikilink: None,
                    code: false,
                });
                rest = &after[close + 1..];
                continue;
            }
        }
        // No marker matched at this position: keep it literal.
        plain.push_str(&rest[..1]);
        rest = &rest[1..];
    }
    push_plain(&mut runs, &mut plain);
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_lists_and_quotes_parse() {
        let blocks = render("# Ironhold\n\nA note.\n\n- one\n- two\n\n> cited in Endara");
        assert!(matches!(&blocks[0], Block::Heading{level:1, runs} if runs[0].text=="Ironhold"));
        assert!(matches!(&blocks[1], Block::Paragraph{runs} if runs[0].text=="A note."));
        assert!(matches!(&blocks[2], Block::ListItem{ordered:None,runs} if runs[0].text=="one"));
        assert!(matches!(&blocks[3], Block::ListItem{ordered:None,runs} if runs[0].text=="two"));
        assert!(matches!(&blocks[4], Block::Quote{runs} if runs[0].text=="cited in Endara"));
    }

    #[test]
    fn ordered_lists_number() {
        let blocks = render("1. first\n2. second");
        assert!(matches!(
            &blocks[0],
            Block::ListItem {
                ordered: Some(1),
                ..
            }
        ));
        assert!(matches!(
            &blocks[1],
            Block::ListItem {
                ordered: Some(2),
                ..
            }
        ));
    }

    #[test]
    fn emphasis_and_code_inline() {
        let runs = inline("deals **fire** and *cold*, roll `1d8+3`");
        assert!(runs.iter().any(|r| r.bold && r.text == "fire"));
        assert!(runs.iter().any(|r| r.italic && r.text == "cold"));
        assert!(runs.iter().any(|r| r.code && r.text == "1d8+3"));
    }

    #[test]
    fn wikilinks_keep_their_spans_and_targets() {
        let runs = inline("see [[Endara/Wash|Wash]] and [[Nope]]");
        let link = runs
            .iter()
            .find(|r| r.wikilink.as_deref() == Some("Endara/Wash"))
            .unwrap();
        assert_eq!(link.text, "[[Endara/Wash|Wash]]");
        let links: Vec<_> = runs.iter().filter(|r| r.wikilink.is_some()).collect();
        assert_eq!(links.len(), 2, "both bracketed spans are wikilinks");
        assert_eq!(links[1].wikilink.as_deref(), Some("Nope"));
    }

    #[test]
    fn md_links_show_their_url() {
        let runs = inline("[the SRD](https://example.com/srd)");
        assert_eq!(runs[0].text, "the SRD (https://example.com/srd)");
    }

    #[test]
    fn fenced_code_stays_literal() {
        let blocks = render("```\n**not bold**\n```");
        match &blocks[0] {
            Block::Code { lines } => assert_eq!(lines, &["**not bold**"]),
            b => panic!("expected code, got {b:?}"),
        }
    }

    #[test]
    fn pipe_tables_parse_with_alignment() {
        let body = "| Level | Feature | Slots |\n| :-: | :-- | --: |\n| 1 | Dracolic Death | 2 |\n| 2 | Rages | 0 |";
        let blocks = render(body);
        assert_eq!(blocks.len(), 1);
        match &blocks[0] {
            Block::Table {
                headers,
                aligns,
                rows,
            } => {
                assert_eq!(headers[0][0].text, "Level");
                assert_eq!(headers[1][0].text, "Feature");
                assert_eq!(aligns, &[Align::Center, Align::Left, Align::Right][..]);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0][0][0].text, "1");
                assert_eq!(rows[1][2][0].text, "0");
            }
            b => panic!("expected table, got {b:?}"),
        }
    }

    #[test]
    fn table_breaks_on_blank_and_prose_resumes() {
        let body = "intro text\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\nafter";
        let blocks = render(body);
        assert!(matches!(&blocks[0], Block::Paragraph { .. }));
        assert!(matches!(&blocks[1], Block::Table { rows, .. } if rows.len() == 1));
        assert!(matches!(&blocks[2], Block::Paragraph { runs } if runs[0].text == "after"));
    }

    #[test]
    fn srd_paragraph_joined_table_parses() {
        // SRD `desc` arrays join paragraphs with blank lines, which
        // split the header from its separator and every row from the
        // next (animate-objects, confusion). One blank between header
        // and separator, and blanks between rows, must still parse.
        let body = "##### Animated Object Statistics\n\n| Size | HP |\n\n|---|---|\n\n| Tiny | 20 |\n\n| Small | 25 |\n\nAn animated object is a construct.";
        let blocks = render(body);
        let heads: Vec<_> = blocks
            .iter()
            .filter(|b| matches!(b, Block::Heading { .. }))
            .collect();
        assert_eq!(heads.len(), 1, "heading still parses");
        let table = blocks
            .iter()
            .find(|b| matches!(b, Block::Table { .. }))
            .expect("the blank-line table parses");
        match table {
            Block::Table { rows, .. } => {
                assert_eq!(rows.len(), 2, "both rows: {rows:?}");
                assert_eq!(rows[0][0][0].text, "Tiny");
                assert_eq!(rows[1][1][0].text, "25");
            }
            _ => unreachable!(),
        }
        let prose = blocks
            .iter()
            .find(|b| matches!(b, Block::Paragraph { runs } if runs[0].text.starts_with("An animated")))
            .expect("prose after the table resumes");
        let _ = prose;
    }

    #[test]
    fn pipe_in_prose_stays_paragraph() {
        // No separator row: a stray `|` line is just text.
        let blocks = render("left | right");
        assert!(matches!(&blocks[0], Block::Paragraph { .. }));
    }

    #[test]
    fn stray_markers_stay_literal() {
        // A ** with no closer, a lone *, an unclosed [[ — all literal.
        let runs = inline("2 ** 3 * 4 and [[open");
        let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(joined, "2 ** 3 * 4 and [[open");
        assert!(
            runs.iter()
                .all(|r| !r.bold && !r.italic && r.wikilink.is_none())
        );
    }

    #[test]
    fn paragraph_continuation_joins() {
        let blocks = render("line one\nline two");
        assert_eq!(blocks.len(), 1);
        match &blocks[0] {
            Block::Paragraph { runs } => assert_eq!(runs[0].text, "line one line two"),
            b => panic!("expected paragraph, got {b:?}"),
        }
    }
}
