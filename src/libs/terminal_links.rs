//! Web addresses printed in the grid.
//!
//! Everything a terminal shows is whatever the remote machine sent, so an
//! address on screen is text an attacker may have written. Two rules follow
//! from that and both live here, in code a test can reach:
//!
//! - an address is only ever recognised, never *taken from the interface*:
//!   the interface sends the cell that was clicked, and the address is read
//!   again from the grid at that moment;
//! - only `http` and `https` qualify, and only plain ASCII addresses, which
//!   is what keeps look-alike characters and control sequences out of the
//!   string handed to the system.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;

use super::terminal::Emulator;

/// A line wrapped across more rows than this is not an address.
const MAX_ROWS: i32 = 8;
const MAX_LEN: usize = 2048;

/// A piece of an address on one row, in cells. `end` is exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub row: i32,
    pub start: i32,
    pub end: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    /// One per row the address occupies: a long one wraps.
    pub segments: Vec<Segment>,
}

struct Glyph {
    ch: char,
    row: i32,
    col: i32,
    width: i32,
}

/// The address, if `candidate` is one the system may be asked to open.
///
/// Refuses any scheme but `http` and `https`, anything that is not printable
/// ASCII, and a host that does not start with a letter or digit, which is
/// what would turn the text into an option for the program that opens it.
pub fn safe_url(candidate: &str) -> Option<&str> {
    if candidate.len() > MAX_LEN {
        return None;
    }
    let lower = candidate.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    if !rest
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    candidate
        .bytes()
        .all(|b| b.is_ascii_graphic() && !b"<>\"`\\".contains(&b))
        .then_some(candidate)
}

impl Emulator {
    /// The address under a viewport cell, if there is one.
    pub fn link_at(&self, col: i32, row: i32) -> Option<Link> {
        let grid = self.term.grid();
        let screen = grid.screen_lines() as i32;
        if row < 0 || row >= screen || col < 0 {
            return None;
        }

        let mut first = row;
        while first > 0 && row - first < MAX_ROWS && self.wraps(first - 1) {
            first -= 1;
        }
        let mut last = row;
        while last < screen - 1 && last - first < MAX_ROWS && self.wraps(last) {
            last += 1;
        }

        let glyphs = self.glyphs(first, last);
        let hovered = glyphs
            .iter()
            .position(|g| g.row == row && g.col <= col && col < g.col + g.width)?;
        find_link(&glyphs, hovered)
    }

    /// Does this viewport row continue on the next one?
    fn wraps(&self, row: i32) -> bool {
        let grid = self.term.grid();
        let line = Line(row - grid.display_offset() as i32);
        grid[line][Column(grid.columns() - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    }

    fn glyphs(&self, first: i32, last: i32) -> Vec<Glyph> {
        let grid = self.term.grid();
        let offset = grid.display_offset() as i32;
        let mut out = Vec::new();
        for row in first..=last {
            for col in 0..grid.columns() {
                let cell = &grid[Line(row - offset)][Column(col)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                out.push(Glyph {
                    ch: if cell.c == '\0' { ' ' } else { cell.c },
                    row,
                    col: col as i32,
                    width: if cell.flags.contains(Flags::WIDE_CHAR) {
                        2
                    } else {
                        1
                    },
                });
            }
        }
        out
    }
}

fn starts_with_scheme(glyphs: &[Glyph], at: usize) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        glyphs.get(at..at + scheme.len()).is_some_and(|run| {
            run.iter()
                .zip(scheme.chars())
                .all(|(g, expected)| g.ch.to_ascii_lowercase() == expected)
        })
    })
}

/// Can this character belong to an address?
fn belongs(ch: char) -> bool {
    ch.is_ascii_graphic() && !"<>\"'`\\".contains(ch)
}

fn find_link(glyphs: &[Glyph], hovered: usize) -> Option<Link> {
    for start in 0..=hovered {
        if !starts_with_scheme(glyphs, start) {
            continue;
        }
        // "xhttp://" is not an address that starts at the `h`.
        if start > 0 && glyphs[start - 1].ch.is_ascii_alphanumeric() {
            continue;
        }
        let mut end = start;
        while end < glyphs.len() && belongs(glyphs[end].ch) {
            end += 1;
        }
        end = trim_trailing(glyphs, start, end);
        if hovered >= end {
            continue;
        }

        let url: String = glyphs[start..end].iter().map(|g| g.ch).collect();
        let url = safe_url(&url)?.to_owned();
        return Some(Link {
            url,
            segments: segments(&glyphs[start..end]),
        });
    }
    None
}

/// Punctuation that ends a sentence is not part of the address, and a
/// closing bracket is only part of it when it closes one opened inside.
fn trim_trailing(glyphs: &[Glyph], start: usize, mut end: usize) -> usize {
    while end > start {
        let ch = glyphs[end - 1].ch;
        let drop = match ch {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' | ']' | '}' => {
                let open = match ch {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                let inside = &glyphs[start..end];
                let opens = inside.iter().filter(|g| g.ch == open).count();
                let closes = inside.iter().filter(|g| g.ch == ch).count();
                closes > opens
            }
            _ => false,
        };
        if !drop {
            break;
        }
        end -= 1;
    }
    end
}

fn segments(run: &[Glyph]) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for glyph in run {
        match out.last_mut() {
            Some(last) if last.row == glyph.row => last.end = glyph.col + glyph.width,
            _ => out.push(Segment {
                row: glyph.row,
                start: glyph.col,
                end: glyph.col + glyph.width,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url_at(text: &str, col: i32) -> Option<String> {
        let mut term = Emulator::new(40, 4);
        term.feed(text.as_bytes());
        term.link_at(col, 0).map(|link| link.url)
    }

    #[test]
    fn finds_an_address_and_drops_the_full_stop() {
        let text = "see https://example.com/a?b=1&c=2.";
        assert_eq!(
            url_at(text, 10).as_deref(),
            Some("https://example.com/a?b=1&c=2")
        );
        assert_eq!(url_at(text, 1), None);
    }

    #[test]
    fn a_closing_bracket_only_counts_when_it_closes_one() {
        assert_eq!(
            url_at("(http://a.io/x)", 5).as_deref(),
            Some("http://a.io/x")
        );
        assert_eq!(
            url_at("http://a.io/w_(x)", 5).as_deref(),
            Some("http://a.io/w_(x)")
        );
    }

    #[test]
    fn only_http_and_https_qualify() {
        for text in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://host/x",
            "ms-msdt:/id x",
            "xhttp://host",
        ] {
            assert_eq!(url_at(text, 3), None, "{text}");
        }
    }

    #[test]
    fn safe_url_refuses_what_could_become_an_option_or_a_second_command() {
        assert!(safe_url("https://example.com/a%20b").is_some());
        assert!(safe_url("HTTP://example.com").is_some());
        assert!(safe_url("https://").is_none());
        assert!(safe_url("https://-oProxyCommand=x").is_none());
        assert!(safe_url("https://exa mple.com").is_none());
        assert!(safe_url("https://example.com/\u{1b}[31m").is_none());
        assert!(safe_url("https://exämple.com").is_none());
        assert!(safe_url("https://a.com/\"; calc").is_none());
        assert!(safe_url("javascript://https://a.com").is_none());
    }

    #[test]
    fn a_wrapped_address_is_one_link_with_two_segments() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"https://example.com/a/very/long/path");
        let link = term.link_at(3, 1).expect("a link on the second row");
        assert_eq!(link.url, "https://example.com/a/very/long/path");
        assert_eq!(link.segments.len(), 2);
        assert_eq!(
            link.segments[0],
            Segment {
                row: 0,
                start: 0,
                end: 20
            }
        );
    }
}
