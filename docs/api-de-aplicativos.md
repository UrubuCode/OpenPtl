# A API de aplicativos

Contrato para quem escreve um cliente do OpenPtl: a extensão de navegador,
uma ponte de IA, ou um programa seu.

É um **documento**, e não um Swagger servido pelo aplicativo. Servir a
interface do Swagger colocaria HTML e JavaScript na mesma origem da API, e
um XSS ali falaria com o cofre. O contrato versionado que um terceiro
precisa é este arquivo.

## Como se fala com o OpenPtl

**Não há porta TCP.** As rotas abaixo viajam pelos transportes que já
existem: o canal cifrado de native messaging, para o navegador, e stdio,
para o MCP. O motivo está em `src/http/mod.rs` e vale repetir: `127.0.0.1`
não é privado — qualquer página aberta em qualquer navegador alcança a
porta, por formulário comum ou DNS rebinding; qualquer outra conta da
máquina conecta; e quem subir primeiro na porta se passa pelo OpenPtl.

## Identidade

A identidade de um aplicativo é a **chave pública** dele, e nada mais.

Não é o nome que ele escolheu nem a imagem que ele mandou: num canal local,
nada que um programa diga sobre si mesmo pode ser provado, e um programa
hostil escolheria o mesmo nome e a mesma imagem do verdadeiro. O que o
pareamento prova é **continuidade** — "é a mesma parte que você pareou" — e
isso é o máximo que qualquer sistema operacional permite aqui, porque quem
abre o canal é sempre a ponte do próprio OpenPtl, nunca o aplicativo.

**Autorizar é só na janela do OpenPtl.** `app-register` e `app-update`
existem nas rotas apenas para serem recusadas com 403.

## Escopos

| Escopo | O que alcança |
| --- | --- |
| `sites.list` | nome, usuário e endereços dos logins |
| `sites.fill` | senhas e códigos de verificação |
| `sites.write` | criar, alterar e excluir logins |
| `passkeys.use` | listar, criar e usar chaves de acesso |
| `servers.use` | conectar e executar, **nos servidores liberados um a um** |
| `servers.organize` | criar, mover, renomear e excluir conexões |

`sites.fill` alcança a senha de **qualquer** login do cofre. A verificação
de origem compara uma origem que o próprio cliente manda com os endereços
do login pedido, e a listagem já entrega esses endereços — ela protege
contra a página, não contra o cliente. A tela de consentimento diz isso.

Ter `servers.use` não libera servidor nenhum: o servidor precisa estar na
lista daquele aplicativo.

## O que nenhum escopo alcança

- a senha ou a chave privada de uma conexão SSH;
- a semente de um código de verificação;
- a chave privada de uma chave de acesso;
- a senha mestre do cofre.

## O que sempre pergunta na janela

Escopo é teto, nunca licença. Estas operações pedem confirmação toda vez,
por mais permissões que o aplicativo tenha:

- registrar um aplicativo ou ampliar os escopos dele;
- abrir uma conexão, mesmo em modo livre;
- confiar numa chave de host nova;
- a verificação de usuário de uma chave de acesso;
- qualquer alteração na organização das conexões;
- senha além do ritmo normal de preenchimento;
- estender o tempo destrancado.

## Rotas

Todas sob `/v1`.

| Método | Rota | Escopo | Resposta |
| --- | --- | --- | --- |
| GET | `/vaults` | `sites.list` | `{ "vaults": [{ "id", "label" }] }` |
| POST | `/vaults/lock` | nenhum | `{ "locked": true }` |
| GET | `/apps/me` | nenhum | o próprio aplicativo, e nenhum outro |
| GET | `/websites` | `sites.list` | resumo, sem senha e sem semente |
| GET | `/websites/{id}/secret` | `sites.fill` | `{ "username", "password" }` |
| GET | `/connections` | `servers.use` | só os servidores liberados |
| POST | `/connections/{id}/connect` | `servers.use` | **428**, sempre |

Trancar não pede escopo: um cliente que decide fechar o cofre está sendo
cuidadoso, não bisbilhoteiro.

Não há rota de destrancar. A senha mestre não atravessa aplicativo.

## Respostas

| Código | Quando |
| --- | --- |
| 200 | feito |
| 400 | pedido malformado |
| 401 | chave desconhecida — ou esquecida; a resposta é a mesma |
| 403 | falta o escopo, que vem nomeado |
| 404 | rota desconhecida, ou servidor que não existe **ou não está liberado** |
| 423 | cofre trancado |
| 428 | esperando a confirmação da pessoa |

Duas igualdades são de propósito: "não existe" e "não liberado" respondem o
mesmo, senão dá para mapear o cofre por eliminação; e cofre trancado
responde antes de o escopo ser olhado, senão uma sondagem descobre que
permissões uma chave tem com o cofre fechado.

## Quanto tempo o cofre fica aberto

Dois prazos, e o que os distingue é quem pode adiar:

- **inatividade**, configurado no cofre: qualquer atividade adia, inclusive
  a de um aplicativo autorizado;
- **tempo máximo destrancado**, configurado neste computador: só a pessoa
  adia.

Sem o segundo, o primeiro vale pouco: um cliente que peça qualquer coisa de
minuto em minuto manteria a chave mestra em memória pelo tempo que quisesse.
Aprovar um aplicativo diz o que ele pode fazer, não por quanto tempo o cofre
fica aberto enquanto ninguém está na frente da máquina.

Quando o prazo vence, tranca tudo, inclusive as sessões SSH abertas por
aplicativos.

## O vocabulário é em inglês

Nomes de campo, nomes de rota, verbos e **códigos de erro** são em inglês:
`kind`, `data`, `state`, `origin`, `password`, `missing_scope`,
`vault_locked`. Não é preferência de estilo — é que quem implementa um
cliente lê isto, e um protocolo com dois idiomas é um protocolo que se
documenta errado.

O que **continua em português** é o texto que a *pessoa* lê: a janela do
OpenPtl, os avisos e as frases que a IA mostra a ela. Esse é o idioma dela,
e trocá-lo seria resolver um problema de contrato quebrando um de uso.

Um erro, então, tem duas partes separadas de propósito: o código, estável e
em inglês, para o cliente ramificar; e, quando há, uma frase em português,
que o cliente só repassa.
