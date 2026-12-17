# Auditoria de segurança do cofre

Revisões feitas só por leitura do código, pelo Claude Fable 5.2, comparando o cofre do OpenPtl com o cofre `chaves`. Marcação: `[x]` feito, `[~]` parcial, `[ ]` aberto.

## Revisão 1 — 2026-12-17, branch `main` (nota 6,4)

- [x] Remoção de cofre por versão não autenticada: o cofre agora é movido para o lado, não apagado.
- [x] O caminho de cofre único também: os arquivos vão para `incompativel-<epoch>/`, não são apagados.
- [x] Gravação não atômica: temporário, fsync e rename em `storage.rs`.
- [x] Senha mínima de 6 caracteres: agora 8, por decisão de produto, com o custo registrado no código.
- [x] Troca de senha recifrava só parte do cofre: a chave mestra é embrulhada e a troca só reembrulha 32 bytes.
- [x] Argon2id em 19 MiB: agora 256 MiB, com piso de 64 MiB e parâmetros no AAD.
- [x] AEAD sem AAD: AAD por cofre, tipo e id, com subchaves HKDF por domínio.
- [x] OAuth: open redirect fechado, `state` gerado pelo aplicativo e conferido, chave de callback por login, caminho em texto puro removido, `error` escapado, PKCE entre worker e Google, e o refresh token so vai ao servidor escolhido (reserva so em falha de alcance, e `http://` recusado). **O worker precisa ser publicado antes de atualizar clientes.**
- [~] `known_hosts` em claro: apagado ao trancar; segue em claro enquanto o cofre está aberto.
- [x] Lotes ilegíveis ignorados em silêncio: agora vão para quarentena e são tentados três vezes antes de serem dados como perdidos; abrir finalmente zera a contagem.
- [x] Anti-rollback: snapshot fundido, nome conferido com o `snapshot_id` de dentro do payload, base que só avança, e detecção de lote apagado por `seq` e corrente encadeada.
- [~] `cargo audit`: as 18 vulnerabilidades que ele achou foram corrigidas; o job no CI aguarda escopo `workflow` no token.

## Revisão 2 — 2026-12-17, branch `new-update` (nota 7,1)

- [x] Cabeçalho remoto nunca é atualizado: depois de trocar a senha, o Drive continua abrindo com a antiga (`sync/remote.rs`).
- [x] Teto para o KDF: 1 GiB, t=16 e p=8, aplicado inclusive em teste.
- [x] `SYNC_RERUN` descartado: a tarefa roda em laço e abre sessão nova para a rodada adiada.
- [x] Piso do KDF não é mais desligado em teste, só aceita um perfil barato pelo mesmo caminho de produção.
- [x] `auth.rs` ganhou testes: segredos por login, ida e volta do payload cifrado com recusa de chave alheia, e escape do `error`.
- [x] Falha ao decifrar o `known_hosts` virava conteúdo vazio e saía como mutação, podendo apagar os hosts em todos os aparelhos (`vault/mutations.rs`).
- Decisão: a versão do formato voltou a 1 sem migração de propósito; nenhum cofre do formato anterior precisa ser lido (`constants.rs`).

## Trazido do cofre `chaves`

- [x] Senha normalizada em NFC antes de derivar a chave.
- [x] Senha em `Zeroizing` do início ao fim do ciclo de vida.
- [x] Trancamento por inatividade, usando `inactivity_lock_minutes` das configurações.
- [n/a] Limpar a área de transferência: o app não copia segredo. Volta a valer quando copiar.
- [~] Conteúdo decifrado na memória: `SecretString` zera o buffer no descarte, `Debug` não imprime segredo, listar não carrega mais senha nem chave, e a interface nunca as recebe. Falta tirá-las do próprio `VaultPayload` enquanto o cofre está aberto, o que exige o `persist` mesclar o segredo do disco para registro não tocado — senão salvar destrói a credencial. Fica para a reescrita do transporte, junto com a leitura por registro.

## Revisão 3 — 2026-12-17, desenho da sincronização

Revisão do desenho, não só de defeitos pontuais. Tudo aplicado nesta branch.

- [x] A rodada não estava presa ao cofre: trocar de cofre no meio materializava os lotes de A dentro de B, subia a fila de B para a pasta de A cifrada com a chave de A, e publicava o snapshot de B onde os aparelhos de A o fundiriam. Agora `begin_sync` devolve uma sessão com posse provada, e todo método confere `authorize` sob o cadeado.
- [x] Cancelamento global emperrado: `fetch_remote` conferia a bandeira e nunca a limpava, então depois de um cancelamento toda rodada com algo a baixar morria. Virou token por sessão, cancelado pelo `Drop` ao trancar ou trocar.
- [x] `VAULT_SCOPE` global: `delete_remote_backup` e `probe_remote` liam um escopo que ninguém havia definido para aquela chamada. O `vault_id` passa explicitamente.
- [x] Upload em dois passos deixava `.bin` vazio e outro aparelho o marcava como ilegível para sempre. Agora é `uploadType=multipart`.
- [x] Confirmação de envio em bloco: uma falha no meio perdia as confirmações anteriores e os lotes subiam duplicados. Agora é um lote por vez, confirmando cada um.
- [x] Compactação apagava por nome de arquivo e removia snapshots que o aparelho nunca fundiu. Agora só apaga o que está em `applied_files`, e a rodada funde todos os snapshots não vistos.
- [x] Erros engolidos com `let _` faziam a rodada terminar "com sucesso" sem ter gravado o diário.
- [x] `logged_user` e `clear_local_auth` com `try_lock` faziam a interface piscar "desconectado" durante uma rodada e o logout virar no-op.
- [x] Remoção perdia para edição concorrente: a credencial voltava com o nome novo e o segredo VAZIO, e a captura seguinte espalhava o vazio como escrita de primeira classe. Agora `Op::Create` declara a lápide conhecida.
- [x] `known_hosts` era um registro único com o arquivo inteiro: um aceite vindo de conteúdo antigo desfazia uma revogação. Agora é um registro por par (host, chave).
- [x] Importação do `~/.ssh/known_hosts` acontecia em todo desbloqueio com o cofre vazio, então revogar o último host trazia tudo de volta. Agora é uma vez, na criação.
- [x] Entrada em segundo aparelho: `registry.create` sempre sorteava um id novo, então a sincronização era backup de um aparelho só. `adopt_remote` e `vault_join_remote` existem — falta a tela.
- [x] Embrulho da chave mestra não incluía o `vault_id`: o cabeçalho de um cofre abria em outro.
- [ ] Retenção de uma visão antiga porém coerente da pasta inteira: indetectável de dentro. Mitigação seria mostrar "última alteração recebida de cada aparelho".
- [x] Trava de instância única por diretório de dados, com adoção de trava órfã.
- [x] Nome do lote virou resumo do id, sem relógio, e os objetos remotos são preenchidos em faixas de 4 KiB.
- [x] Valores interpolados na consulta do Drive agora são escapados.
- [x] `wall` remoto limitado a 24 h à frente: um relógio em 2099 não arrasta mais os outros.
