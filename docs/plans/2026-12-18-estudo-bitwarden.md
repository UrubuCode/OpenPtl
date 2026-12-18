# Estudo da extensão do Bitwarden: o que falta na nossa

Leitura do código de `bitwarden/clients` no commit `b02a5f7` (clone parcial de
estudo) comparada com a extensão do OpenPtl na branch `new-update`. Só estudo:
nada foi copiado, nada do clone foi executado, e nenhum arquivo existente do
OpenPtl foi alterado. A pasta `bitwarden_license` não foi lida.

## Como ler este documento

Marcação de origem:

- **[lido]** — confirmado por mim, abrindo o arquivo na linha citada.
- **[leitor]** — levantado por um leitor auxiliar que abriu o arquivo e devolveu
  a referência; não reabri todas. As que reabri e conferiram estão como
  **[leitor, conferido]**.
- **[suposição]** — inferência ou conhecimento geral, não verificado no código.

Caminhos do Bitwarden: `ab/` = `apps/browser/src/`, `A/` = `apps/browser/src/autofill/`,
`libs/` a partir da raiz do clone. Caminhos do OpenPtl são relativos à raiz do
repositório.

Limites da leitura: `libs/components` (tabela, menus, busca) não foi aberto; a
criptografia do canal com o aplicativo desktop do Bitwarden fica num SDK que
não está no clone; os scripts de preenchimento de cartão e identidade não
foram lidos em detalhe; os valores padrão das *feature flags* não estão no
clone.

O **grupo 1** (criar, editar e excluir pela extensão, trancar, atalhos, menu do
botão direito, código 2FA) está sendo implementado em outra sessão. Li os
arquivos como estavam no momento (`extension/quick.js`, `fill-tab.js`,
`editor.js`, `prefs.js`, `src/backend/browser/items.rs`); o que aponto sobre
eles pode já ter mudado.

## 1. Tabela de lacunas

Valor: alto, médio, baixo. Tamanho: P (até um dia), M (alguns dias), G (semanas).

### 1.1 Popup

| Função | Como é no Bitwarden | O que temos | Valor | Tam. | Dependências |
| --- | --- | --- | --- | --- | --- |
| Cofre inteiro na janela | Três seções: sugestões para a aba, favoritos, todos; com busca, tudo vira uma seção só. Lista virtualizada, sem limite. `ab/vault/popup/services/vault-popup-list-table.service.ts:183-207` [leitor] | Só os logins do site aberto (`extension/vault.js`, `listar` com origem) | alto | M | Decisão de entregar resumo de todo o cofre à extensão; pedido novo no canal |
| Busca | Termos precisam aparecer em nome, usuário (subtítulo), host dos endereços ou notas; sem acento e sem maiúsculas; mínimo 2 caracteres; 100 ms de espera. Prefixo `>` liga busca avançada. `libs/common/src/vault/services/search.service.ts:108-171,206-208` [leitor] | Não há | alto | P | Cofre inteiro. Buscar em notas exige fazer a busca no aplicativo, para a nota não sair do cofre |
| Favoritos | Estrela no formulário e no menu da linha; seção própria, sem repetir o que já é sugestão. `ab/vault/popup/services/vault-popup-items.service.ts:233-239` [leitor] | Campo `favorite` já existe em `SiteLogin` (`src/libs/models/site_logins.rs:43`), sem tela | médio | P | Cofre inteiro |
| Ordem das sugestões | Último uso mais recente, depois nome. `ab/autofill/background/overlay.background.ts:594,620` [lido] | Por título (`src/libs/vault/site_logins.rs:33`) | médio | P | Guardar "último uso" fora de `site_logins.bin` (formato posicional) |
| Preencher item de outro endereço | Diálogo mostra sites salvos e o site atual; botões "preencher e salvar este site", "só preencher", cancelar. `ab/vault/popup/components/vault/autofill-confirmation-dialog/…component.html:85-101` [leitor] | Impossível: o aplicativo recusa item que não casa com a origem (`items.rs:53-56`) | médio | M | Cofre inteiro. Só "salvar este site e preencher"; "só preencher" enfraquece a nossa garantia |
| Detalhes do item | Usuário, senha com revelar e contagem de caracteres, 2FA com contagem regressiva, cada endereço com abrir e copiar, notas, campos personalizados, datas de criação, edição e troca de senha. `libs/vault/src/cipher-view/cipher-view.component.html:15-118` [leitor] | Usuário, senha, site (`extension/detail.js`); 2FA no grupo 1 | médio | P | Datas já existem (`created_at`, `updated_at`) |
| Histórico de senhas | Ao salvar com senha diferente, a anterior entra no início com a data; máximo 5. `libs/common/src/vault/services/cipher.service.ts:1622-1669` [leitor, conferido] | Não há: salvar sobrescreve (`src/libs/vault/site_logins.rs:67`) | alto | M | Arquivo `.bin` novo; **pré-requisito da oferta de atualizar senha** |
| Lixeira | Excluir é reversível; restaurar e apagar de vez numa tela. `ab/vault/popup/components/vault/item-more-options/…component.ts:449` [leitor] | Exclusão definitiva com um segundo clique (`extension/editor.js:89-104`) | médio | M | Estado "na lixeira" em arquivo novo ou no diário |
| Rascunho que sobrevive | Formulário em edição e última tela ficam guardados no fundo por 2 min depois de o popup fechar. `ab/platform/services/popup-view-cache-background.service.ts:62-76` [leitor] | Fechar o popup perde o que foi digitado (`extension/editor.js:27-34`) | alto | P | `storage.session`; nunca em disco |
| Formulário em janela separada | "Novo login" vindo da página abre janela própria, com "salvar e preencher". `ab/vault/popup/utils/vault-popout-window.ts:91-144` [leitor] | Só o popup, que fecha ao perder o foco | médio | M | Rascunho que sobrevive resolve boa parte |
| Regra por endereço | Por endereço: padrão, domínio base, host, exato, nunca, começa com, expressão regular; as duas últimas pedem confirmação. `libs/vault/src/cipher-form/components/autofill-options/uri-option.component.ts:173-222,376-392` [leitor] | Três regras no cofre (`SiteMatch`), mas a extensão só oferece uma caixa "exato" para todos os endereços | médio | P | Ver defeito D2 |
| Domínios equivalentes | A regra de domínio base considera grupos de domínios do mesmo dono. `libs/common/src/vault/models/view/login-uri.view.ts:166-188` [leitor] | Não há | baixo | M | Lista mantida por nós |
| Pedir a senha mestre de novo por item | Antes de abrir, editar, copiar, preencher ou excluir itens marcados. `libs/vault/src/services/password-reprompt.service.ts:42-53` [leitor] | Não há | médio | M | Marca por item em arquivo novo; conferência no aplicativo |
| Campos personalizados | Texto, oculto, caixa de seleção, vinculado; preenchidos por nome do campo. `A/services/autofill.service.ts:679-733` [leitor] | Não há | baixo | G | Arquivo novo; detecção nova |
| Captura de QR do 2FA | Fotografa a aba visível e lê o QR `otpauth:`. `ab/vault/popup/services/browser-totp-capture.service.ts:15-27` [leitor] | Colar a chave à mão | baixo | M | Leitor de QR sem biblioteca externa |
| Conferir vazamento da senha | Botão no formulário; mostra "exposta N vezes". `libs/vault/src/cipher-form/components/login-details-section/…component.ts:399-418` [leitor] | Não há | baixo | P | Consulta a serviço externo: decidir se queremos |
| Estados vazios com ação | Cofre vazio oferece importar; busca vazia, "limpar busca". `libs/vault/src/components/empty-vault/empty-vault.component.html:17-45` [leitor] | "Nenhum login para este site", sem ação (grupo 1 acrescenta "novo login") | médio | P | — |
| Abrir o site | Botão por endereço; duplo clique na linha abre e fecha o popup. `…vault-popup-list-table.service.ts:351-375` [leitor] | Não há | baixo | P | Cofre inteiro |

### 1.2 Na página

| Função | Como é no Bitwarden | O que temos | Valor | Tam. | Dependências |
| --- | --- | --- | --- | --- | --- |
| Lista colada no campo | Ver seção 2.1. Desligada por padrão: `libs/common/src/autofill/services/autofill-settings.service.ts:62-67` [leitor, conferido] | Ícone que abre o popup (`extension/inline.js`) | alto | G | Detecção nova (1.3); página da extensão em quadro isolado; permissão de todos os sites |
| Filtrar a lista pelo que foi digitado | Opcional, desligado por padrão; com "mostrar todos". `overlay.background.ts:688-730` [lido] | — | baixo | P | Lista no campo |
| Gerador no campo de senha nova | Em campo de cadastro ou senha nova a lista oferece uma senha gerada, com "gerar outra". `overlay.background.ts:3793-3829` [lido] | Gerador só no popup | médio | M | Lista no campo; qualificação de campo |
| Oferta de salvar | Ver seção 2.2 | Não há | alto | G | Detecção nova; histórico de senhas |
| Oferta de atualizar | Ver seção 2.2 | Não há | alto | M | Oferta de salvar; histórico de senhas |
| Sites ignorados | Mapa por hostname exato, conferido ao armar a aba e a cada envio; tela de gerenciar. `A/background/overlay-notifications.background.ts:211-239` [leitor] | Não há | médio | P | Oferta de salvar |
| Domínios bloqueados | Nenhum script é injetado em host bloqueado: sem coleta, lista, aviso nem preenchimento. `ab/platform/services/browser-script-injector.service.ts:44-51,90-119` [leitor] | Não há | médio | P | — |

### 1.3 Detecção e preenchimento

| Função | Como é no Bitwarden | O que temos | Valor | Tam. | Dependências |
| --- | --- | --- | --- | --- | --- |
| Login em duas etapas | Página só com usuário: o campo vale se é o único elegível, com desempate por título "sign in" e recusa de newsletter. Página só com senha é aceita. `A/services/inline-menu-field-qualification.service.ts:447-470,521-572` [leitor] | Sem campo de senha não preenche nada (`extension/fill.js:30`) | alto | M | Qualificação de campo |
| Campos sem `<form>` | A coleta procura campos, não formulários; `form: null` segue heurística própria. `A/services/collect-autofill-content.service.ts:180-198,1112` [leitor] | Funciona por acaso: `field.form === secret.form` é `null === null`, o que aceita qualquer campo de texto anterior (defeito D6) | alto | M | — |
| Quadros (iframe) | Roda em cada quadro; quadro cuja URL não casa com o item é "não confiável": negado no automático, `confirm()` no manual. `A/services/autofill.service.ts:1583-1605` [leitor] | Só o quadro principal (`extension/fill-tab.js:28-33`) | médio | M | Conferir a origem **do quadro** no aplicativo, não a da aba |
| Shadow DOM | Atravessa raiz aberta e fechada (`chrome.dom.openOrClosedShadowRoot` no Chrome, propriedade do elemento no Firefox), até 4 níveis e 256 hosts. `A/services/dom-query.service.ts:532-567` [leitor] | `querySelectorAll("input")` não entra em shadow root | médio | M | — |
| Campo montado depois | `MutationObserver` sem observar `class`, recoleta em tempo ocioso, espera de 1 s estendida até 5 s; mudança de URL limpa o cache. `collect-autofill-content.service.ts:1703-1806,1985-2018` [leitor] | Preenche o que existe no instante do clique; o ícone reobserva a cada 100 ms (defeito D7) | médio | M | — |
| Troca de senha e cadastro | Senha com `new-password` ou palavras de cadastro vira "senha nova"; com `current-password` no mesmo formulário, as outras senhas são poupadas. `autofill.service.ts:2767-2903` [leitor] | Só evita `autocomplete="new-password"` | médio | P | Qualificação de campo |
| Campo de 2FA | `one-time-code` ou palavras-chave; exclui código de recuperação; um dígito por campo quando os campos são tantos quantos os dígitos. `autofill.service.ts:1351,3025-3073` [leitor] | Grupo 1 copia o código; não preenche | médio | M | Qualificação de campo |
| Campo "mostrar senha" | Campo de texto com `autocomplete` de senha ou rótulo de senha conta como senha. `inline-menu-field-qualification.service.ts:1084-1164` [leitor] | Só `type=password` | baixo | P | — |
| Sequência de eventos | `click`, `focus`, `keydown`, `keyup`, valor, `keydown`, `keyup`, `input`, `change`, 20 ms entre ações; não toca em campo que já tem o valor. `A/services/insert-autofill-content.service.ts:128-147,207-212,238-281` [leitor] | `focus`, valor, `input`, `change` (`extension/fill.js:18-23`) | médio | P | Testar em sites reais |
| Aviso de http | Item salvo em https, página em http com campo de senha: `confirm()`. `insert-autofill-content.service.ts:69-84` [leitor] | Mais forte: o aplicativo nem entrega (`src/libs/site_match.rs:15-20`) | — | — | Nada a fazer |
| Regras de alvo por site | Seletores por site baixados periodicamente substituem a heurística ("fill assist"). `A/services/targeting-rules-data.service.ts:66-105` [leitor] | Não há | baixo | G | Não recomendo: exige manter lista |

### 1.4 Fundo

| Função | Como é no Bitwarden | O que temos | Valor | Tam. | Dependências |
| --- | --- | --- | --- | --- | --- |
| Menu por item | Submenus preencher, copiar usuário, senha e 2FA; cada login do site é uma entrada "nome (usuário)", por último uso. Refeito ao trocar de aba e ao trancar. `A/browser/cipher-context-menu-handler.ts:26-124` [leitor] | Grupo 1: cinco entradas fixas; com mais de um login abre o popup (`extension/quick.js:11-17,71`) | médio | M | Ler a URL de qualquer aba: permissão `tabs` ou de todos os sites |
| Menu com cofre trancado ou vazio | Trancado: uma entrada "destrancar"; sem item: "sem logins" desabilitada e "adicionar login". `A/browser/main-context-menu-handler.ts:124-177,402-418` [leitor] | Entradas sempre iguais | baixo | P | Menu por item |
| Repetir a ação depois de destrancar | Clique ou atalho com cofre trancado abre a janela de destravar, guarda o pedido e o repete **na aba original**. `ab/background/commands.background.ts:72-87,137-155` [leitor] | Abre o popup; o usuário recomeça (`quick.js:67-70`) | médio | P | `storage.session` com aba e origem; reconferir a origem ao repetir |
| Atalho que percorre os logins | Repetir o atalho passa para o login seguinte do site. `A/orchestration/default-orchestrator.ts:379-383,498-503` [leitor] | Com mais de um login abre o popup | médio | P | Guardar posição por aba |
| Número no ícone | Quantos itens preenchíveis há para a aba; nada se zero; "9+" acima de nove; some com cofre trancado; ligado por padrão. `A/services/autofill-badge-updater.service.ts:55-71` [leitor, conferido] | Não há (o ícone só pisca "ok"/"!") | médio | M | Permissão para ler a URL das abas; o aplicativo responde contagem sem segredo |
| Autenticação HTTP | Só `basic` e `digest`, só navegação principal, nunca proxy, host do desafio igual ao da URL; **nunca preenche sozinho**: abre janela para escolher; só itens marcados para isso. `A/background/web-request.background.ts:50-58,190-227,379-469` [leitor] | Não há | baixo | G | `webRequest` + `webRequestAuthProvider` (Chrome) ou `webRequestBlocking` (Firefox); todos os sites |
| Bloqueio por tempo | Imediato, 1 a 240 min, personalizado, ao reiniciar (padrão), ao bloquear o sistema, nunca; ação trancar ou sair; confere a cada 10 s com alarmes de reserva. `libs/common/src/key-management/vault-timeout/services/vault-timeout.service.ts:49-55,108-122` [leitor] | O bloqueio é do aplicativo (`IdleClock`); a extensão não tem ajuste próprio | baixo | P | Mostrar na extensão o ajuste do aplicativo já basta |
| Trancar ao bloquear a tela | `chrome.idle` no estado `locked` tranca. `ab/background/idle.background.ts:52-84` [leitor] | Não verifiquei o lado do aplicativo [suposição: não há] | médio | M | No aplicativo, não na extensão |
| Desligar o gerenciador do navegador | Permissão opcional `privacy`; grava `false` em `passwordSavingEnabled` e no preenchimento de endereço e cartão. `ab/platform/browser/browser-api.ts:1075-1089` [leitor] | Não há: com a oferta de salvar, o usuário verá dois avisos | médio | P | Permissão opcional `privacy` |

### 1.5 Chaves de acesso

| Função | Como é no Bitwarden | O que temos | Valor | Tam. | Dependências |
| --- | --- | --- | --- | --- | --- |
| Criar e usar passkey | Ver seção 2.4 | Não há | médio | G | Arquivo `.bin` próprio; script no mundo da página; janela de confirmação; assinatura ES256 no aplicativo |

### 1.6 Gerador, importação, ajustes, acessibilidade

| Função | Como é no Bitwarden | O que temos | Valor | Tam. | Dependências |
| --- | --- | --- | --- | --- | --- |
| Histórico do gerador | Até 200 senhas geradas, cifradas, com "limpar"; o menu e o atalho também gravam. `libs/tools/generator/extensions/history/src/local-generator-history.service.ts:30,58-59`; `ab/background/main.background.ts:2462-2494` [leitor] | Não há: senha gerada por atalho some da área de transferência em 30 s (defeito D5) | alto | P | Guardar no aplicativo, não no navegador |
| Mínimos e limites | Tamanho 5 a 128 (padrão 14); mínimo de números e de símbolos de 0 a 9. `libs/tools/generator/core/src/data/default-password-boundaries.ts:2-15` [leitor] | 8 a 64, padrão 20; ao menos um de cada grupo; oito símbolos (`extension/password.js:3-8`) | baixo | P | — |
| Frase-senha | 3 a 20 palavras (padrão 6), separador, capitalizar, incluir número. `…/default-passphrase-boundaries.ts:2-5` [leitor] | Não há | médio | P | Lista de palavras em português |
| Nome de usuário e e-mail | Palavra aleatória, e-mail com `+`, catch-all, seis serviços de encaminhamento. `libs/tools/generator/core/src/data/integrations.ts:22-29` [leitor] | Não há | baixo | M | — |
| Medidor de força | Não encontrado no gerador deles [leitor] | **Temos** (`extension/generator.js:14-18`) | — | — | Ponto a nosso favor |
| Importar | 73 formatos, entre eles CSV de Chrome, Firefox, Safari e Edge, 1Password, LastPass, KeePass. `libs/importer/src/models/import-options.ts:70-857` [leitor] | Não há para logins de site | alto | M | Fazer no aplicativo. Começar por CSV de Chrome/Firefox e JSON do Bitwarden |
| Exportar | JSON, CSV, JSON cifrado por senha, ZIP com anexos; confirma a identidade antes. `libs/tools/export-vault-core/src/services/vault-export.service.ts:111-118` [leitor] | Não verifiquei o aplicativo | médio | M | No aplicativo |
| Limpar área de transferência | Nunca, 10, 20, 30 s, 1, 2, 5 min; padrão 5 min; só limpa se ainda for o que copiou. `autofill-settings.service.ts:126-134` [leitor, conferido] | 30 s, 1 min, 5 min, nunca; padrão 30 s; mesma regra | — | — | Equivalente |
| Aparência | Largura 380/480/600, modo compacto, ícones dos sites, animações, cópia rápida. `ab/platform/browser/popup-view.ts:6-10` [leitor] | Tema claro/escuro/sistema | baixo | P | Ícone de site vaza o host a um servidor: não recomendo |
| Painel lateral | `sidebar_action` no Firefox; no Chrome a entrada existe mas aponta para página "desativada". `ab/manifest.v3.json:112-114,181-197` [leitor] | Não há | baixo | M | — |
| Leitor de tela | Região `role="alert"` anuncia a lista no campo; anúncios de carregando e carregado; rótulos em todos os botões de ícone. `A/overlay/inline-menu/iframe-content/autofill-inline-menu-iframe.service.ts:109-125` [lido] | Rótulos nos botões e `role="status"` no aviso; sem anúncio de mudança de tela | médio | P | — |
| Teclado na lista do campo | Seta para baixo abre e foca a lista; setas percorrem; Tab sai para o campo seguinte; Esc fecha. `A/services/autofill-overlay-content.service.ts:796-823` [lido] | — | médio | — | Lista no campo |
| Idiomas | 64 pastas em `ab/_locales` [leitor] | Só português, texto fixo no código | baixo | M | Extrair textos |

## 2. Como o Bitwarden faz, em detalhe

### 2.1 Lista colada no campo

**Quando aparece** [lido]
- Três modos: desligado (padrão), ao focar o campo, ao clicar no ícone
  (`overlay.background.ts:2611-2626`). Com campo vazio no modo "ao focar",
  abre botão e lista; nos demais, só o botão.
- Só em campos qualificados como login, cadastro, cartão, identidade ou chave
  SSH (`autofill-overlay-content.service.ts:1202-1269`). `textarea` e os tipos
  ignorados ficam fora (`A/services/autofill-constants.ts:249-252`).
- Nunca em quadro com `sandbox`, nem em campo oculto, somente leitura ou
  desabilitado (`autofill-overlay-content.service.ts:258-277`). Campo oculto
  ganha um ouvinte de reserva e é reavaliado ao receber foco (`:1411-1422`).
- Fecha quando a aba fica oculta (`:1849-1853`) e reposiciona com rolagem
  (a cada 50 ms no máximo) e redimensionamento (`:1865-1920`).

**O que traz** [lido]
- Com cofre trancado: um botão "destrancar", que abre a janela de destravar e
  reabre a lista depois (`overlay.background.ts:2701-2738`).
- Logins do site por último uso e depois nome (`:594`), seis por página com
  carga ao rolar (`A/overlay/inline-menu/pages/list/autofill-inline-menu-list.ts:84`).
- Por item: nome, usuário, ícone, código 2FA se o campo é de 2FA, e passkey
  quando há (`overlay.background.ts:998-1026`). **A senha nunca vai para a
  lista.** O item é identificado por um rótulo descartável
  (`inline-menu-cipher-N`, `:540`), não pelo identificador do cofre.
- Sem item: "novo login", que abre o formulário em janela separada com o que
  já foi digitado e "salvar e preencher" (`:3096-3146`).
- Em campo de senha nova: uma senha gerada pronta para preencher (`:3793-3829`).

**Teclado** [lido]: seta para baixo no campo abre e foca a lista; Esc fecha;
dentro da lista, setas, Tab e Esc, sempre recusando evento que não veio do
usuário (`autofill-overlay-content.service.ts:796-823`;
`A/overlay/inline-menu/pages/shared/autofill-inline-menu-page-element.ts:160-180`).

**Proteção contra a página** [lido]
- Elemento hospedeiro com **nome sorteado** no Chrome (`div` no Firefox),
  `popover="manual"` para ficar na camada de topo, e shadow root fechado
  (`A/overlay/inline-menu/content/autofill-inline-menu-content.service.ts:327-351`;
  `…/iframe-content/autofill-inline-menu-iframe-element.ts:14`).
- Dentro, um iframe de página da extensão; dentro dele, outro iframe com
  `sandbox="allow-scripts"` que desenha a lista
  (`A/overlay/inline-menu/pages/menu-container/autofill-inline-menu-container.ts:62-69`).
- Mensagens: chave por aba sorteada no fundo e exigida em toda mensagem
  (`overlay.background.ts:3661-3662,3845-3848`); o quadro do meio só aceita
  mensagem do pai ou do iframe que ele mesmo criou, e este precisa mandar um
  token de sessão (`autofill-inline-menu-container.ts:208-246,294-300`).
- Todo clique e tecla exige `isTrusted` (`A/utils/event-security.ts:10-12`,
  usado em `autofill-inline-menu-list.ts:336,1398,1439`).
- Estilo: um observador desfaz qualquer atributo ou estilo que a página ponha
  no hospedeiro ou no iframe; dez interferências fecham a lista
  (`autofill-inline-menu-iframe.service.ts:504-530`).
- Cobertura: mantém-se como último filho do `body`; se outro elemento insiste
  em ficar por cima, rebaixa o `z-index` dele e, se ele ainda cobrir o centro
  da lista, fecha (`autofill-inline-menu-content.service.ts:701-797`).
- Transparência: fecha se `html` ou `body` têm opacidade até 0,6 (`:672-694`).
- Disputa pela camada de topo: mais de cinco reposicionamentos em 5 s desligam
  a lista na página e mostram um alerta (`:23-32,589-615`).
- Dentro de diálogo modal, a lista é inserida no próprio diálogo, para a
  armadilha de foco não roubar o teclado (`:303-321`).
- Recursos acessíveis à página com `use_dynamic_url`, para o site não
  reconhecer a extensão pelo endereço (`ab/manifest.v3.json:159-173`).
- No preenchimento, o fundo relê a página e decide; a página só diz qual
  rótulo foi clicado (`overlay.background.ts:1562-1640`).

### 2.2 Oferta de salvar e de atualizar

Tudo abaixo é [leitor], salvo indicação. `ONB` = `A/background/overlay-notifications.background.ts`,
`NB` = `A/background/notification.background.ts`, `OCS` = `A/services/autofill-overlay-content.service.ts`.

**Captura**: a cada `input` em campo qualificado, o valor é guardado por papel
(usuário, senha, senha nova) (`OCS:918-1002`). O envio é percebido por `submit`
do formulário, ou por clique, Enter ou espaço num botão próximo com palavra de
login ou de troca de senha; sem `<form>`, sobe pelos ancestrais atrás do botão
(`OCS:525-716`). Os dados ficam no fundo, por aba, em memória, por 60 s.

**Gatilho** (`ONB:150-189` e `:409-430` [lido]): o aviso sai por três caminhos —
uma requisição POST, PUT ou PATCH da aba terminou com 2xx; houve
redirecionamento após o envio; ou **passou 1,5 s desde o envio, mesmo sem
requisição alguma**. Uma resposta fora de 2xx só cancela esse temporizador.

**Decisão** (`NB:927-1133`):
- usuário e senha iguais a um login salvo: silêncio;
- nada casa e há usuário e senha: oferecer salvar;
- mesmo usuário, senha diferente: oferecer atualizar;
- só senha: atualizar, listando todos os logins do site; se não há nenhum,
  salvar sem usuário;
- só usuário: silêncio;
- vários candidatos: uma linha por login, cada uma com seu "atualizar".

**O que evita falso aviso**: campos vazios; campo de busca e de 2FA fora da
captura; site na lista de ignorados (conferido ao armar a aba e a cada envio);
cofre trancado só avisa quando há senha nova; ajuste desligado nem injeta o
script. **O que não evita**: erro de login devolvido com status 200, e POST de
outro domínio.

**Interface**: só no quadro de topo; iframe da extensão dentro de shadow root
fechado, no canto superior direito; mostra nome e usuário, nunca a senha;
expira em 150 s; a confirmação some em 5 s e tem link para o item; o aviso
reaparece depois de navegar, se o domínio é o mesmo (`NB:470-489`).

**"Nunca para este site"**: o fundo tem o comando (`NB:158` [lido]), mas não
achei nenhum botão que o emita na interface atual. A lista existe e é
administrada pelos ajustes.

### 2.3 Detecção e preenchimento

A coleta descreve cada campo (rótulos por `label`, `aria`, `placeholder`,
texto vizinho e célula de tabela) e manda ao fundo, que decide; limite de 200
campos por quadro (`collect-autofill-content.service.ts:956,1058-1121` [leitor]).
"Visível" exige 10×10 px, opacidade a partir de 0,1 inclusive nos ancestrais, e
que o ponto central do campo seja o próprio campo ou o rótulo dele
(`A/services/dom-element-visibility.service.ts:36-229` [leitor]) — isso barra
campo coberto por outro elemento.

Preencher ao carregar a página vem desligado
(`autofill-settings.service.ts:25-28` [leitor, conferido]) e, ligado, só toca
campo vazio, não preenche só o usuário, nem senha nova, nem 2FA, nem quadro não
confiável (`A/orchestration/workflow/plans.ts:42-51` [leitor]).

Envio automático do formulário só existe sob política de organização
(`A/background/auto-submit-login.background.ts:56-123` [leitor]): fora do nosso
caso.

### 2.4 Chaves de acesso

Tudo [leitor]. `F2/` = `A/fido2/`, `SVC/` = `libs/common/src/platform/services/fido2/`.

**Fluxo**: um script no mundo da página troca `navigator.credentials.create` e
`.get` (`F2/content/fido2-page-script.ts:75-87`); fala com o script isolado por
`MessageChannel` novo a cada pedido, com `isTrusted` e origem conferidos
(`F2/content/messaging/messenger.ts:38-126`); o script isolado carimba a
origem e se o quadro é de mesma origem com os ancestrais
(`F2/content/fido2-content-script.ts:141-145`); o fundo usa a aba e o quadro
atestados pelo navegador (`F2/background/fido2.background.ts:366-373`); uma
janela separada pede confirmação e a escolha do item.

**Conferências de origem** (`SVC/fido2-client.service.ts`):
- só `https` ou `localhost` (`:148-154`);
- registro recusado em quadro de outra origem (`:132-137`);
- `rp.id` precisa ser o host ou sufixo dele dentro do mesmo domínio
  registrável, com a lista pública de sufixos incluindo a seção privada
  (`SVC/domain-utils.ts:36-93`); origens relacionadas por
  `/.well-known/webauthn` (`:107-199`);
- política de permissões do quadro e dos ancestrais (`Permissions-Policy` e
  `allow=`), reconstruída no fundo
  (`F2/background/permissions-policy/frame-policy-resolver.ts:59-99`);
- não atua em quadro com `sandbox`, domínio bloqueado ou excluído.

**Criar**: só ES256 por padrão; guarda identificador, chave privada em PKCS#8,
`rpId`, nome do site, identificador e nome do usuário, contador e se é
descobrível (`SVC/fido2-authenticator.service.ts:555-595`); atestado "none".

**Usar**: busca por `rpId` e pela lista permitida; assina; com mediação
condicional, a passkey aparece na lista colada no campo.

**Ponto fraco deles** [leitor, conferido]: a "verificação do usuário" não
verifica nada, salvo se o item pede a senha mestre de novo — o valor pedido
pela página é devolvido como verdadeiro (`ab/autofill/popup/fido2/fido2.component.ts:486-498`).
Se fizermos, a confirmação pode ser de verdade: senha mestre ou Ledger, no
aplicativo.

**Cai para o navegador** quando o recurso está desligado, o usuário pede
("só desta vez" ou "sempre neste site") ou fecha a janela
(`SVC/fido2-client.service.ts:220-226,370-376`).

## 3. Diferenças entre Firefox e Chrome

| Assunto | Firefox | Chrome | Efeito em nós |
| --- | --- | --- | --- |
| Fundo | Script de fundo (tem `document`) | Service worker, sem página. `ab/manifest.v3.json:35-40` [lido] | Já tratado em `extension/clipboard.js:40` |
| Área de transferência no fundo | API direta | Documento `offscreen`; "limpar" escreve `\u0000`. `ab/platform/services/platform-utils/browser-platform-utils.service.ts:243-299` [leitor] | Nós escrevemos um espaço (`extension/offscreen.js`): fica um espaço colável |
| Shadow root fechado | Propriedade `openOrClosedShadowRoot` do elemento | `chrome.dom.openOrClosedShadowRoot` [leitor] | Detecção nova precisa dos dois |
| Hospedeiro da lista | `div` comum | Elemento personalizado de nome sorteado [lido] | Idem para a nossa lista |
| Quadro em `sandbox` no manifesto | Não suportado | Páginas da lista declaradas em `sandbox`. `ab/manifest.v3.json:108-111` [leitor] | No Firefox, depender do atributo `sandbox` do iframe |
| `use_dynamic_url` | [suposição] chave ignorada; o endereço da extensão já é sorteado por instalação | Evita reconhecer a extensão pelo recurso | Defeito D8 só pesa no Chrome |
| Autenticação HTTP | `webRequestBlocking` com promessa; porta do desafio vem `-1` | `webRequestAuthProvider` com `asyncBlocking`. `web-request.background.ts:103-131,335-373` [leitor] | Dois caminhos |
| Trancar ao bloquear a tela | Indisponível | Disponível. `ab/key-management/session-timeout/services/browser-session-timeout-type.service.ts:13-42` [leitor] | Fazer no aplicativo evita a diferença |
| Seletor de arquivo | Derruba o popup: importar exige janela ou barra lateral. `ab/tools/popup/guards/file-picker-popout.guard.ts:14-93` [leitor] | No Windows não precisa | Importar no aplicativo evita o problema |
| Passkeys | Registro no mundo da página via `scripting`; sem `featurePolicy`, quem decide é o fundo [leitor] | `world: "MAIN"` | Dois caminhos de teste |
| Desligar gerenciador nativo | Só `passwordSavingEnabled`; pedir a permissão exige gesto | Também endereço e cartão [leitor] | — |
| Barra lateral | `sidebar_action` | Entrada desativada [leitor] | — |
| Abrir o popup por código | [suposição] sem exigência de gesto nas versões que aceitamos | [suposição] `action.openPopup` só a partir do Chrome 127; o nosso mínimo é 126 | Conferir e subir o mínimo |
| Atalhos | Iguais nos dois manifestos: Ctrl+Shift+Y abrir, Ctrl+Shift+L preencher, Ctrl+Shift+9 gerar; trancar sem tecla. `ab/manifest.v3.json:115-158` [leitor, conferido] | Idem | Os nossos são Alt+Shift+O, L e G |

## 4. Correções ao levantamento inicial

Sobre `docs/plans/2026-12-18-extensao-o-que-falta.md`:

1. **"Salvar e preencher" no formulário** — só existe na janela separada aberta
   a partir da página. No popup, salvar um item novo leva aos detalhes e não
   preenche (`ab/vault/popup/components/vault/add-edit/add-edit.component.ts:363-399` [leitor]).
2. **"Novo login sem abrir a janela"** — errado: "novo login" na lista do campo
   fecha a lista e abre o formulário em **janela separada**
   (`overlay.background.ts:3096-3146` [lido]). O que não abre janela é
   escolher um login existente.
3. **Lista colada no campo** — faltou dizer que vem **desligada por padrão**.
4. **"Aviso depois de entrar"** — o aviso não depende de o login dar certo: há
   um temporizador de 1,5 s que dispara mesmo sem requisição
   (`ONB:180-188` [lido]). O plano principal
   (`2026-12-18-extensao-de-navegador.md`, seção 5) afirma que só se oferece
   depois de um POST com sucesso e a aba carregar: está incompleto.
5. **"Lista de sites ignorados"** — a lista existe, mas o botão "nunca para
   este site" não aparece na interface atual do aviso; ela é mantida nos
   ajustes.
6. **Código 2FA** — confere (contagem regressiva, cópia automática ligada por
   padrão), mas lá é recurso pago, e o código também é **preenchido** no campo
   de 2FA, não só copiado.
7. **Número no ícone** — confere; vem ligado por padrão, mostra "9+" e some com
   o cofre trancado.
8. **Atalhos** — além dos quatro, há preencher cartão e identidade. Faltou o
   comportamento: repetir o atalho percorre os logins, e com o cofre trancado o
   pedido é guardado e repetido na aba original.
9. **Menu do botão direito** — faltou: entradas **por item**, "adicionar
   login", "destrancar" quando trancado, preencher cartão e identidade, e o
   ajuste para desligar o menu.
10. **Gerador** — além do listado, e-mail com `+`, catch-all e seis serviços de
    encaminhamento. O gerador deles **não tem medidor de força**; o nosso tem.
11. **"Aviso de senha fraca, repetida ou vazada"** — o que confirmei: botão de
    conferir vazamento no formulário e avisos de "senha em risco" ligados a
    tarefas de organização. Relatório de senhas fracas ou repetidas: não
    encontrei na extensão.
12. **Autenticação HTTP** — existe, mas nunca preenche sozinha: abre uma janela
    de escolha, só para itens marcados, só `basic`/`digest` e só navegação
    principal.
13. **"Documentos" como tipo de item** — não encontrei. Tipos vistos: login,
    cartão, identidade, nota e chave SSH.
14. **"Janela separada ou painel lateral"** — confere; no Chrome o painel
    lateral está declarado mas aponta para uma página desativada.
15. **Preencher ao carregar desligado por padrão** — confere; o ajuste é
    rotulado como experimental.
16. **Faltaram na lista**: histórico de senhas; lixeira; rascunho que sobrevive
    ao fechar o popup; histórico do gerador; gerador dentro do campo de senha
    nova; diálogo de preencher item de outro endereço; pedir a senha mestre de
    novo por item; domínios equivalentes; desligar o gerenciador de senhas do
    navegador; repetir a ação depois de destrancar; captura de QR do 2FA;
    conferir vazamento; proteção contra quadro não confiável.

## 5. Defeitos e riscos na nossa extensão

Todos lidos no nosso código, salvo indicação.

**D1. Programa não pareado consegue tentar destrancar.** Em
`src/backend/browser/requests.rs:159-178`, `Destrancar` e `DestrancarLedger`
são atendidos **antes** de conferir o pareamento (`:179`), porque a lista de
pareados só se lê com o cofre aberto. Qualquer programa do mesmo usuário que
complete o cumprimento com uma chave qualquer pode: gastar as cinco tentativas
(`:19`) e desligar o destravamento pela extensão; fazer o Ledger pedir
confirmação a qualquer hora, e o cofre abre se o usuário confirmar por hábito;
saber se há Ledger (`:237-244`), o que o comentário da linha 105 diz não
acontecer. Não lê segredo nenhum. Correção sugerida: guardar no chaveiro do
sistema um resumo das chaves pareadas e recusar destravamento de chave
desconhecida.

**D2. Editar pela extensão apaga a regra "nunca".** `items.rs:116-130` aplica
uma única regra a todos os endereços, e `:93` resume as regras a um booleano.
Um login com um endereço em "domínio base" e outro em "nunca", editado pela
extensão, volta com os dois em "domínio base": passa a ser oferecido onde o
usuário proibiu. Correção: devolver e receber a regra por endereço, ou
preservar as regras dos endereços que não mudaram.

**D3. Trocar a senha perde a anterior.** `src/libs/vault/site_logins.rs:67`
substitui o registro. Um "atualizar" errado, ou a oferta de atualizar no
futuro, perde a senha antiga sem volta na interface.

**D4. A chave do 2FA sai do cofre a cada edição.** `items.rs:99` manda a
semente do TOTP à extensão para preencher o formulário. Melhor mandar só "tem
chave" e trocar apenas quando o usuário digitar outra. O Bitwarden também
manda; aqui podemos ser melhores.

**D5. Senha gerada por atalho ou pelo menu pode se perder.**
`extension/quick.js:57-60` gera, copia e não guarda em lugar nenhum; a área de
transferência é limpa em 30 s. Quem usar num cadastro e não salvar na hora
fica sem a senha. O Bitwarden grava no histórico do gerador.

**D6. Escolha frágil do campo de usuário.** `extension/fill.js:32-36` toma o
último campo de texto, e-mail ou telefone antes da senha no mesmo `form`. Sem
`<form>` os dois lados são `null`, e qualquer campo anterior serve: numa etapa
só de senha, o usuário vai parar na busca do cabeçalho. Só a primeira senha
visível é considerada; quadros e shadow DOM ficam de fora.

**D7. O ícone nos campos custa caro em página animada.**
`extension/inline.js:103-108` observa `class` e `style` no documento inteiro;
cada mudança agenda, a cada 100 ms, uma varredura de todos os `input` com
`checkVisibility` e `getBoundingClientRect` (`:22-50,70-91`). O Bitwarden
deixa `class` fora do observador de propósito e trabalha em tempo ocioso.

**D8. O site reconhece que o OpenPtl está instalado.** O hospedeiro tem nome
fixo (`openptl-icons`, `inline.js:16`) e `icons/48.png` é acessível a qualquer
site sem `use_dynamic_url` (`extension/manifest.json`). Uma página de phishing
pode se adaptar a quem usa a extensão. O Bitwarden sorteia o nome e usa
endereço dinâmico.

**D9. O formulário de edição perde tudo se o popup fechar.**
`extension/editor.js:27-34` não guarda rascunho; trocar de janela para copiar
algo fecha o popup.

**D10. "Só a senha preenchida" pisca como erro.** `quick.js:21` trata apenas
`preenchido` como sucesso; `so_senha` mostra "!" embora a senha tenha entrado.

**D11. O menu é igual em toda página.** `quick.js:83-89` cria as entradas uma
vez, na instalação, e elas aparecem em sites sem login e com o cofre trancado.

**D12. Um processo da ponte por pedido.** `extension/link.js:101-108` abre e
fecha a ponte a cada chamada, e o popup repete a consulta a cada 2 s enquanto
espera (`extension/vault.js`, `RETRY_MS`). Funciona; custa um processo novo a
cada 2 s.

**D13. O diário registra cada site entregue.** `items.rs:152-156` grava
"Login entregue ao navegador: origem". Não é segredo, mas forma um histórico
de navegação [suposição: depende de o diário ser persistido].

**D14. Versão mínima do Chrome** [suposição]: `action.openPopup` teria ficado
disponível no 127, e o manifesto aceita 126.

### Onde a nossa é melhor

- O navegador não guarda cofre algum: cada segredo é pedido na hora, e o
  aplicativo reconfere a origem (`items.rs:53-56`). No Bitwarden o cofre
  inteiro vive, decifrado, no processo da extensão.
- Pareamento com compromisso e código digitado no aplicativo, canal com chave
  por conexão, chave da extensão não exportável
  (`src/libs/browser_channel.rs`, `extension/link.js:40-45`).
- Nenhum script em todos os sites por padrão: a permissão é opcional.
- Página `http` nunca recebe login salvo como `https`; lá isso é só uma
  pergunta.
- Sem `webRequest`, sem `tabs`, sem `privacy`: menos permissões.

### Onde é pior

Além dos defeitos acima: não pede a senha mestre de novo por item; não tem
histórico nem lixeira; não detecta campo coberto por outro elemento; não tem
lista de domínios bloqueados.

## 6. Ordem de implementação recomendada

Entregas pequenas; cada uma se testa sozinha.

**Etapa 0 — consertos, antes de crescer**
1. D2: regra por endereço preservada ao editar. Teste de fachada com um
   endereço em "nunca".
2. D1: recusar destravamento de chave não pareada. Teste: chave desconhecida
   não consome tentativa nem chama o Ledger.
3. D5: histórico do gerador no aplicativo (arquivo `.bin` novo, com limite).
4. D10, D8, D4 e D14: pequenos.

**Etapa 1 — fechar o grupo 1 com o comportamento deles**
5. Guardar o pedido e repeti-lo na aba original depois de destrancar,
   reconferindo a origem.
6. Atalho que percorre os logins do site.
7. Rascunho do formulário em `storage.session`, com prazo.
8. Preencher o campo de 2FA quando houver, além de copiar.

**Etapa 2 — o que a oferta de atualizar exige**
9. Histórico de senhas (arquivo novo, cinco entradas, tela nos detalhes).
10. Lixeira para logins de site.

**Etapa 3 — detecção nova, base de tudo o que vem depois**
11. Módulo único de coleta e qualificação, usado por `fill.js` e `inline.js`:
    campos sem `<form>`, usuário por palavra-chave, senha atual contra senha
    nova, exclusão de busca e newsletter. Página de teste por caso em
    `extension/teste/`.
12. Login em duas etapas.
13. Shadow DOM, nos dois navegadores.
14. Quadros, com a origem do **quadro** conferida no aplicativo.
15. Observador sem `class`, em tempo ocioso (resolve D7).

**Etapa 4 — ícone da barra e menu por aba**
16. Número no ícone: o aplicativo responde só a contagem.
17. Menu por item, com "destrancar" e "novo login" (resolve D11).

**Etapa 5 — cofre inteiro, conforme a decisão**
18. Resumo de todos os logins, busca feita no aplicativo, favoritos.
19. "Salvar este site e preencher" para item de outro endereço.

**Etapa 6 — oferta de salvar e atualizar**
20. Captura e envio, sem interface: registrar no diário o que seria oferecido,
    para medir falsos avisos em uso real.
21. Aviso em iframe da extensão, só no quadro de topo, sem senha na tela.
22. Atualizar, com escolha entre vários logins. Sites ignorados.
23. Desligar o gerenciador do navegador (permissão opcional).

    Melhorias sobre o original: temporizador por aba, e não avisar se o campo
    de senha continua visível depois do envio.

**Etapa 7 — lista colada no campo**
24. Lista em quadro isolado com as proteções da seção 2.1: nome sorteado,
    shadow root fechado, chave por aba, `isTrusted`, conferência de cobertura e
    de transparência. Primeiro só logins; depois "novo login" e o gerador.

**Etapa 8 — complementos**
25. Gerador: frase-senha, mínimos.
26. Importar CSV de Chrome e Firefox e JSON do Bitwarden, no aplicativo.
27. Domínios bloqueados; pedir a senha mestre de novo por item.

**Etapa 9 — maiores**
28. Chaves de acesso, com as conferências da seção 2.4 e confirmação de
    verdade no aplicativo.
29. Autenticação HTTP, se ainda fizer sentido.

Fora, como no levantamento inicial: organizações, coleções, Send, acesso de
emergência, preenchimento ao carregar a página, envio automático, regras de
alvo por site e ícones de sites buscados em servidor.
