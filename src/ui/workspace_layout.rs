//! Geometria do mosaico do workspace.
//!
//! Separado de `workspace_flow` porque e calculo puro: entra tamanho do
//! canvas e quantidade de blocos, sai uma lista de vagas. Da para testar sem
//! janela nenhuma.

/// Arruma os blocos da aba ativa em mosaico.
///
/// Os blocos nascem em cascata, que é bom para ver que abriu outro e ruim para
/// trabalhar com três. O mosaico é em grade quase quadrada: mais colunas que
/// linhas, porque a tela é mais larga que alta.
pub(crate) fn tidy(
    canvas_width: f32,
    canvas_height: f32,
    count: usize,
) -> Vec<(f32, f32, f32, f32)> {
    if count == 0 {
        return Vec::new();
    }

    let columns = (count as f32).sqrt().ceil().max(1.0);
    let rows = (count as f32 / columns).ceil().max(1.0);

    const GAP: f32 = 12.0;
    let width = ((canvas_width - GAP * (columns + 1.0)) / columns).max(220.0);
    let height = ((canvas_height - GAP * (rows + 1.0)) / rows).max(140.0);

    (0..count)
        .map(|index| {
            let column = (index as f32) % columns;
            let row = (index as f32 / columns).floor();
            (
                GAP + column * (width + GAP),
                GAP + row * (height + GAP),
                width,
                height,
            )
        })
        .collect()
}
