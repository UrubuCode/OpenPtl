//! Emulador de terminal: bytes do canal SSH viram grade de células.
//!
//! O trabalho pesado é do `alacritty_terminal` — grade, scrollback, seleção e
//! as sequências de escape, que são muitas e cheias de casos de borda. Aqui só
//! alimentamos o parser e traduzimos a grade para o que a interface desenha.

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};

/// Uma faixa de texto com a mesma cor e o mesmo peso.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    /// Índice na paleta ANSI de 16, `-1` para a cor padrão, `-2` para usar o
    /// RGB ao lado. O cubo de 256 e o truecolor chegam já resolvidos em RGB.
    pub foreground: i32,
    pub background: i32,
    pub foreground_rgb: (u8, u8, u8),
    pub background_rgb: (u8, u8, u8),
    pub bold: bool,
    pub inverse: bool,
    /// Quantas células o trecho ocupa. A largura vem daqui e não do texto:
    /// um caractere largo ocupa duas.
    pub cells: i32,
}

/// Uma linha da grade.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub spans: Vec<Span>,
}

/// O `alacritty_terminal` exige um ouvinte de eventos.
///
/// Ignoramos todos de propósito, por enquanto: OSC 52 escreve na área de
/// transferência e o relatório de título vem do servidor — saída de terminal é
/// entrada hostil, e ligar isso sem política é vetor conhecido.
#[derive(Clone)]
struct Silent;

impl EventListener for Silent {
    fn send_event(&self, _event: Event) {}
}

/// A grade de uma sessão.
pub struct Emulator {
    term: Term<Silent>,
    parser: Processor,
}

impl Emulator {
    pub fn new(cols: u16, rows: u16) -> Self {
        let size = TermSize {
            columns: cols.max(1) as usize,
            screen_lines: rows.max(1) as usize,
        };
        Self {
            term: Term::new(Config::default(), &size, Silent),
            parser: Processor::new(),
        }
    }

    /// Alimenta o parser com o que chegou do canal.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(TermSize {
            columns: cols.max(1) as usize,
            screen_lines: rows.max(1) as usize,
        });
    }

    /// A grade visível, agrupada em faixas de mesmo estilo.
    ///
    /// Agrupar aqui e não na interface é o que evita um elemento por célula:
    /// uma linha de 200 colunas vira tipicamente dois ou três trechos.
    pub fn rows(&self) -> Vec<Row> {
        let grid = self.term.grid();
        let columns = grid.columns();
        let mut out = Vec::with_capacity(grid.screen_lines());

        for line in 0..grid.screen_lines() {
            let mut spans: Vec<Span> = Vec::new();

            for column in 0..columns {
                let cell = &grid[Line(line as i32)][Column(column)];

                // A segunda metade de um caractere largo não é desenhada: ela
                // só reserva a célula.
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }

                let style = CellStyle::of(cell);
                let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };

                match spans.last_mut() {
                    Some(last) if style.matches(last) => {
                        last.text.push(cell.c);
                        last.cells += width;
                    }
                    _ => spans.push(style.into_span(cell.c, width)),
                }
            }

            // Espaço à direita não precisa viajar para a interface.
            if let Some(last) = spans.last_mut() {
                if last.text.chars().all(|ch| ch == ' ') && spans.len() > 1 {
                    spans.pop();
                }
            }

            out.push(Row { spans });
        }

        out
    }

    /// Onde está o cursor, em (coluna, linha).
    ///
    /// O programa remoto pediu colagem entre colchetes?
    ///
    /// Quando pede, o conteúdo colado vai envolvido em `ESC[200~` e
    /// `ESC[201~`, e aí o shell o trata como texto em vez de executar.
    pub fn bracketed_paste(&self) -> bool {
        self.term
            .mode()
            .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE)
    }

    pub fn cursor(&self) -> (i32, i32) {
        let Point { line, column } = self.term.grid().cursor.point;
        (column.0 as i32, line.0)
    }
}

/// Tamanho da grade, como o `alacritty_terminal` o quer.
struct TermSize {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

impl From<TermSize> for WindowSize {
    fn from(size: TermSize) -> Self {
        WindowSize {
            num_lines: size.screen_lines as u16,
            num_cols: size.columns as u16,
            cell_width: 1,
            cell_height: 1,
        }
    }
}

/// O estilo de uma célula, já traduzido.
struct CellStyle {
    foreground: i32,
    background: i32,
    foreground_rgb: (u8, u8, u8),
    background_rgb: (u8, u8, u8),
    bold: bool,
    inverse: bool,
}

impl CellStyle {
    fn of(cell: &alacritty_terminal::term::cell::Cell) -> Self {
        let (foreground, foreground_rgb) = translate(cell.fg);
        let (background, background_rgb) = translate(cell.bg);
        Self {
            foreground,
            background,
            foreground_rgb,
            background_rgb,
            bold: cell.flags.contains(Flags::BOLD),
            inverse: cell.flags.contains(Flags::INVERSE),
        }
    }

    fn matches(&self, span: &Span) -> bool {
        span.foreground == self.foreground
            && span.background == self.background
            && span.foreground_rgb == self.foreground_rgb
            && span.background_rgb == self.background_rgb
            && span.bold == self.bold
            && span.inverse == self.inverse
    }

    fn into_span(self, first: char, cells: i32) -> Span {
        Span {
            text: first.to_string(),
            foreground: self.foreground,
            background: self.background,
            foreground_rgb: self.foreground_rgb,
            background_rgb: self.background_rgb,
            bold: self.bold,
            inverse: self.inverse,
            cells,
        }
    }
}

/// Converte a cor do alacritty para o par (índice, RGB) que a interface usa.
///
/// A paleta de 16 fica como índice para o tema poder escolher os tons; o cubo
/// de 256 e o truecolor viram RGB, porque não cabem numa paleta de 16.
fn translate(color: Color) -> (i32, (u8, u8, u8)) {
    match color {
        Color::Named(named) => match named {
            NamedColor::Black => (0, (0, 0, 0)),
            NamedColor::Red => (1, (0, 0, 0)),
            NamedColor::Green => (2, (0, 0, 0)),
            NamedColor::Yellow => (3, (0, 0, 0)),
            NamedColor::Blue => (4, (0, 0, 0)),
            NamedColor::Magenta => (5, (0, 0, 0)),
            NamedColor::Cyan => (6, (0, 0, 0)),
            NamedColor::White => (7, (0, 0, 0)),
            NamedColor::BrightBlack => (8, (0, 0, 0)),
            NamedColor::BrightRed => (9, (0, 0, 0)),
            NamedColor::BrightGreen => (10, (0, 0, 0)),
            NamedColor::BrightYellow => (11, (0, 0, 0)),
            NamedColor::BrightBlue => (12, (0, 0, 0)),
            NamedColor::BrightMagenta => (13, (0, 0, 0)),
            NamedColor::BrightCyan => (14, (0, 0, 0)),
            NamedColor::BrightWhite => (15, (0, 0, 0)),
            _ => (-1, (0, 0, 0)),
        },
        Color::Spec(rgb) => (-2, (rgb.r, rgb.g, rgb.b)),
        Color::Indexed(index) if index < 16 => (index as i32, (0, 0, 0)),
        Color::Indexed(index) => {
            let rgb = xterm256(index);
            (-2, rgb)
        }
    }
}

/// O cubo de 256 cores do xterm, resolvido em RGB.
fn xterm256(index: u8) -> (u8, u8, u8) {
    match index {
        16..=231 => {
            let value = index - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (step(value / 36), step((value / 6) % 6), step(value % 6))
        }
        232..=255 => {
            let level = 8 + (index - 232) * 10;
            (level, level, level)
        }
        _ => (0, 0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(rows: &[Row]) -> String {
        rows.iter()
            .map(|row| {
                row.spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_string()
    }

    #[test]
    fn plain_text_reaches_the_grid() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"ola mundo");
        assert!(text_of(&term.rows()).starts_with("ola mundo"));
    }

    /// Quebra de linha move o cursor, nao concatena.
    #[test]
    fn a_newline_starts_another_row() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"primeira\r\nsegunda");

        let rows = term.rows();
        assert!(rows[0].spans[0].text.starts_with("primeira"));
        assert!(rows[1].spans[0].text.starts_with("segunda"));
    }

    /// Sequencia de cor vira trecho separado, com indice de paleta.
    #[test]
    fn a_color_escape_splits_the_line_into_spans() {
        let mut term = Emulator::new(40, 2);
        term.feed(b"normal\x1b[31mvermelho\x1b[0m");

        let spans = &term.rows()[0].spans;
        assert!(spans.len() >= 2, "esperava varios trechos: {spans:?}");
        assert_eq!(spans[0].foreground, -1, "o primeiro usa a cor padrao");
        assert_eq!(spans[1].foreground, 1, "vermelho e o indice 1");
        assert_eq!(spans[1].text, "vermelho");
    }

    /// Truecolor nao cabe na paleta de 16 e chega resolvido em RGB.
    #[test]
    fn truecolor_arrives_as_rgb() {
        let mut term = Emulator::new(40, 2);
        term.feed(b"\x1b[38;2;10;20;30mcor");

        let span = &term.rows()[0].spans[0];
        assert_eq!(span.foreground, -2, "-2 significa usar o RGB ao lado");
        assert_eq!(span.foreground_rgb, (10, 20, 30));
    }

    /// Negrito e marcado, para a interface escolher o peso.
    #[test]
    fn bold_is_reported() {
        let mut term = Emulator::new(20, 2);
        term.feed(b"\x1b[1mforte");
        assert!(term.rows()[0].spans[0].bold);
    }

    /// Limpar a tela apaga de verdade, e nao so rola.
    #[test]
    fn clearing_the_screen_empties_the_grid() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"sujeira");
        term.feed(b"\x1b[2J\x1b[H");
        assert_eq!(text_of(&term.rows()), "");
    }

    /// Redimensionar mantem o conteudo visivel.
    #[test]
    fn resizing_keeps_the_content() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"persistente");
        term.resize(40, 8);
        assert!(text_of(&term.rows()).contains("persistente"));
    }

    /// O cursor acompanha o que foi escrito.
    #[test]
    fn the_cursor_follows_the_text() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"abc");
        assert_eq!(term.cursor(), (3, 0));
    }
}
