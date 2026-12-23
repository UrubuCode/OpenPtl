# Interface e cofres — o que ficou pendente

Lista de trabalho pedida em 22/12/2026, com o que já foi feito, o que não foi,
e as restrições que eu levantei antes de parar. **Nada aqui está implementado**
salvo onde diz o contrário.

A intenção geral, nas palavras do dono: **simplificar a configuração**. A
referência visual citada é o Termius — faixa de ações no topo, formulário em
gaveta à direita, controles segmentados.

---

## 1. O explorador na faixa nova — FEITO

Commit `0b866d8`. O explorador de arquivos passou a usar `ToolAction` sobre
`Theme.surface` com régua embaixo, em 32px (e não nos 46px da página, porque
um bloco começa em 300px e divide altura com um terminal). Saíram
`ui/pages/files.slint` e `ui/patterns/page-header.slint`, que eram o último
resto do padrão antigo e já não tinham usuário. O laço de binding que o Slint
avisava que podia dar panic foi cortado.

**Só aparece dentro de um bloco SFTP aberto** — por isso não se vê na tela
inicial.

## 2. Cofres: chave de cofre e vista unida — NÃO FEITO

O pedido: ao criar um cofre novo, poder escolher entre **senha mestra** (como
o principal) ou **assinatura, com certificado gerado**. A chave do cofre filho
fica guardada **dentro do cofre principal**, no chaveiro, como uma entrada
oculta do tipo *Vault Key*. Com essas chaves presentes, ao destrancar o
principal a interface mostra **as informações dos dois cofres juntas**, em vez
de obrigar a escolher um.

**As restrições que isto encontra** (todas em `CLAUDE.md`, seção Cofre e
Sincronização):

- `VaultManager` **não sabe que outros cofres existem**; quem escolhe o
  diretório é `VaultRegistry`. A vista unida precisa de alguém acima dos dois.
- **Trocar de cofre tranca o anterior**, e a sessão de sync (`begin_sync` →
  `SyncSession`) cancela a rodada ao trocar. Mostrar dois juntos quer dizer
  **duas rodadas vivas ao mesmo tempo, cada uma com a sua chave** — e foi
  exatamente a ausência disso que já causou o bug de materializar os lotes de
  A dentro de B.
- **Destrancar o principal passa a destrancar o filho.** É o que o desenho
  pede, e é uma mudança real na separação que os cofres existem para dar.
  Precisa estar escrito na tela de criação, não só no código.
- Numa vista unida, **os itens precisam de um campo `vault`**. Se os ids são
  únicos entre cofres é coisa que ninguém conferiu.

## 3. Borda inteira em tela cheia — NÃO FEITO

A borda da janela continua desenhada quando a janela está cheia.

Onde olhar:

- `ui/theme/tokens.slint` — `frame-radius`, `frame-radius-lg` e `frame-border`
  já zeram quando `WindowStore.maximized`. O token está certo.
- `ui/main.slint:199-204` — o contorno da janela, que lê os tokens.
- `ui/block-window.slint:99` e `ui/editor-window.slint:38` — **estes dois não
  leem o token**: usam `Theme.window-radius` direto com um
  `chrome-maximized` próprio. Candidato provável.
- `src/ui/window_flow.rs` — **só existe `maximized`**, lido de
  `window().is_maximized()`. Não há estado de *fullscreen* separado. Se o
  pedido for sobre tela cheia de verdade (F11) e não maximizar, falta o estado
  antes de faltar o desenho.

## 4. O brilho do X de fechar sai da borda — NÃO FEITO

O realce de hover do botão de fechar passa por fora da borda da janela.

Onde olhar: `ui/components/window-control.slint` e `ui/layout/titlebar.slint`.
O `shell` em `ui/main.slint:137-141` tem `clip: true`, mas a barra de título é
irmã dele e não filha, então nada a corta.

## 5. O padrão de faixa nas outras áreas — NÃO FEITO

Hoje só o explorador e as páginas já migradas usam a faixa. Falta o formato
completo que o dono descreveu, igual em **todas** as áreas:

```
| busca / ssh@ip |
| + Nova conexão ▾ (Novo grupo, Novo SSH, Novo SFTP…) | … | [grid/lista] [filtro ▾] |
```

O menu do filtro abre ordenação: A-Z, Z-A, mais novo, mais antigo.

Vale para **conexões, sites, chaves de acesso, chaveiro e hosts conhecidos**.

O vocabulário que **já existe**: `PageToolbar`, `PageBody`, `ToolbarSpacer`,
`ToolbarNote`, `ToolbarStatus` (`ui/patterns/page-toolbar.slint`), `ToolAction`
e `ToolNew` com menu (`ui/components/tool-action.slint`), e `CardGrid`
(`ui/patterns/card-grid.slint`).

O que **falta construir**: o alternador grade/lista, o menu de ordenação, e o
estado de "como esta área está sendo vista" — que é presentacional e, por mais
de um arquivo ler, cabe em `ShellStore`, não numa propriedade por página.

## 6. Hosts conhecidos — NÃO FEITO

- **Não mostrar o caminho do arquivo.** A pessoa não precisa dele; o arquivo é
  resolvido na hora em que o SSH/SFTP precisa.
- **Não é um arquivo visual**: a verdade fica no cofre cifrado.
- **"Novo host conhecido"**, para acrescentar assinaturas à mão.
- No bloco, **não mostrar `IP:PORTA`**: se estiver ligado a uma conexão,
  mostrar o nome dela no lugar.
- Grade/lista e filtros, como todas as áreas.

**Restrição:** o arquivo em texto existe em `vaults/<id>/known_hosts` enquanto
o cofre está aberto **porque o transporte precisa de um arquivo**, e `lock()`
o apaga. Esconder o caminho da interface é cosmético e está certo; o problema
de fundo — outro processo do mesmo usuário acrescentar uma linha durante a
sessão — é um achado de segurança já aberto no `CLAUDE.md`, e o conserto real
é conferir a chave do host no handler do russh, **sem arquivo nenhum**.

## 7. Windows Hello no chaveiro — NÃO FEITO

Gerar chaves com assinatura biométrica.

**A restrição que mais muda o desenho:** uma chave do Windows Hello vive no
TPM, pelo KSP do Microsoft Passport, e **não é exportável por construção** — a
chave privada nunca sai da máquina. Logo:

- ela **não pode** ser um arquivo de chave OpenSSH sincronizado entre
  dispositivos;
- o registro no chaveiro é um **ponteiro** para a chave do TPM, não uma chave;
- ela **não acompanha o cofre** para outro computador, e isso precisa estar
  escrito na hora de criar, não descoberto depois.

É por isso que o Termius lista **Windows Hello e FIDO2 como botões separados**
do "New key": são procedências diferentes, não tipos de chave diferentes.

## 8. Editor de conexão em gaveta — NÃO FEITO

Trocar o editor por uma **gaveta** (como o do chaveiro), com formulário
começando pelo básico.

**Atenção, isto reverte uma decisão registrada.** O `CLAUDE.md` diz hoje:
*"Criar e editar uma conexão é uma tela, `Section::connection-editor`, não um
diálogo"*, com a justificativa de que as opções não cabiam num painel. O
desenho novo resolve isso tirando as opções do caminho em vez de aumentar o
espaço — mas é uma reversão deliberada e precisa ser escrita como tal.

Forma pedida:

- **Rótulo opcional.** Vazio, tenta o hostname da VPS; não conseguindo, mostra
  `IP:porta`.
- **Tipo**: `SSH/SFTP` | `SFTP`, em controle segmentado.
- **Presets quando o campo fica vazio**: porta `22`, usuário `root`.
  Cuidado: `connection_options.bin` guarda *zero e lista vazia querem dizer "o
  que a biblioteca escolher"*, e `connection_options_save` descarta o que for
  igual ao padrão. Preset que se grava congela uma escolha que a pessoa não
  fez.
- **Senha**: campo com seta ao lado abrindo um menu para escolher do chaveiro.
  Senha digitada ali **também entra no chaveiro**. O objetivo é separar a ação
  do conteúdo.

### Entradas ocultas do chaveiro

Senhas de protocolo, *vault keys* e afins entram no chaveiro **ocultas**,
porque são valores criados para um fim específico e não itens que a pessoa
administra. Um filtro "mostrar entradas ocultas" as revela. **Dá para
remover**, mas avisando **duas vezes** que isso pode invalidar o login.

---

## O que eu faria primeiro

Os itens 3 e 4 são pequenos, visíveis e não dependem de decisão nenhuma — são
os mais baratos. O item 5 (faixa nas áreas) é o que mais muda a sensação de
uso e reaproveita vocabulário que já existe. Os itens 2, 7 e 8 têm cada um uma
decisão de fundo a tomar antes do código, e as três estão escritas acima.
