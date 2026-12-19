//! Editor de texto remoto, desenhado pelo `cosmic-text`.
//!
//! O Slint não estiliza texto por trecho: o `TextEdit` dele pinta a caixa
//! inteira de uma cor só. Por isso o editor rasteriza num buffer de pixels
//! que o Slint mostra como imagem — foi assim que a versão anterior do
//! produto funcionava, e continua sendo o caminho mais curto para realce.
//!
//! O `SyntaxEditor` do cosmic-text faria quase tudo isto sozinho, e ficou de
//! fora: ele liga o syntect com as features padrão, que trazem o Oniguruma,
//! uma biblioteca C. A árvore deste projeto não tem C novo, e não é por um
//! editor que ela vai passar a ter. O realce vem do syntect com
//! `regex-fancy`, aplicado à mão.

mod highlight;

use cosmic_text::{
    Action, Attrs, Buffer, Color, Edit, Editor, Family, FontSystem, Metrics, Shaping, SwashCache,
};

pub use highlight::Palette;

/// Um arquivo aberto para edição.
pub struct TextEditor {
    fonts: FontSystem,
    cache: SwashCache,
    editor: Editor<'static>,
    highlighter: highlight::Highlighter,
    /// O caminho remoto, que também diz qual gramática usar.
    path: String,
    /// O conteúdo como veio do servidor, para saber se mudou.
    original: String,
    width: u32,
    height: u32,
}

/// Altura da linha em relação ao corpo da fonte.
const LINE_SPACING: f32 = 1.35;

impl TextEditor {
    /// Abre um conteúdo. `path` decide a gramática do realce.
    pub fn open(path: &str, contents: &str, font_size: f32) -> Self {
        let fonts = FontSystem::new();
        let metrics = Metrics::new(font_size, font_size * LINE_SPACING);
        let buffer = Buffer::new_empty(metrics);
        let mut editor = Editor::new(buffer);

        editor.with_buffer_mut(|buffer| {
            buffer.set_text(
                contents,
                &Attrs::new().family(Family::Monospace),
                Shaping::Advanced,
                None,
            );
        });

        let mut editor = Self {
            fonts,
            cache: SwashCache::new(),
            editor,
            highlighter: highlight::Highlighter::new(),
            path: path.to_string(),
            original: contents.to_string(),
            width: 0,
            height: 0,
        };

        editor.restyle();
        editor
    }

    /// O texto atual, pronto para voltar ao servidor.
    pub fn text(&self) -> String {
        self.editor.with_buffer(|buffer| {
            let mut out = String::new();
            for (index, line) in buffer.lines.iter().enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                out.push_str(line.text());
            }
            out
        })
    }

    /// Mudou desde que abriu?
    ///
    /// Comparar o texto, e não contar as edições: digitar e apagar devolve o
    /// arquivo ao que era, e marcar isso como alterado faria o usuário salvar
    /// por nada — ou hesitar em fechar sem motivo.
    pub fn dirty(&self) -> bool {
        self.text() != self.original
    }

    /// O arquivo que está aberto.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// O conteúdo foi gravado: o que está na tela passa a ser o original.
    pub fn mark_saved(&mut self) {
        self.original = self.text();
    }

    /// Onde o cursor está, em linha e coluna, contando de 1.
    pub fn cursor(&self) -> (usize, usize) {
        let cursor = self.editor.cursor();
        let column = self.editor.with_buffer(|buffer| {
            buffer
                .lines
                .get(cursor.line)
                .map(|line| {
                    line.text()[..cursor.index.min(line.text().len())]
                        .chars()
                        .count()
                })
                .unwrap_or(0)
        });
        (cursor.line + 1, column + 1)
    }

    /// Acompanha o tema do produto.
    ///
    /// O realce tem tema proprio: o claro sobre fundo escuro perde contraste
    /// justamente nos comentarios, que ja sao discretos de proposito. Trocar
    /// obriga a repintar, porque as cores vivem nos atributos de cada linha.
    pub fn set_dark(&mut self, dark: bool) {
        if self.highlighter.is_dark() == dark {
            return;
        }
        self.highlighter.set_dark(dark);
        self.restyle();
    }

    /// Rola o texto.
    ///
    /// O sinal é invertido: a roda para cima dá deslocamento positivo e deve
    /// mostrar as linhas ANTERIORES, que é o contrário de mover a janela.
    pub fn scroll(&mut self, delta_pixels: i32) {
        if delta_pixels == 0 {
            return;
        }
        self.editor.action(
            &mut self.fonts,
            Action::Scroll {
                pixels: -delta_pixels as f32,
            },
        );
    }
    /// A área de desenho, em pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Redimensiona a área de desenho.
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;

        self.editor.with_buffer_mut(|buffer| {
            buffer.set_size(Some(width as f32), Some(height as f32));
        });
    }

    /// Aplica uma ação de edição.
    pub fn act(&mut self, action: Action) {
        self.editor.action(&mut self.fonts, action);

        // O realce é por linha e depende do conteúdo dela: refazer só depois
        // de a ação ter mudado o texto mantém as cores em dia sem segurar a
        // tecla esperando o parser.
        self.restyle();
    }

    /// Reaplica o realce em todas as linhas.
    ///
    /// Inteiro e não incremental: o estado do parser de uma linha depende das
    /// anteriores — abrir um comentário de bloco recolore o resto do arquivo —
    /// e um realce incremental errado é pior que nenhum.
    fn restyle(&mut self) {
        let path = self.path.clone();
        let highlighter = &mut self.highlighter;
        let fonts = &mut self.fonts;

        self.editor.with_buffer_mut(|buffer| {
            highlighter.apply(&path, buffer, fonts);
        });
    }

    /// Desenha num buffer RGBA, pronto para virar imagem.
    ///
    /// Devolve pixels pré-multiplicados? Não: o Slint espera RGBA direto, e o
    /// fundo é opaco, então a questão não aparece.
    pub fn render(&mut self, palette: Palette) -> Vec<u8> {
        let width = self.width.max(1) as usize;
        let height = self.height.max(1) as usize;
        let mut pixels = vec![0u8; width * height * 4];

        let background = palette.background;
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[0] = background.r();
            pixel[1] = background.g();
            pixel[2] = background.b();
            pixel[3] = 255;
        }

        self.editor.draw(
            &mut self.fonts,
            &mut self.cache,
            palette.text,
            palette.cursor,
            palette.selection,
            palette.selected_text,
            |x, y, w, h, color| {
                blend(&mut pixels, width, height, x, y, w, h, color);
            },
        );

        pixels
    }
}

/// Mistura um retângulo de cor no buffer.
///
/// O `cosmic-text` entrega o glifo já com antialias no alfa, então a mistura
/// tem de ser feita aqui: escrever a cor direto deixaria a borda das letras
/// serrilhada.
#[allow(clippy::too_many_arguments)]
fn blend(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    color: Color,
) {
    let alpha = color.a() as u32;
    if alpha == 0 {
        return;
    }

    for row in 0..h as i32 {
        let py = y + row;
        if py < 0 || py as usize >= height {
            continue;
        }

        for column in 0..w as i32 {
            let px = x + column;
            if px < 0 || px as usize >= width {
                continue;
            }

            let offset = (py as usize * width + px as usize) * 4;
            let target = &mut pixels[offset..offset + 4];
            target[0] = mix(target[0], color.r(), alpha);
            target[1] = mix(target[1], color.g(), alpha);
            target[2] = mix(target[2], color.b(), alpha);
            target[3] = 255;
        }
    }
}

fn mix(under: u8, over: u8, alpha: u32) -> u8 {
    ((over as u32 * alpha + under as u32 * (255 - alpha)) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_survives_a_round_trip() {
        let editor = TextEditor::open("/etc/nginx.conf", "server {\n  listen 80;\n}", 14.0);
        assert_eq!(editor.text(), "server {\n  listen 80;\n}");
        assert!(!editor.dirty());
    }

    /// Digitar e desfazer devolve o arquivo ao que era, e isso NAO e alterado:
    /// marcar como sujo faria o usuario salvar por nada.
    #[test]
    fn returning_to_the_original_is_not_dirty() {
        let mut editor = TextEditor::open("/tmp/a.txt", "abc", 14.0);
        editor.act(Action::Insert('x'));
        assert!(editor.dirty());
        editor.act(Action::Backspace);
        assert!(!editor.dirty());
    }

    #[test]
    fn saving_makes_the_current_text_the_new_original() {
        let mut editor = TextEditor::open("/tmp/a.txt", "abc", 14.0);
        editor.act(Action::Insert('x'));
        assert!(editor.dirty());
        editor.mark_saved();
        assert!(!editor.dirty());
        assert_eq!(editor.text(), "xabc");
    }

    /// Mistura sobre fundo opaco: alfa zero nao escreve, alfa cheio substitui.
    #[test]
    fn a_glyph_edge_blends_instead_of_replacing() {
        assert_eq!(mix(0, 255, 0), 0);
        assert_eq!(mix(0, 255, 255), 255);
        assert_eq!(mix(0, 255, 128), 128);
        assert_eq!(mix(100, 200, 0), 100);
    }
}
