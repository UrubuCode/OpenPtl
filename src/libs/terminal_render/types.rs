//! The plain description of a screen: what a renderer needs and nothing else.
//!
//! No `alacritty_terminal` and no Slint type appears here, so a test builds a
//! screen by hand and an adapter fills one from whatever emulator is behind it.

use super::coverage::CoverageParams;

/// An 8-bit-per-channel colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// A colour as the terminal states it: not yet resolved against a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    /// The theme's foreground or background, whichever the slot is.
    #[default]
    Default,
    /// An entry of the 256-colour table.
    Indexed(u8),
    /// A true colour.
    Rgb(Rgb),
}

/// The kinds of underline `SGR 4:n` can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Text attributes, one bit each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attrs(pub u8);

impl Attrs {
    pub const BOLD: Attrs = Attrs(1);
    pub const DIM: Attrs = Attrs(2);
    pub const ITALIC: Attrs = Attrs(4);
    pub const INVERSE: Attrs = Attrs(8);
    pub const HIDDEN: Attrs = Attrs(16);
    pub const STRIKE: Attrs = Attrs(32);

    pub const fn has(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Attrs) -> Attrs {
        Attrs(self.0 | other.0)
    }
}

/// Per-cell marks that come from the interface, not from the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Marks(pub u8);

impl Marks {
    pub const SELECTED: Marks = Marks(1);
    pub const SEARCH_HIT: Marks = Marks(2);
    /// The hit the search is currently on.
    pub const SEARCH_CURRENT: Marks = Marks(4);

    pub const fn has(self, other: Marks) -> bool {
        self.0 & other.0 != 0
    }
}

/// One cell of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub attrs: Attrs,
    pub underline: Underline,
    /// `None` draws the underline in the foreground.
    pub underline_color: Option<Color>,
    /// Columns the cell covers: 1, 2 for a wide character, 0 for the spacer
    /// that follows one.
    pub width: u8,
    pub marks: Marks,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            ch: ' ',
            fg: Color::Default,
            bg: Color::Default,
            attrs: Attrs::default(),
            underline: Underline::None,
            underline_color: None,
            width: 1,
            marks: Marks::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub col: usize,
    pub shape: CursorShape,
    pub visible: bool,
    /// An unfocused block is drawn hollow, so the glyph stays readable.
    pub focused: bool,
}

/// What to draw: a grid of cells, row-major, and the cursor.
#[derive(Debug, Clone)]
pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub cursor: Option<Cursor>,
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        Screen {
            cols,
            rows,
            cells: vec![Cell::default(); cols * rows],
            cursor: None,
        }
    }

    pub fn cell_mut(&mut self, row: usize, col: usize) -> &mut Cell {
        &mut self.cells[row * self.cols + col]
    }

    pub fn cell(&self, row: usize, col: usize) -> &Cell {
        &self.cells[row * self.cols + col]
    }

    /// The text of each row, trailing blanks trimmed. For tests, which would
    /// otherwise each rebuild it from the cells.
    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        let text = |row: &[Cell]| -> String {
            let line: String = row
                .iter()
                .filter(|cell| cell.width > 0)
                .map(|cell| cell.ch)
                .collect();
            line.trim_end().to_string()
        };
        self.cells.chunks(self.cols.max(1)).map(text).collect()
    }

    /// Writes plain characters from `col` on, one cell each, keeping the
    /// attributes already in the cells.
    pub fn put_str(&mut self, row: usize, col: usize, text: &str) {
        for (i, ch) in text.chars().enumerate() {
            if col + i < self.cols {
                self.cell_mut(row, col + i).ch = ch;
            }
        }
    }
}

/// Colours and the knobs of the coverage curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub foreground: Rgb,
    pub background: Rgb,
    /// Entries 0-15 of the table; 16-255 are computed.
    pub palette: [Rgb; 16],
    pub cursor: Rgb,
    /// The glyph under a block cursor.
    pub cursor_text: Rgb,
    pub selection_bg: Rgb,
    /// `None` keeps the cell's own foreground.
    pub selection_fg: Option<Rgb>,
    pub search_bg: Rgb,
    pub search_current_bg: Rgb,
    pub search_fg: Rgb,
    /// How much of the way to the background `dim` goes: 0.66 keeps two thirds.
    pub dim_factor: f32,
    /// Draw bold in the bright variant of colours 0-7.
    pub bold_is_bright: bool,
    pub coverage: CoverageParams,
}

impl Theme {
    pub fn dark() -> Self {
        let p = |r, g, b| Rgb(r, g, b);
        Theme {
            foreground: p(204, 204, 204),
            background: p(24, 24, 24),
            palette: [
                p(12, 12, 12),
                p(197, 15, 31),
                p(19, 161, 14),
                p(193, 156, 0),
                p(0, 55, 218),
                p(136, 23, 152),
                p(58, 150, 221),
                p(204, 204, 204),
                p(118, 118, 118),
                p(231, 72, 86),
                p(22, 198, 12),
                p(249, 241, 165),
                p(59, 120, 255),
                p(180, 0, 158),
                p(97, 214, 214),
                p(242, 242, 242),
            ],
            cursor: p(255, 255, 255),
            cursor_text: p(24, 24, 24),
            selection_bg: p(38, 79, 120),
            selection_fg: None,
            search_bg: p(120, 90, 0),
            search_current_bg: p(200, 140, 0),
            search_fg: p(255, 255, 255),
            dim_factor: 0.66,
            bold_is_bright: false,
            coverage: CoverageParams::default(),
        }
    }

    /// A palette for a light background (`#fbfbfd`).
    ///
    /// Base: the "Light+" terminal colours of VS Code (`terminal.ansi*` in
    /// the Light+ theme), chosen because they were designed for a white
    /// background and keep the usual hue of every index: black stays dark,
    /// white is a dark grey, bright black is a mid grey and bright white is
    /// the darkest of the greys, since "brighter" on paper means stronger.
    /// The green, yellow and cyan of the original (about 2.5:1 to 3.5:1) were
    /// darkened until each reaches 4.5:1 and still reads as its own hue.
    /// The sixteen contrasts are asserted in `palette::tests`.
    pub fn light() -> Self {
        let p = |r, g, b| Rgb(r, g, b);
        Theme {
            foreground: p(23, 25, 32),
            background: p(251, 251, 253),
            palette: [
                p(0, 0, 0),
                p(205, 49, 49),
                p(15, 123, 15),
                p(118, 121, 0),
                p(4, 81, 165),
                p(170, 0, 170),
                p(3, 110, 138),
                p(90, 90, 90),
                p(102, 102, 102),
                p(214, 40, 40),
                p(19, 133, 19),
                p(148, 107, 0),
                p(26, 111, 209),
                p(190, 36, 190),
                p(9, 124, 154),
                p(46, 46, 46),
            ],
            cursor: p(23, 25, 32),
            cursor_text: p(251, 251, 253),
            selection_bg: p(173, 214, 255),
            selection_fg: None,
            search_bg: p(255, 232, 140),
            search_current_bg: p(255, 170, 60),
            search_fg: p(23, 25, 32),
            dim_factor: 0.66,
            bold_is_bright: false,
            coverage: CoverageParams::default(),
        }
    }
}

/// The cell, in whole pixels, and where things sit inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub cell_w: u32,
    pub cell_h: u32,
    /// Pixels from the top of the cell to the baseline.
    pub baseline: u32,
    pub font_size: f32,
    /// Stroke of an underline, a strike and a light box-drawing line.
    pub thickness: u32,
    pub underline_y: u32,
    pub strike_y: u32,
}

impl Metrics {
    /// Derives the stroke and the line positions from the cell and the size.
    pub fn new(cell_w: u32, cell_h: u32, baseline: u32, font_size: f32) -> Self {
        let cell_w = cell_w.max(1);
        let cell_h = cell_h.max(1);
        let thickness = ((font_size / 14.0).round() as u32).max(1).min(cell_h);
        let gap = ((font_size * 0.08).round() as u32).max(1);
        let underline_y = (baseline + gap).min(cell_h - thickness);
        let up = (font_size * 0.3).round() as u32;
        let strike_y = baseline
            .saturating_sub(up)
            .saturating_sub(thickness / 2)
            .min(cell_h - thickness);
        Metrics {
            cell_w,
            cell_h,
            baseline: baseline.min(cell_h),
            font_size,
            thickness,
            underline_y,
            strike_y,
        }
    }

    /// Size in pixels of a screen of this many cells.
    pub fn pixel_size(&self, cols: usize, rows: usize) -> (u32, u32) {
        (cols as u32 * self.cell_w, rows as u32 * self.cell_h)
    }
}
