# A API de aplicações — proposta para aprovar

**Nada disto está implementado.** É o desenho para você aprovar, recusar ou
corrigir antes de uma linha ser escrita. O que não for aprovado não entra.

## O que muda, em uma frase

A seção **IA** vira **Aplicações**, e deixa de ser a tela de um cliente
específico para ser onde a pessoa vê e governa todos eles. O que hoje são dois
sistemas paralelos — a extensão com o seu pareamento, a IA com o seu
interruptor global — passam a ser dois aplicativos da mesma API, com o mesmo
catálogo de permissões e a mesma porta de entrada.

---

## 1. O que já existe, e o que está desligado

Vale saber antes de discutir desenho, porque muda o tamanho do trabalho:

| Peça | Estado |
| --- | --- |
| `src/permissions.rs` — escopos e as três classes | pronto, com testes |
| `src/libs/models/apps.rs` — `App`, `AppServer`, `apps.bin` | pronto, com testes |
| `src/http/` — dispatcher e quatro áreas | pronto, com testes |
| `src/backend/api.rs` — a porta única | pronto |
| **quem chama a porta** | **ninguém** |

`Backend::api` existe e `http::dispatch` funciona, mas nenhum transporte passa
por eles: o caminho do navegador e o da IA ainda respondem pelos próprios
`enum` de requisição. O trabalho não é inventar a API — é **ligar os
transportes nela** e aumentar a superfície para SSH e SFTP.

## 2. O furo que a unificação abre, e que vem antes de tudo

**O canal da IA não tem identidade nenhuma hoje.** A extensão tem: chaves
P-256 permanentes trocadas no pareamento, mais um par efêmero por conexão,
quatro cruzamentos no estilo do padrão KK do Noise. O MCP não tem nada disso —
`src/mcp/app.rs` abre o named pipe e manda JSON em texto, sem chave, sem
assinatura, sem pareamento. É por isso que o CLAUDE.md diz que *a pessoa é a
única barreira* ali.

Isso se sustenta enquanto a IA tem um caminho só dela. **Não se sustenta na
API nova**, porque `authorize()` identifica pela chave pública do chamador, e
um transporte que não prova chave nenhuma não tem o que escrever em `app_key`.
Com ele vazio, toda rota responde `unauthorized_app` e o MCP não faz nada.

**Recomendação: o MCP ganha o mesmo pareamento por chave que a extensão tem.**
Gera um par na primeira execução, guarda a privada no keychain do sistema, e a
pessoa aprova a pública na janela uma vez. Vale dizer o limite com todas as
letras: outro processo do mesmo usuário consegue ler essa chave de onde ela
estiver. O que o pareamento prova é continuidade, não identidade — igual à
extensão, e é o máximo que o sistema operacional permite aqui.

Isto precisa ser decidido **antes** da reescrita do MCP, não durante.

## 3. Sobre o `secret_token` e o `access_token` que você propôs

O objetivo está certo — limitar no tempo o estrago de um segredo vazado, e ter
como reautorizar. Discordo do mecanismo.

Um *bearer token* é um segredo em repouso: quem copiar o arquivo onde ele está
vira o aplicativo até expirar. A chave privada do pareamento **nunca atravessa
o canal** — ela só assina. Trocar assinatura por token é trocar um segredo que
não viaja por um que viaja, ganhando só o prazo de validade.

E o prazo já existe num lugar mais forte: **o cofre trancado derruba tudo**,
inclusive as sessões SSH abertas por aplicativos. Um token de 1 dia
sobreviveria ao cadeado; a sessão ligada ao cofre, não. Revogar já é tirar o
aplicativo de `apps.bin`, com efeito imediato.

**Proposta no lugar:** a sessão vive enquanto o cofre estiver aberto e a chave
estiver em `apps.bin`. A rotação de 3 meses vira **repareamento**, na janela.

A única propriedade que se perde é a concessão *caducar*. `App` já tem
`last_seen_at`: uma concessão sem uso por 90 dias pode voltar a perguntar.

## 4. Sobre `openptl/swagger`

A **interface** do Swagger, não — já está decidido e escrito: servir o Swagger
UI põe HTML e JavaScript na mesma origem da API, e um XSS ali conversa com o
cofre. Somando que não há porta TCP, não há onde servir.

O que dá e cobre seu objetivo: **um arquivo OpenAPI estático**, versionado no
repositório, gerado da tabela de rotas e conferido por um teste. Quem quiser
abre no editor do Swagger, no site deles. Nada é servido pelo aplicativo.

## 5. `app-register` e `app-update`

Continuam existindo **para serem recusados com 403**. Um programa que amplia
os próprios escopos transforma todo o resto em decoração.

O que **dá** para servir é o outro lado: o aplicativo descobrir que lhe falta
um escopo (o 403 já nomeia qual) e **pedir que a janela abra**. Uma rota que
abre a janela e devolve `428`, nunca uma que concede.

---

# As rotas

Tudo sob `/v1`. **Asks**: `sempre` = classe 2, pergunta na janela toda vez
qualquer que seja o escopo; `liberação` = segue o `ask_every_command` daquele
servidor; `-` = não pergunta.

## 6. A decisão central: a *operação*

Um `POST` que pode esperar pela pessoa ou por um servidor responde **202 na
hora**, com uma operação. O cliente acompanha com um `GET` de espera longa e
desiste com `DELETE`.

```
operation = {
  id, kind, session?,
  state:  "pending" | "waiting_for_person" | "running" | "done" | "failed",
  asking: "connect" | "host_key" | "command" | "transfer" | "change",
  error, remote?, result?, received?, size?, cursor
}
```

Aprovação, saída de comando, upload e download são **quatro usos de uma
máquina de estados**, não quatro mecanismos.

Três regras que caem disto:

**Só o `GET` espera.** `POST` e `DELETE` respondem na hora; `GET` e `PUT` são
seguros de repetir. Essa é a história inteira de retry, sem chave de
idempotência.

**Desistir da espera não mata o trabalho.** Hoje é a mesma coisa, e é por isso
que a ponte tem a mensagem "o comando pode ter sido executado". Cancelar a
chamada e cancelar a operação passam a ser separados.

**Nada de push do servidor.** A saída é puxada por cursor. Push exigiria uma
fila ilimitada dentro do processo que segura a chave mestra — e o MCP não tem
como entregar um push ao modelo de qualquer forma.

A saída é uma **janela limitada de 1 MiB** por operação, e a perda é dita:
quem ficou para trás recebe `skipped: <bytes>`. A alternativa é parar de ler o
canal SSH até o cliente alcançar, o que deixa um cliente que parou de perguntar
congelar um processo remoto segurando um lock. Hoje já é perdido (64 KiB,
cabeça e cauda), então nada é tirado.

**O que foi aprovado é a operação, congelada no `POST`.** Nada nela muda
depois, então o que a pessoa leu é o que roda. O comando é executado byte a
byte: **não existe campo `cwd`** para o OpenPtl emendar numa linha de shell,
porque citação feita em nome da pessoa é texto que ela não leu.

## 7. Cofre, aplicativo, sites

| Método | Rota | Escopo | Asks | Resposta |
| --- | --- | --- | --- | --- |
| GET | `/vaults` | `sites.list` | - | `{ vaults: [{ id, label }] }` |
| POST | `/vaults/lock` | nenhum, **chave conhecida** | - | `{ locked: true }` |
| GET | `/apps/me` | nenhum, chave conhecida | - | + `vault`, `limits` |
| qualquer | `/app-register`, `/app-update` | - | - | 403 |
| GET | `/websites` | `sites.list` | - | sem senha, sem semente |
| GET | `/websites/{id}/secret` | `sites.fill` | rajada | `{ username, password }` |
| GET | `/websites/{id}/code` | `sites.fill` | rajada | o código, **nunca a semente** |
| POST | `/websites` · `/websites/{id}` | `sites.write` | - | `{ id }` |
| DELETE | `/websites/{id}` | `sites.write` | - | vai para a lixeira |

Duas mudanças: `lock` passa a exigir chave conhecida, porque agora trancar
derruba as transferências dos outros aplicativos; e `/apps/me` ganha `vault` e
`limits`, para um aplicativo só-de-servidores saber qual cofre está aberto sem
pedir um escopo sobre logins só para descobrir.

## 8. Conexões e sessões

| Método | Rota | Escopo | Asks | Resposta |
| --- | --- | --- | --- | --- |
| GET | `/connections` | `servers.read` | - | só os liberados, **sem endereço** |
| POST | `/connections/{id}/connect` | `servers.read` | **sempre** | 202 → `{ session }` |
| GET | `/connections/tree` | `servers.organize` | - | pastas e conexões |
| POST | `/connections/changes` | `servers.organize` | **sempre**, a lista exata | 202 |
| GET | `/sessions` · `/sessions/{sid}` | `servers.read` | - | só as deste canal |
| DELETE | `/sessions/{sid}` | `servers.read` | - | encerra as operações junto |
| POST | `/sessions/{sid}/exec` | `servers.use` | liberação | 202 → `{ exit_code }` |

```
session = { id, connection, commands: bool, files: "none"|"read"|"write",
            ask_every_command, opened_at }
```

`connect` passa de "428 sempre" para "202 sempre", e aceita
`{ use?: ["commands","files"] }`. **A sessão nunca ganha capacidade depois do
sim** — o diálogo diz o que ela vai poder fazer, e isso congela ali.

**SSH continua discreto:** um comando, uma operação, um texto que a pessoa lê.
Sem shell interativo, sem PTY, sem stdin, um comando por vez por sessão.

## 9. SFTP, enfim de primeira classe

O caminho remoto viaja na query ou no corpo, **nunca na rota** — `Call.path` é
quebrado em `/`, então um caminho jamais pode ser um segmento.

| Método | Rota | Escopo | Asks |
| --- | --- | --- | --- |
| GET | `/sessions/{sid}/files` | `servers.read` | - |
| GET | `/sessions/{sid}/files/stat` | `servers.read` | - |
| POST | `/sessions/{sid}/files/download` | `servers.read` | liberação |
| POST | `/sessions/{sid}/files/upload` | `servers.use` | liberação |
| POST | `/sessions/{sid}/files/mkdir` · `rename` · `delete` | `servers.use` | liberação |
| PUT | `/operations/{op}/data` | `servers.use` | - |
| GET | `/operations/{op}/data` | `servers.read` | - |
| POST | `/operations/{op}/commit` | `servers.use` | - |

**Os bytes atravessam o canal; o OpenPtl nunca abre um caminho local que um
aplicativo nomeia.** Isso entra na lista do que nenhum escopo alcança. Quem
faz a leitura local é a ponte.

Pedaços de 32 KiB, base64, estritamente sequenciais por offset, cabendo no
quadro de 64 KiB que os dois transportes já impõem. Um upload vai para um nome
temporário no servidor e é **renomeado no commit**; `size` é declarado e
cobrado, `sha256` é opcional e conferido. Pedaço duplicado é no-op; buraco é
`409 wrong_offset` carregando `received`.

**Não há delete recursivo.** Seria uma caminhada que o OpenPtl faz na palavra
do aplicativo, seguindo o que o servidor listar. Quem tem comandos escreve
`rm -r`, e a pessoa lê.

Nada retoma depois de uma reconexão na v1: sessões e operações morrem com o
canal, como hoje. O custo é um upload grande recomeçar; o formato por offset
já permite acrescentar retomada depois sem mudar o protocolo.

## 10. Escopos: a árvore por protocolo, e a concessão por conexão

Esta seção foi reescrita depois da sua observação. Você está certo na dimensão
que importa, e eu podei duas folhas que prometiam o que o código não cumpre.

### 10.1 `servers` vira `connections`

Concordo sem ressalva. A área da rota **já se chama** `/v1/connections`
enquanto o escopo se chama `servers.use` — duas palavras para a mesma coisa, e
o resto do produto diz conexão. Era inconsistência nossa.

Isso **não** é um `clean()`: `clean` descarta id desconhecido, então renomear
sem mais faria toda concessão existente perder os escopos em silêncio. Precisa
de uma tabela de migração explícita, aplicada uma vez ao ler `apps.bin`:

```
servers.use      -> connections.ssh.exec + connections.sftp.write
servers.organize -> connections.organize
```

`servers.use` vira os dois porque era isso que ele já alcançava; o teto não se
move, só ganha nome.

### 10.2 A árvore, com as folhas que dão para cumprir

| Escopo | Rótulo | Ressalva |
| --- | --- | --- |
| `connections.list` | Ver quais conexões você liberou | Só nome e protocolos. Nunca o endereço. |
| `connections.ssh.exec` | Rodar comandos nos servidores liberados | Alcança tudo o que a conta do servidor pode fazer. |
| `connections.sftp.read` | Listar e baixar arquivos | Alcança todo arquivo que a conta lê, inclusive chaves e configurações guardadas lá. Não altera nada. |
| `connections.sftp.write` | Enviar, renomear, excluir e mudar permissões de arquivos | Num servidor onde também há comandos, isto alcança o mesmo que rodar comandos. |
| `connections.organize` | Criar, mover, renomear e excluir conexões | Vê endereço e usuário de toda conexão. Nunca senha nem chave. |

**`connections.ssh` não se divide em read/write/create.** Esta é a folha que
eu não posso entregar: não existe comando só-de-leitura que o OpenPtl saiba
reconhecer. `cat` lê, mas `cat > arquivo` escreve; `find -exec` roda qualquer
coisa; um comando é uma string que o servidor interpreta, não um verbo tipado.
O projeto já concluiu isso e está escrito no CLAUDE.md — *"não existe modo
só-leitura, porque filtrar comandos não consegue garantir um"*. Um escopo
`connections.ssh.read` seria um limite anunciado à pessoa e não aplicado em
lugar nenhum, que é pior do que não ter o escopo.

**`connections.sftp` se divide**, e aqui você está certo: os verbos do SFTP são
tipados e **nós** escolhemos quais mandamos. `read` e `write` são dois tetos
mesmo, e a separação é cumprível. É o modo só-leitura que os comandos não
podem ter.

Juntei `set-permission` em `write` em vez de dar folha própria, com uma dúvida
que te passo: `chmod +x` num arquivo enviado transforma dado em programa. Num
servidor que também dá comandos isso não acrescenta nada; num servidor só-SFTP,
é o caminho. Se quiser `connections.sftp.chmod` separado, é defensável — só
quero que a escolha seja por esse motivo, e não por parecer mais fino.

**`upload-file`, `read-file` e `list-files` separados eu não recomendo.** Os
três caem em dois tetos só, e três palavras para dois limites é a lista que
parece granular e não é: a pessoa concede "enviar arquivo" mais facilmente do
que "escrever no servidor", entregando a mesma coisa.

### 10.3 A concessão por conexão — onde a granularidade vale de verdade

Aqui sua ideia acrescenta o que faltava, e eu tinha deixado passar. Mas **não
dentro da string do escopo.**

`connections.ssh.exec on <id>` como id de escopo quebra em três lugares: a
concessão vira um produto cartesiano que explode em `apps.bin`; apagar ou
renomear uma conexão deixa strings órfãs que `clean()` vai descartar em
silêncio; e a tela de consentimento não tem como enumerar o que está
concedendo.

O lugar certo já existe. Hoje `AppServer` guarda a liberação por conexão:

```rust
pub struct AppServer {
    pub connection_id: String,
    pub ask_every_command: bool,
}
```

Vira:

```rust
pub struct AppConnection {
    pub connection_id: String,
    /// Subconjunto dos escopos globais do aplicativo. Nunca um superconjunto.
    pub scopes: Vec<String>,
    pub ask_every_command: bool,
}
```

E a regra, em uma linha:

> **Efetivo = escopo global ∩ escopo da conexão.**

A linha da conexão só **estreita**, nunca amplia. É o mesmo princípio de
"escopo é teto, nunca licença", aplicado duas vezes: a pessoa aprova o teto
uma vez, na janela, e depois escolhe conexão a conexão quanto daquele teto
cada uma recebe. Comandos no staging e só-leitura na produção passa a ser
exprimível, que é exatamente o caso que justifica granularidade.

É compatível com o que está gravado: `apps.bin` é JSON com `#[serde(default)]`,
então uma linha antiga sem `scopes` lê como lista vazia. A migração é a mesma
tabela do §10.1, aplicada por linha.

### 10.4 Sobre o `/global`

Entendi o que você quer: poder dizer "esta permissão vale para todas", em vez
de repetir conexão a conexão. **Recomendo que não exista como liberação.**

O motivo é concreto: uma liberação global alcança as conexões que ainda não
existem. O aplicativo cria uma conexão por `connections.organize` — ou a pessoa
cria uma amanhã — e ela já nasce liberada, sem ninguém ter decidido isso. É o
§14 pela porta dos fundos.

O que o global **já é**, e que resolve o mesmo incômodo: o escopo em si. O
escopo é a parte global, a linha da conexão é a parte específica, e liberar
continua sendo um gesto por conexão. Se a repetição incomodar na prática, a
tela pode oferecer "aplicar a estas N conexões" como atalho de preenchimento —
que grava N linhas e não uma regra que pega o futuro.

### 10.5 O catálogo do produto inteiro: 34 escopos

Detalhe completo em `docs/plans/2026-12-23-escopos-anexo.md` (inglês, com o
raciocínio recurso a recurso). Aqui ficam a lista, as contas e o que decidir.

| Recurso | Escopos |
| --- | --- |
| cofres | `vaults.list`, `vaults.extend` |
| conexões | `connections.{list, read, write, import, automate}` |
| ssh | `connections.ssh.{exec, keypress, pointer, forward}` |
| sftp | `connections.sftp.{list, read, write, chmod}` |
| chaveiro | `keychain.{list, generate, write}` |
| hosts conhecidos | `known-hosts.{read, revoke}` |
| notas | `notes.{read, write}` |
| logins | `websites.{list, fill, reveal, write, restore}` |
| chaves de acesso | `passkeys.{list, use}` |
| ajustes, registro, sync | `settings.read`, `logs.read`, `sync.read` |
| área de trabalho | `workspace.{read, write}` |
| aplicativos, atualização | **nenhum escopo** |

**16 valem para a v1**; os outros 18 são nomes reservados que só entram no
catálogo junto com a primeira rota que os use. **7 não autorizam nada** — só
licenciam *fazer a pergunta* na janela. **11 estreitam por linha** (9 de
conexão, 2 de nota). **6 estão marcados como magros**: cortá-los deixa 28.

**Só folha é concedida.** O pai é um título na tela de consentimento, nunca um
id. Senão, acrescentar uma folha nova entrega ela de graça a todo mundo que já
tinha concordado com o pai.

**Uma única implicação:** `connections.ssh.exec` cobre os quatro `sftp.*` —
quem tem comando já faz `cat` nos dois sentidos, e não cobrir empurraria o
aplicativo justamente para o caminho onde a pessoa vê menos. `sftp.write`
**não** cobre `sftp.read`: são tetos distintos.

**A conta contra o "seis, de propósito".** Aquela frase continua verdadeira,
porque nenhum escopo novo move uma operação de classe — e fora de conexões a
densidade segue em dois por recurso. A tela nunca mostra 34: agrupa por raiz e
por *o que o visto faz* (sem perguntar / no que você liberar / pergunta toda
vez), com "pede N de 34" no topo.

### 10.6 A linha da concessão ganha um campo

```rust
pub struct AppConnection {
    pub connection_id: String,
    pub scopes: Vec<String>,
    pub ask_every_command: bool,
    /// host, porta e usuário no momento da liberação.
    pub pinned: Pinned,
}
```

`pinned` é novo e resolve um furo real: hoje a liberação segue um **id**, e o
endereço daquele id pode mudar — pela edição da pessoa ou por um lote vindo da
sincronização. Sem fixar, a liberação segue apontando para outro servidor.

### 10.7 O terminal interativo

O fable concordou com a condição que eu havia posto (**eventos tipados, nunca
bytes crus**; "entrada crua de uma sessão" entra na lista do que nenhum escopo
alcança) e **derrubou parte da minha análise**, com razão:

**`keypress` não é um teto menor que `exec`.** Um terminal é um shell: seta
pra cima e enter repetem o histórico, e completar por menu monta comandos.
Logo **ter terminal exige `exec`**, e `keypress` e `pointer` são *interruptores
sobre* `exec` — o valor deles está na concessão **sem** eles: discreto na
produção, interativo no staging.

A tabela de teclas **não tem caracteres imprimíveis**. Texto imprimível viaja
como `text` sob `exec`, para a pessoa ler uma string e não quarenta nomes de
tecla.

`pointer.move` e `pointer.clicks` viram **uma folha só**, como eu suspeitava.

**`print` não vira escopo**: é um formato da rota que lê a tela da sessão.
"O que está num terminal seu, como texto ou imagem" entra na lista do que
nunca é servido — o fable retirou um `terminals.read` que ele mesmo havia
rascunhado, pelo mesmo motivo.

`connections.sftp.chmod` foi aceito pelo seu raciocínio, com uma regra que o
faz valer: **o `mode` da rota de upload também passa a ser barrado por ele**,
senão enviar um arquivo já executável contornaria o escopo.

### 10.8 Migração, aplicada na leitura antes do `clean()`

```
sites.list       -> websites.list
sites.fill       -> websites.fill + websites.reveal
sites.write      -> websites.write
passkeys.use     -> passkeys.list + passkeys.use
servers.use      -> connections.list + connections.ssh.exec
servers.organize -> connections.read + connections.write + connections.import
```

`sites` → `websites` é proposta do fable, para casar com o nome da rota; dá
para manter `sites` sem custo em nenhum outro lugar.

**Por que "antes do `clean()`" é a parte que importa:** `clean()` roda em
`app_save` e descarta id desconhecido. Um rename sem mapa não dá erro — ele
**esvazia a concessão em silêncio**.

`permissions.rs` fica com um campo `per`, uma tabela `COVERS` de quatro pares
e uma função `reaches()`, dividido em `mod.rs`, `catalogue.rs` e `migrate.rs`.
Nenhuma árvore em código.

### 10.9 O que esta passagem encontrou no código de hoje

Seis achados. **Conferi o primeiro e ele não procede**, os outros ficam para
verificar quando o trabalho começar:

1. ~~A ressalva de `passkeys.use` é falsa.~~ **Não procede.** O relato era de
   que assinar só pede a senha mestra quando o cliente manda. Fui ver os dois
   lados: `verify` de fato vem do cliente, mas é o **mesmo** booleano que
   liga o bit `USER_VERIFIED` em `libs/passkey.rs:152`, e o caminho com ele
   ligado só passa depois de `Progress::Verified`, que é a senha digitada. Um
   cliente que mandar `verify: false` para fugir da pergunta recebe UV
   **falso** no dado assinado, e o site que exigia verificação recusa. **A
   invariante do CLAUDE.md se mantém.** O que está impreciso é só o texto da
   ressalva, que promete a pergunta sempre quando ela é condicional.
2. **"Opções" contêm comandos.** `command_on_connect`, `environment`, `proxy`
   e os encaminhamentos moram no mesmo arquivo que o keepalive. Uma rota que
   escreva "os ajustes de uma conexão" sob um escopo de organizar é **execução
   remota em toda conexão** — daí `connections.automate` existir separado.
3. **Uma importação pode carregar chaves de host passando por cima do
   `NewHostKey`**, e a fonte dela é gravável por qualquer programa do usuário.
4. **`Compare` é um oráculo de senha** se algum dia for servido sob qualquer
   coisa que não seja `fill`.
5. **O enum antigo do navegador ainda tem `Unlock { password }` e
   `UnlockLedger`.** Contradizem "não há rota de destrancar" e não podem ser
   carregados para a reescrita por hábito.
6. **A liberação segue um id cujo endereço muda por baixo** — é o que
   `pinned` resolve.

### 10.10 Recusados, embora pedidos

`ssh.read` / `ssh.write` / `ssh.create` (já discutido), `vaults.switch`,
`settings.write`, qualquer escopo para aplicativos ou atualização, `sync.run`,
`notes.list` e `keychain.read`. O anexo traz o motivo de cada um; o de
`settings.write` vem com a tabela campo a campo que mostra por que não dá.

**Concedido:** `connections.sftp.list` é mesmo um terceiro teto — eu tinha
errado ao fundi-lo em `read`.

**Seis entradas novas na classe "pergunta sempre"**: `RevealLogin`,
`LoginAddress`, `DeleteForGood`, `RevokeHostKey`, `Automate`, `Tunnel`.

## 11. Por que upload e download **não** passam a perguntar sempre

Seguem a liberação do servidor, igual a um comando. Perguntar sempre empurraria
o aplicativo para `cat` com redirecionamento — onde a pessoa vê **menos** do
que veria numa transferência nomeada. A rigidez fica em dois outros lugares: no
que a sessão pode fazer, congelado no sim, e no que o OpenPtl nunca abre.

Listar e dar `stat` nunca perguntam, nem com `ask_every_command`: o diálogo de
conectar já disse que esta sessão lê arquivos, e uma pergunta por diretório é
como se ensina alguém a clicar sim sem ler. **Este é um julgamento, e é um dos
pontos que quero que você confirme.**

## 12. As recusas do servidor nunca pegam nossos códigos emprestados

"Permission denied" vindo do servidor é `502 remote_error`, nunca `403`. Senão
o cliente não distingue "o OpenPtl disse não" de "o servidor disse não" — e só
um dos dois se resolve pedindo escopo à pessoa.

Ordem das checagens, fixa: forma da rota → cofre trancado → chave → escopo →
alvo ausente/não-seu → corpo malformado → estado. A busca vem **antes** da
validação: a outra ordem deixa descobrir se um servidor existe mandando um
corpo quebrado para os dois.

---

## 13. Três consertos na camada que já existe

1. **`Call.app_key` é desserializado da mensagem do cliente.** Com
   `#[serde(default)]`, um transporte que decodifica `Call` direto dos bytes do
   cliente deixa **o cliente escolher a própria identidade**. O transporte tem
   de carimbar esse campo e descartar o que veio.
2. **`error` nem sempre é um código.** Hoje há frases ali
   (`"could not read the connections"`); o contrato diz que código de erro é
   identificador. Frase vai em `detail`.
3. **`dispatch` é síncrono** e precisa passar a aguardar, porque a espera longa
   estaciona uma chamada por até 30 s. `Call` ganha `query`, `Method` ganha
   `Put`, e entram as áreas `sessions` e `operations`.

## 14. "Criar uma conexão SFTP e mandar um arquivo nela"

Se "criar" é criar o **perfil**: dá, por `servers.organize` — mas o aplicativo
**não vai conseguir conectar no que acabou de criar**, e eu manteria assim. Uma
conexão nova não nasce liberada para quem a criou; liberar um servidor é
ampliar uma concessão, e deixar o aplicativo pedir isso é `app-update` com
outro nome. A resposta da mudança diz `released: false`, e a pessoa libera na
janela.

Se "criar" é **abrir uma sessão** num servidor já liberado e mandar o arquivo:
isso a proposta cobre inteiro — `connect` → `upload` → `PUT data` → `commit`.

## 15. A ordem do trabalho

Cada etapa deixa a árvore compilando e testável:

1. **Renomear a área.** `Section::agent` vira `applications`; a tela passa a
   listar aplicativos. Sem mudar comportamento — é só a casa.
2. **Identidade para o MCP** (§2). Sem isto nada do resto funciona.
3. **Ligar o MCP na porta única.** O `enum` dele morre; passa a montar `Call` e
   chamar `Backend::api`. **É aqui que o MCP fica desligado entre um commit e
   outro**, como você pediu.
4. **Aumentar a superfície**: sessões, exec e a área de arquivos.
5. **Ligar a extensão na mesma porta**, aposentando o segundo `enum`.
6. **Gerar o OpenAPI** e atualizar `docs/api-de-aplicativos.md`.

A extensão por último de propósito: ela já está sabidamente quebrada pela
reescrita em curso, e o MCP é o cliente onde dá para medir se a API presta.

## 16. O que esta proposta não resolve

Continuam abertos, cada um com trabalho próprio: a extensão alcançar a senha de
qualquer login (o limite de ritmo de `browser/burst.rs` **precisa ser
compartilhado com `src/http/`** antes de qualquer terceiro ser servido ali);
`known_hosts` gravável por outro processo enquanto destrancado; e a falta de
trava de instância única.

A área de **chaves de acesso** não foi desenhada. Assinar com verificação de
usuário é um `POST` que espera a senha mestra na janela, então pela regra do
§6 é uma operação — mas as rotas não existem ainda.

---

## 17. O que eu preciso que você decida

1. **Pareamento por chave para o MCP** (§2) — ou prefere um segundo modo de
   autenticação mais fraco?
2. **Sessão ligada ao cofre no lugar dos tokens** (§3).
3. **`servers.read` como sétimo escopo**, e escrever arquivo ficando sob
   `servers.use` (§10).
4. **Upload e download seguirem a liberação em vez de perguntarem sempre**
   (§11) — é o ponto onde mais vale sua opinião, porque é segurança contra
   usabilidade e a resposta depende de como você usa.
5. **Listar e dar `stat` nunca perguntarem** (§11).
6. **Uma conexão criada por aplicativo não nascer liberada para ele** (§14).
7. **O nome `servers.read`** — a alternativa é `files.read`, que soa a arquivo
   local. Barato agora, impossível depois de publicado.

Quatro pontos onde eu assumi e posso estar errado: largar saída em vez de
segurar o comando remoto; 32 KiB por pedaço (raciocinado, não medido); nomes
de arquivo que não são UTF-8 (não escolhi entre mandar também uma forma base64
ou listar sem poder tocar); e se os ids são únicos entre cofres, caso os dois
cofres do seu item anterior passem a ser mostrados juntos.

8. **34 escopos, ou 28?** Seis estão marcados como magros (`connections.list`,
   `connections.ssh.pointer`, `websites.restore`, `settings.read`,
   `sync.read`, `workspace.read`). Cortá-los deixa 28 e não tira teto nenhum.
9. **`sites` vira `websites`?** Casa com o nome da rota, e custa só a linha de
   migração. Manter `sites` também não custa nada.
10. **`pinned` na linha da concessão** — fixar host, porta e usuário no
    momento de liberar, para a liberação não seguir um endereço que mudou.

Anexos com o raciocínio completo, em inglês:
`docs/plans/2026-12-22-rotas-anexo.md` e `docs/plans/2026-12-23-escopos-anexo.md`.
