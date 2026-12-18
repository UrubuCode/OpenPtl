# Plano: extensão de navegador ligada ao OpenPtl

Objetivo: preencher logins de sites a partir do cofre do OpenPtl, começando pelo **Firefox**. A extensão é uma interface fina: o cofre, a criptografia, a sincronização e o Ledger continuam no aplicativo em Rust, e a extensão conversa com ele por native messaging. Ela nunca recebe a chave mestra nem a senha mestre; recebe só o item pedido, na hora em que o usuário pede.

Este plano nasceu de um estudo da extensão do Bitwarden (repositório `bitwarden/clients`, versão 2026.11.2 do manifesto). O estudo serviu para aprender como os problemas foram resolvidos; **nada do código deles entra no repositório**. As referências `arquivo:linha` abaixo apontam para o clone de estudo e servem só para quem quiser conferir.

Marcação de origem de cada afirmação:

- **[lido]** — confirmado lendo o código ou os documentos do clone, ou o código do OpenPtl.
- **[geral]** — conhecimento geral sobre navegadores, não conferido em documentação nesta sessão. Conferir antes de depender.
- **[suposição]** — escolha ou inferência minha.

Caminhos do Bitwarden são relativos a `apps/browser/src/` quando começam por `autofill/`, `platform/` ou `manifest`, e a `apps/desktop/` quando começam por `src/main` ou `desktop_native/`.

## O que aprendemos

### 1. Estrutura e base única entre navegadores

- **[lido]** Há dois manifestos, `manifest.json` (MV2) e `manifest.v3.json` (MV3), e um só código. Chaves com prefixo `__firefox__`, `__chrome__`, `__safari__` e `__opera__` são variações por navegador resolvidas no build (`manifest.v3.json:35-40`, `:67`, `:175-180`). O módulo que faz essa troca não veio no clone parcial; o mecanismo é inferido das chaves.
- **[lido]** O build do Firefox **ainda sai em MV2** por padrão: `build:firefox` não define `MANIFEST_VERSION` (`package.json:13`) e a ausência vale 2 (`webpack.base.js:15`). O MV3 do Firefox existe só como build de desenvolvimento (`package.json:30`).
- **[lido]** No MV3 o Chrome usa `background.service_worker` e o Firefox usa `background.scripts`, uma página de eventos (`manifest.v3.json:35-40`). O Firefox não tem a API `offscreen` (`webpack.base.js:471`) e não recebe as páginas em `sandbox` (`manifest.v3.json:111`).
- **[lido]** Todas as chamadas de API do navegador passam por uma classe única, que escolhe entre `browser.*` e `chrome.*` e entre `scripting.executeScript` (MV3) e `tabs.executeScript` (MV2) (`platform/browser/browser-api.ts:874-880`, `:978-1005`). É isso que mantém o resto do código igual.
- **[lido]** Dois content scripts declarados: um só no quadro principal e um minúsculo em todos os quadros, que apenas pede ao background para injetar o resto (`manifest.v3.json:18-34`, `autofill/content/trigger-autofill-script-injection.ts:1-3`). O grosso é injetado sob demanda, conforme a conta e as configurações.
- **[lido]** `nativeMessaging` é permissão **opcional**, pedida quando o usuário liga a integração com o desktop (`manifest.v3.json:100-101`).
- **[lido]** Princípio declarado: tudo que vai dentro de um content script roda em todas as páginas e é superfície de ataque; preferir API da plataforma a biblioteca (`autofill/principles.md:16-33`).

### 2. Detecção de formulários

- **[lido]** A coleta não procura `<form>`: procura campos. O seletor é `input` menos uma lista de tipos ignorados, mais `textarea` e `select` (`autofill/services/collect-autofill-content.service.ts:180-200`). Cada campo vira um registro com id, name, classe, tipo, `autocomplete`, placeholder, `aria-label`, texto do `<label>`, textos vizinhos à esquerda, à direita e acima, visibilidade, `disabled`, `readonly` e o formulário a que pertence (`:1036-1120`). O limite é de 200 campos por página, priorizando os relevantes (`:956`).
- **[lido]** Cada elemento recebe um identificador interno e a página só é descrita ao background; a decisão de o que preencher é tomada **fora da página** (`:1044`, e `autofill/principles.md:35-52`: "processe os dados do cofre na extensão").
- **[lido]** Senha: `type=password`, ou campo de texto cujo `autocomplete` é `current-password`/`new-password`, ou cujo id, name, placeholder ou rótulo parecem de senha — isso cobre o botão "mostrar senha", que troca o tipo para texto. Ficam de fora campos desabilitados, invisíveis, com palavras de TOTP e, salvo pedido, os `new-password` (`autofill/services/autofill.service.ts:2812-2896`).
- **[lido]** Usuário: entre os campos **anteriores** ao de senha, do tipo texto, e-mail ou telefone; vence o do mesmo formulário com palavra-chave de usuário, depois qualquer um do mesmo formulário, depois o melhor fora dele (`:2948-3012`).
- **[lido]** 2FA: campo texto, número ou telefone com palavra-chave de código, ou `autocomplete="one-time-code"`, excluindo os de código de recuperação (`:3025-3072`).
- **[lido]** `autocomplete="off"` e atributos da página são **dicas, não controles** (`autofill/principles.md:95-96`).
- **[lido]** Shadow DOM: tenta `element.shadowRoot`; para raiz fechada usa `chrome.dom.openOrClosedShadowRoot` no Chrome e a propriedade `openOrClosedShadowRoot` do elemento no Firefox (`autofill/services/dom-query.service.ts:532-568`). Há limite de profundidade e de hosts pendentes (`:16`, `:413`).
- **[lido]** Páginas que montam o formulário depois: um `MutationObserver` enfileira o trabalho e o processa em tempo ocioso, com teto de espera; mudança de `location.href` sem recarregar (SPA) zera o cache de campos (`collect-autofill-content.service.ts:1702-1800`, `:111-116`). Campo invisível é vigiado por `IntersectionObserver` (`:1074-1077`).
- **[lido]** Iframes: o script roda em cada quadro e cada quadro responde por si; a oportunidade de preenchimento é por quadro (`autofill/autofill.design.md:52`).

### 3. Preenchimento

- **[lido]** Para o site perceber: clique e foco no campo, `keydown`/`keyup`, atribuição do valor, de novo `keydown`/`keyup`, e por fim `input` e `change` com `bubbles` (`autofill/services/insert-autofill-content.service.ts:238-281`, `:362-380`). Se algum ouvinte da página alterar o valor no meio, ele é reposto. Campo que já tem o valor, `readonly` ou `disabled` é pulado (`:207-212`). Há 20 ms entre ações (`:133`).
- **[geral]** Em React e similares, atribuir `value` direto pode não disparar a atualização; o contorno conhecido é chamar o setter nativo de `HTMLInputElement.prototype`. O Bitwarden não faz isso no trecho lido; vale testar.
- **[lido]** Só preenche a aba ativa da janela em foco (`autofill/autofill.design.md:21-27`).
- **[lido]** Preenchimento ao carregar a página vem **desligado** por padrão e nunca acontece com o cofre trancado nem em iframe não confiável (`autofill.design.md:34-50`).
- **[lido]** Contra troca de página no meio do caminho: se a aba ou a URL mudou entre a coleta e o preenchimento, a operação é negada (`autofill.service.ts:502-505`), e o quadro alvo é resolvido na hora, não por retrato antigo (`autofill.design.md:55-62`).
- **[lido]** Iframe: se a URL do quadro é diferente da URL da aba e não casa com os endereços salvos do item, o quadro é "não confiável"; em preenchimento automático é negado, em preenchimento pedido pelo usuário aparece um aviso (`autofill.service.ts:1583-1605`, `:537-545`, `insert-autofill-content.service.ts:108-119`). Quadro com `sandbox` ou origem nula nunca é preenchido (`autofill/utils/index.ts:494-506`).
- **[lido]** Página `http:` com item salvo como `https:` pede confirmação (`insert-autofill-content.service.ts:69-84`).
- **[lido]** Mensagens `postMessage` só valem com `event.isTrusted` e origem conferida (`autofill/content/content-message-handler.ts:98-121`).
- **[lido]** Limite assumido por eles: uma página hostil lê tudo o que for preenchido nela; a defesa real é **só preencher onde a credencial pertence** (`autofill/principles.md:157-170`).

### 4. Comparação de endereços

- **[lido]** Seis estratégias por endereço salvo: domínio base, host, exato, começa com, expressão regular e nunca (`libs/common/src/vault/models/view/login-uri.view.ts:165-190`).
- **[lido]** Domínio base é calculado com a lista pública de sufixos pela biblioteca `tldts`, **incluindo a seção privada** da lista; `localhost` e IP são tratados à parte (`libs/common/src/platform/misc/utils.ts:483-506`). Punycode e Unicode são normalizados antes de comparar (`login-uri.view.ts:200-212`). Existe uma lista de exceções por domínio (`:216-219`) e "domínios equivalentes".
- Riscos de cada uma:
  - **Domínio base** — **[geral]** cômoda (`accounts.exemplo.com` e `app.exemplo.com` casam), mas entrega a senha a qualquer subdomínio, inclusive um tomado por terceiros. Sem a seção privada da lista, `fulano.github.io` e `beltrano.github.io` seriam o mesmo domínio.
  - **Host** — **[geral]** segura contra subdomínio alheio; quebra em sites que espalham o login por hosts diferentes.
  - **Exato** — **[geral]** quebra com qualquer parâmetro na URL.
  - **Começa com** — **[lido]** é `startsWith` puro (`:175-176`); um item salvo como `https://exemplo.com` casa com `https://exemplo.com.atacante.org`.
  - **Expressão regular** — **[lido]** não é ancorada (`:177-180`); um ponto sem escape ou a falta de `^` e `$` casa com hosts alheios.

### 5. Captura de login novo ou alterado

- **[lido]** O content script escuta `submit` do formulário e clique no botão de envio, inclusive em campos sem `<form>` (`autofill/services/autofill-overlay-content.service.ts:493-546`), e manda os valores ao background.
- **[lido]** O background só oferece salvar depois de ver, via `webRequest`, uma requisição POST, PUT ou PATCH daquela aba terminar com status de sucesso e a aba acabar de carregar (`autofill/background/overlay-notifications.background.ts:31`, `:250-251`, `:408-446`). Assim, senha errada não gera oferta.
- **[lido]** Os dados esperam numa fila em memória com validade, presa à aba e à origem (`autofill/background/notification.background.ts:470-486`). Há lista de domínios excluídos pelo usuário (`:242`).
- **[lido]** Com o cofre trancado só se oferece o caso de senha nova (`:769-771`).

### 6. Native messaging

- **[lido]** O navegador não fala com o aplicativo: ele **inicia um processo** e conversa por stdin/stdout. Por isso existe um binário pequeno à parte, o proxy, que só repassa bytes entre o navegador e um canal local do aplicativo já aberto (`desktop_native/proxy/src/main.rs:51-61`).
- **[lido]** Quadro da mensagem: comprimento em 4 bytes na ordem nativa da máquina, depois JSON em UTF-8 (`main.rs:119-127`).
- **[lido]** O que o navegador passa ao processo: o Firefox passa o caminho do manifesto do host e o ID da extensão; o Chrome passa `chrome-extension://<id>` e, no Windows, um handle de janela (`main.rs:85-99`). O proxy repassa isso ao aplicativo como "anúncio" no primeiro quadro, e quem não anuncia é derrubado (`desktop_native/core/src/ipc/server.rs:231-240`). O anúncio é tratado como **não confiável**: serve para log, não para autorização (`src/main/native-messaging.main.ts:95-99`).
- **[lido]** Canal local: named pipe no Windows, com nome derivado de um hash para evitar caracteres reservados, e socket de arquivo nos demais (`desktop_native/core/src/ipc/mod.rs:74-86`, `server.rs:16`).
- **[lido]** Registro do host, feito pelo próprio aplicativo quando o usuário liga a integração (`src/main/native-messaging.main.ts:184-320`):
  - manifesto do host é um JSON com `name`, `description`, `path`, `type: "stdio"` e, no Firefox, `allowed_extensions` com o ID da extensão; no Chrome, `allowed_origins` (`:164-182`);
  - **Windows**: chave `HKCU\SOFTWARE\Mozilla\NativeMessagingHosts\<nome>` apontando para o JSON; Chrome, Edge, Brave e outros têm chave própria (`:489-506`, `:213-217`);
  - **macOS**: `~/Library/Application Support/Mozilla/NativeMessagingHosts/<nome>.json` (`:521`, `:229-230`);
  - **Linux**: `~/.mozilla/native-messaging-hosts/<nome>.json` — pasta com hífen e minúsculas só no Firefox (`:257-264`); Flatpak e Snap têm caminhos próprios e exigem copiar o binário para dentro da área visível ao navegador (`:250-253`, `:293-311`).
- **[lido]** Do lado da extensão: `connectNative("<nome>")`, uma máquina de estados desconectado → conectando → conectado, prazo de 5 s e nova tentativa a cada 10 s (`platform/ipc/transports/desktop-ipc.transport.ts:19-25`, `:30-53`).
- **[lido, com lacuna]** Pareamento e criptografia do canal: nesta versão ficam dentro do SDK interno deles (`@bitwarden/sdk-internal`, `IpcClient`), que **não está no clone**. No desktop sobra só o diálogo de confirmação (`src/app/components/verify-native-messaging-dialog.component.ts`). **[geral]** O desenho histórico: a extensão gera um par de chaves, manda a pública, o desktop devolve um segredo de sessão cifrado com ela, e as duas telas mostram a mesma impressão digital para o usuário comparar.

## Decisões

- **Firefox primeiro, em MV3.** O Bitwarden ainda publica o Firefox em MV2 por herança; quem começa do zero não tem esse motivo. MV3 no Firefox usa página de eventos e não service worker **[lido]**, permite um manifesto quase idêntico ao do Chrome, e o MV2 é o lado que está saindo. Versão mínima do Firefox: fixar em `strict_min_version` depois de testar; partir de uma ESR recente **[suposição]**.
- **Background sem estado.** A página de eventos do Firefox é descarregada quando ociosa e o service worker do Chrome também **[geral]**. Nada fica em variável global: cada operação abre a porta nativa, faz o aperto de mão, pede, recebe e fecha. A chave de pareamento fica guardada como `CryptoKey` não exportável **[geral]**. É o mesmo código nos dois navegadores, e é o que dispensa tratar o ciclo de vida de cada um.
- **Um manifesto, uma camada de API.** `extension/manifest.json` único, com `background.scripts` e `background.service_worker` lado a lado — cada navegador ignora a chave do outro nas versões recentes **[geral, conferir]**. Se a conferência falhar, um script pequeno gera os dois manifestos a partir de um, no espírito do prefixo `__firefox__`. Todo acesso a `browser.*`/`chrome.*` passa por um arquivo só (`api.js`). Nenhum `if (firefox)` espalhado.
- **Sem npm, sem bundler, sem biblioteca.** Módulos ES puros. Mantém a regra do projeto, torna a revisão da AMO trivial (o que se envia é o que se lê) e segue o princípio de que dependência em content script é superfície de ataque.
- **ID fixo da extensão** em `browser_specific_settings.gecko.id`. É o que entra em `allowed_extensions` no manifesto do host; sem ID fixo, o Firefox sorteia um a cada carga temporária e o host recusa. O valor exato é pergunta em aberto.
- **Permissões mínimas: `activeTab`, `scripting`, `nativeMessaging`, `storage`.** Nenhuma permissão de host na primeira versão. O usuário clica no botão da extensão (ou usa o atalho), isso concede acesso àquela aba, e só então um script é injetado. No Firefox MV3 as permissões de host são concedidas pelo usuário e podem ser retiradas a qualquer momento **[geral]**; não depender delas elimina esse caso por inteiro. `nativeMessaging` é obrigatória, não opcional: sem ela a extensão não faz nada.
- **Preencher só por gesto do usuário, só no quadro principal.** Nada ao carregar a página. Iframe de outra origem fica fora da primeira versão. É a opção mais segura das que o estudo mostrou e a mais barata de construir.
- **A comparação de endereços é feita no aplicativo, em Rust.** A extensão manda a origem da aba; o OpenPtl decide o que casa. A lista pública de sufixos fica compilada no binário (crate `psl` **[suposição]**), não na extensão. Estratégias da primeira versão: **domínio base** (padrão, com a seção privada da lista), **host** e **nunca**, escolhidas por endereço. "Começa com" e expressão regular ficam de fora: são as duas que o estudo mostrou falhar em silêncio. `localhost` e IP comparam host e porta. Só `https:`; `http:` apenas se o item foi salvo assim.
- **Detecção própria e pequena.** Campo de senha: `type=password` visível e habilitado, ou texto com `autocomplete=current-password`. Usuário: o campo de texto, e-mail ou telefone visível mais próximo **antes** da senha, preferindo o mesmo formulário e `autocomplete=username`. Página só com usuário (login em duas etapas): preenche o usuário. Nada de dicionário de palavras-chave na primeira versão; ele entra quando sites reais pedirem.
- **O segredo passa pela extensão e não fica nela.** Caminho: cofre → aplicativo → host → background → argumento do script injetado → campo. Sem cache, sem `storage`, sem log. A lista mostrada no popup traz só título e usuário.
- **Processo host separado, que não abre o cofre.** Detalhe em "Protocolo".
- **Gravar login novo exige confirmação na janela do OpenPtl.** Mesma regra do deep link: o que vem de fora preenche o formulário e para.

### O que é específico do Firefox

| Assunto | Decisão | Origem |
| --- | --- | --- |
| Manifesto | MV3, `background.scripts` (página de eventos) | lido |
| ID | `browser_specific_settings.gecko.id` fixo; obrigatório para o host aceitar | lido + geral |
| Host no Windows | `HKCU\SOFTWARE\Mozilla\NativeMessagingHosts\app.openptl.host` → caminho do JSON | lido |
| Host no Linux | `~/.mozilla/native-messaging-hosts/app.openptl.host.json`; Flatpak e Snap depois | lido |
| Host no macOS | `~/Library/Application Support/Mozilla/NativeMessagingHosts/app.openptl.host.json` | lido |
| Manifesto do host | `allowed_extensions: ["<gecko.id>"]`, `type: "stdio"`, `path` absoluto | lido |
| Argumentos recebidos | caminho do manifesto e ID da extensão | lido |
| Permissões de host | não usadas na v1; quando entrarem, opcionais e pedidas com `permissions.request` num clique | geral |
| Shadow DOM fechado | propriedade `openOrClosedShadowRoot` do elemento | lido |
| Desenvolvimento | `about:debugging` → "Este Firefox" → "Carregar extensão temporária"; some ao fechar o navegador | geral |
| Distribuição | o Firefox de release só instala extensão assinada pela Mozilla; assinar pela AMO, listada ou não listada (`web-ext sign`) | geral |
| Exigências da AMO | declarar coleta de dados no manifesto (`data_collection_permissions`) e, se houver build, enviar o código-fonte — sem bundler não há o que enviar à parte | geral, conferir |

O nome do host precisa ser só letras, números, ponto e sublinhado **[geral]**; `app.openptl.host` é proposta.

## Modelo do item "login de site"

Arquivo novo `site_logins.bin`, com constante `SITE_LOGINS_FILE_NAME`, no mesmo molde de `notes.bin`: cifrado com a subchave de arquivo local, AAD pelo nome do arquivo, gravação atômica (`src/libs/vault/notes.rs:58-83` **[lido]**). Nada entra em `profile.bin`.

```text
SiteLoginsBinPayload { version: u32, logins: Vec<SiteLogin> }

SiteLogin {
  id: String,                 // uuid v4
  title: String,
  username: String,
  password: SecretString,
  totp: SecretString,         // vazio = sem TOTP; reservado desde já
  notes: String,
  uris: Vec<SiteUri>,
  created_at: i64,
  updated_at: i64,
}

SiteUri { uri: String, matching: SiteMatch }

enum SiteMatch { BaseDomain, Host, Never }   // novas variantes só no fim
```

- **O formato é posicional**, então o conjunto de campos é decidido agora. `totp` e `notes` entram na struct mesmo que a tela venha depois, justamente porque acrescentar campo mais tarde invalidaria os arquivos existentes. Dado que surgir depois (campos personalizados, histórico de senha) vai para outro `.bin`.
- **Proteger da limpeza.** `cleanup_stale_item_files` apaga todo `.bin` que não esteja na lista de nomes conhecidos (`src/libs/vault/persistence.rs:183-196` **[lido]**); foi assim que o `ledger.bin` sumia. `site_logins.bin` e o arquivo de pareamento entram nessa lista **no mesmo commit** que os cria, com teste que roda `persist` e confere que os arquivos continuam lá.
- **Mutações.** Variante nova `EntityKind::SiteLogin` **no fim do enum**, depois de `KnownHost`, com `as_str` `"site_login"` (`src/libs/mutations/mod.rs:29-56` **[lido]**). Entra na lista de domínios sincronizados e no retrato lógico, um registro por login, como as notas (`src/libs/vault/mutations.rs:83-84`, `:191-193` **[lido]**). `uris` é um campo só: dois aparelhos editando a lista de endereços do mesmo login resolvem por última escrita. Aceitável.
- **Aparelho com versão antiga.** Um lote com `"site_login"` não desserializa num aplicativo que não conhece a variante; com a mesma versão de esquema ele iria para a quarentena e seria dado como perdido (`src/libs/sync/steps.rs:117-127` **[lido]**). Por isso esta entrega **sobe `MUTATION_SCHEMA_VERSION` para 2**: o aparelho antigo cai em `sync_requires_update` em vez de descartar dados. Precisa de teste, e de acordo com quem está mexendo na sincronização.
- **Segredo fora da memória.** O arquivo é lido e decifrado a cada pedido e o resultado é zerado ao sair de escopo; os logins de site não entram no `VaultPayload` mantido em memória. Isso evita repetir a pendência registrada na auditoria.
- **Fachada.** `site_logins_list` devolve resumo (id, título, usuário, endereços), sem senha; a senha só sai por `site_login_secret(id)` para preencher um formulário de edição ou responder à extensão.
- **Testes de compatibilidade:** bytes fixos de um `site_logins.bin` versão 1 que precisam continuar abrindo; ordem das variantes de `SiteMatch` e de `EntityKind` conferida por índice.

## Protocolo entre extensão e aplicativo

### Topologia e a trava de instância única

```text
Firefox ──stdin/stdout──> openptl-native-host ──pipe/socket local──> OpenPtl (já aberto)
```

O `Backend` toma a trava do diretório de dados ao iniciar e recusa uma segunda instância (`src/backend/mod.rs:72`, `src/libs/instance_lock.rs` **[lido]**). O navegador **sempre** inicia um processo novo, então esse processo não pode ser o aplicativo. Decisão:

- `openptl-native-host` é um segundo binário, pequeno, que **não toma a trava, não abre o diretório de dados e não conhece chave nenhuma**. Só repassa quadros. Nunca escreve nada em stdout além do protocolo.
- O aplicativo, quando a integração está ligada, escuta num canal local: named pipe no Windows e socket de arquivo com permissão `0600` nos demais, usando o `tokio` que já está na árvore. O nome do canal deriva de um hash do caminho do diretório de dados, o mesmo que a trava protege: uma instância, um canal.
- No Windows o pipe é criado recusando clientes remotos e como primeira instância do nome, para outro processo não ocupar o nome antes **[geral]**.
- Se o aplicativo não está aberto, o host responde `app_fechado` e sai. A extensão mostra "Abra o OpenPtl". Iniciar o aplicativo a partir do host fica como pergunta em aberto.
- O servidor do canal roda no runtime e chega ao domínio pela fachada `backend`; pedidos de confirmação vão à interface por `upgrade_in_event_loop`.

### Quadro e envelope

Quadro de native messaging: 4 bytes de comprimento em ordem nativa e JSON em UTF-8 **[lido]**. Limite por mensagem do host para o navegador: 1 MB **[geral]**; uma lista de resumos fica muito abaixo.

Toda mensagem tem `v` (versão do protocolo), `id` (correlação) e `tipo`. Antes do aperto de mão só existem `ola`, `estado` e `parear`. Depois dele, tudo vai dentro de `{ v, id, n, cifrado }`, com contador `n` crescente por direção.

### Mensagens

| Tipo | Quem envia | Conteúdo | Resposta |
| --- | --- | --- | --- |
| `ola` | extensão | chave pública efêmera, id do pareamento se houver | chave efêmera do app, ou `nao_pareado` |
| `estado` | extensão | — | `app_fechado`, `trancado`, `nao_pareado` ou `pronto` |
| `parear` | extensão | chave pública permanente da extensão, navegador | `aguardando_confirmacao`, depois `pareado` ou `recusado` |
| `listar` | extensão | origem da aba (`https://host:porta`) | resumos que casam: id, título, usuário |
| `segredo` | extensão | id do item, origem da aba | usuário e senha; o app **refaz a comparação** antes de responder |
| `propor_login` | extensão | origem, usuário, senha | `aberto_para_confirmacao`; o app abre o formulário preenchido e para |
| `despareado` | app | — | a extensão apaga a chave local |

Não existe mensagem "listar tudo" nem busca livre. O único jeito de obter um item é dizer para qual origem.

### Pareamento, confirmado na tela do OpenPtl

1. A extensão gera um par de chaves permanente (ECDH P-256, privada não exportável) e manda `parear`.
2. O aplicativo gera o seu par para aquele navegador. Os dois lados calculam um **código curto** a partir do resumo das duas chaves públicas.
3. O OpenPtl mostra: "A extensão do Firefox quer se conectar a este cofre. Código 4821-7733". O popup da extensão mostra o mesmo código. O usuário compara e clica em **Permitir no OpenPtl**. Só o lado do aplicativo confirma.
4. O aplicativo grava a chave pública da extensão em `browser_pairings.bin`, **dentro do cofre aberto**, cifrado como os demais arquivos e fora da sincronização (é estado deste aparelho, como o `ledger.bin`). Parear exige cofre destrancado; trancar o cofre torna o pareamento ilegível até o próximo desbloqueio.
5. A tela de configurações lista os navegadores pareados, com data e último uso, e permite revogar.

### Canal

A cada conexão: troca de chaves efêmeras autenticada pelas chaves permanentes do pareamento, derivação por HKDF-SHA256 e AES-256-GCM com nonce por contador. `hkdf`, `sha2` e `aes-gcm` já estão no `Cargo.toml`; falta uma crate de curva (`p256` **[suposição]**). O XChaCha20 do cofre não serve aqui porque o WebCrypto do navegador não o oferece **[geral]**. O aperto de mão exato deve seguir um padrão publicado (família Noise) e passar por revisão antes de ser escrito; este plano fixa as propriedades, não os bytes: autenticação mútua, chave nova por conexão, recusa de repetição.

### Cofre trancado

Resposta única: `trancado`. Sem contagem de itens, sem dizer se existe login para a origem, sem distinguir "não pareado" de "pareado" (o arquivo de pareamentos está cifrado). O desbloqueio acontece **só na janela do OpenPtl** — por senha ou Ledger — e a extensão nunca vê nem transporta a senha mestre. A extensão mostra "Destranque o OpenPtl" e tenta de novo quando o usuário clicar.

## Modelo de ameaças e defesas

| Ameaça | Defesa | Limite |
| --- | --- | --- |
| Site falso com nome parecido | comparação por domínio base feita no app, com a lista de sufixos; Unicode normalizado para punycode antes de comparar | não protege de um subdomínio legítimo comprometido; para isso existe a estratégia host |
| Página troca de endereço entre o pedido e o preenchimento | a origem é lida pelo background na API de abas, não informada pela página; conferida de novo antes de injetar e uma terceira vez dentro do script, contra `location.origin` | — |
| Iframe de outra origem pedindo a senha | só o quadro principal é preenchido; quadro com `sandbox` nunca | sites com login em iframe não funcionam na v1 |
| Preenchimento invisível (campo oculto, página em segundo plano) | só por gesto do usuário, só na aba ativa, só em campo visível | — |
| Página hostil lê o que foi preenchido | nenhuma; é inerente | por isso o que importa é não preencher no lugar errado |
| Outra extensão tenta usar o host | `allowed_extensions` com o ID fixo; o navegador recusa as demais | vale o que o navegador garante |
| Outro programa local conecta no pipe ou executa o host | sem pareamento não passa de `ola`; o anúncio do host é tratado como não confiável | um programa rodando como o mesmo usuário pode ler a memória do app ou os dados da extensão; nenhum desenho local impede isso |
| Extensão comprometida (atualização maliciosa, XSS no popup) | não há "listar tudo"; cada segredo exige origem e é recomparado no app; limite de pedidos por minuto; registro de uso por origem visível no app; nenhuma chave do cofre na extensão | consegue pedir, uma a uma, senhas de origens que adivinhar, enquanto o cofre estiver aberto |
| Cofre trancado | resposta única, sem metadado | — |
| Vazamento por log | host e app nunca registram corpo de mensagem; erros sem valores | — |
| Gravação não pedida no cofre | `propor_login` só abre o formulário; quem grava é o usuário no OpenPtl | — |
| Manifesto do host adulterado para apontar para outro binário | fica em área do usuário; o app reescreve e confere o caminho ao ligar a integração | quem escreve ali já roda como o usuário |

Mitigação opcional a decidir: pedir confirmação no OpenPtl na **primeira vez** que cada origem recebe um segredo. Fecha boa parte do caso da extensão comprometida, ao custo de um clique por site.

## Etapas

Cada etapa termina em algo que se testa sozinho.

1. **Protótipo mínimo no Firefox: pedir e preencher um login.**
   Extensão carregada por `about:debugging`, com manifesto MV3, `gecko.id` fixo, botão na barra e um script de preenchimento. O binário `openptl-native-host` devolve um login **fixo de teste**, sem tocar no aplicativo nem no cofre. Registro do host feito à mão (chave em `HKCU\SOFTWARE\Mozilla\NativeMessagingHosts` no Windows).
   Teste: numa página de login local com usuário e senha, clicar no botão preenche os dois campos e o site reage (botão de enviar habilita). Repetir numa página feita em React. Prova o quadro de mensagens, o registro, o `activeTab` e os eventos de preenchimento — as partes que só se aprendem rodando.
2. **Canal local e estado.** O aplicativo escuta no pipe/socket; o host vira repassador. Mensagem `estado` responde `app_fechado`, `trancado` ou `nao_pareado`.
   Teste: unitário do quadro (ida e volta, quadro truncado, comprimento acima do teto); manual com o app fechado, aberto trancado e aberto destrancado; duas instâncias continuam recusadas pela trava.
3. **Item "login de site" no cofre.** `site_logins.bin`, fachada, `EntityKind::SiteLogin`, versão de esquema 2, proteção contra a limpeza, tela de lista e edição.
   Teste: compatibilidade com bytes fixos; `persist` não apaga o arquivo; ida e volta pelas mutações entre dois cofres em memória; aparelho com esquema 1 recebe `sync_requires_update`.
4. **Comparação de endereços.** Módulo puro em `libs/`, sem E/S.
   Teste: tabela de casos — subdomínio, sufixo composto (`.com.br`), seção privada (`github.io`), punycode, IP, `localhost` com porta, `http` contra `https`, host terminado no domínio de outro (`exemplo.com.atacante.org`).
5. **Pareamento e canal cifrado.** Tela de confirmação com código, `browser_pairings.bin`, revogação.
   Teste: unitário do aperto de mão, de repetição de quadro e de chave errada; manual: parear, revogar, tentar usar depois de revogado, trancar e destrancar.
6. **Ponta a ponta real no Firefox.** `listar` e `segredo` de verdade; popup com os logins que casam; preenchimento com as três conferências de origem; limite de pedidos e registro de uso.
   Teste: roteiro manual em sites reais combinados, mais a página local; trocar de aba no meio do pedido não preenche.
7. **Registro automático do host e ajustes.** Botão "Ligar integração com o navegador" grava e remove o manifesto no Windows, Linux e macOS; tela mostra o estado.
   Teste: ligar, conferir a chave ou o arquivo, desligar, conferir a remoção.
8. **Assinatura e distribuição no Firefox.** Conta na AMO, assinatura, instalação num Firefox de release.
9. **Chrome.** Mesmo código; acrescentar `allowed_origins` e as chaves de registro do Chrome e derivados; conferir o service worker e a versão mínima.
   Teste: o roteiro da etapa 6 no Chrome, sem nenhum arquivo duplicado além do manifesto do host.
10. **Captura de login novo ou alterado.** Exige permissão de host opcional. Content script escuta envio; background oferece no popup depois que a navegação termina; `propor_login` abre o formulário no OpenPtl.
11. **Detecção mais ampla, conforme sites reais pedirem:** login em duas etapas, shadow DOM, formulário montado depois, 2FA, iframe da mesma origem.

## Fora desta entrega

- Extensão independente do aplicativo (núcleo em WebAssembly lendo do GitHub ou do Drive): fase futura, só depois de o modelo de item e a comparação de endereços estarem estáveis.
- Preenchimento ao carregar a página, envio automático, menu embutido no campo.
- Cartões, identidades, passkeys.
- Estratégias "começa com" e expressão regular; domínios equivalentes.
- Safari, e Firefox no Android (não tem native messaging com aplicativo de desktop).
- Gerador de senhas e TOTP na interface (o campo `totp` já fica reservado no formato).
- Importar logins do navegador ou de outro gerenciador.

## Riscos e limites

- **Formato posicional.** Errar o conjunto de campos de `SiteLogin` agora custa um arquivo novo depois. Revisar a struct com calma antes da etapa 3.
- **Versão de esquema.** Subir para 2 faz aparelhos desatualizados pararem de sincronizar até atualizar. É o comportamento certo, mas precisa sair junto com uma versão que todos possam instalar.
- **Coordenação.** A etapa 3 toca `mutations/mod.rs`, `vault/mutations.rs` e `persistence.rs`, os mesmos arquivos da sincronização em andamento na `new-update`.
- **Segundo binário.** Empacotamento, atualização assinada e instalador passam a carregar dois executáveis; o caminho do host no manifesto precisa sobreviver a uma atualização.
- **Linux em sandbox.** Firefox em Snap ou Flatpak não enxerga o binário fora da área dele; fica para depois do caminho simples.
- **Dependência nova de criptografia** (curva para o ECDH) e um aperto de mão escrito por nós: é o ponto que mais merece revisão externa.
- **Itens [geral] a conferir antes de codar:** as duas chaves de `background` no mesmo manifesto; o que o `activeTab` concede no Firefox MV3 ao abrir o popup; `CryptoKey` não exportável persistida; exigências atuais da AMO.

## Perguntas em aberto

Para o dono do projeto:

1. Qual o ID da extensão (`gecko.id`)? Costuma ter forma de e-mail, por exemplo `extensao@<domínio do projeto>`. Depois de publicado não muda.
2. Listada na AMO (pública, com revisão) ou só assinada para distribuição própria?
3. Estratégia padrão: domínio base (cômodo) ou host (estrito)?
4. Confirmação no OpenPtl na primeira vez de cada site: vale o clique a mais?
5. Com o OpenPtl fechado, a extensão só avisa ou o host tenta abrir o aplicativo?
6. A extensão enxerga só o cofre aberto no momento. Está certo, ou precisa escolher cofre pelo navegador?
7. Abrir o cofre pelo Ledger e pela extensão ao mesmo tempo muda alguma coisa na tela de pareamento?

Para o outro dev:

8. Subir `MUTATION_SCHEMA_VERSION` para 2 conflita com o que está em andamento? Há outra mudança de esquema para juntar na mesma subida?
9. Onde o segundo binário entra: `src/bin/` no mesmo crate ou crate à parte num workspace? Hoje o crate tem um binário só e nenhum `lib`.
10. `tokio` puro para o pipe/socket ou a crate `interprocess`?
11. `p256` + AES-GCM (casa com o WebCrypto) ou X25519, aceitando exigir versões mais novas dos navegadores?
12. `browser_pairings.bin` por cofre, como proposto, ou um só por instalação?
