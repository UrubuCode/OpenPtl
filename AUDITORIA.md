# Auditoria de segurança do cofre

Revisões feitas só por leitura do código, pelo Claude Fable 5.2, comparando o cofre do OpenPtl com o cofre `chaves`. Marcação: `[x]` feito, `[~]` parcial, `[ ]` aberto.

## Revisão 1 — 2026-12-17, branch `main` (nota 6,4)

- [x] Remoção de cofre por versão não autenticada: o cofre agora é movido para o lado, não apagado.
- [~] O caminho de cofre único ainda apaga arquivos com base na versão sem MAC (`registry.rs`, adoção).
- [x] Gravação não atômica: temporário, fsync e rename em `storage.rs`.
- [x] Senha mínima de 6 caracteres: agora 12.
- [x] Troca de senha recifrava só parte do cofre: a chave mestra é embrulhada e a troca só reembrulha 32 bytes.
- [x] Argon2id em 19 MiB: agora 256 MiB, com piso de 64 MiB e parâmetros no AAD.
- [x] AEAD sem AAD: AAD por cofre, tipo e id, com subchaves HKDF por domínio.
- [ ] OAuth: callback sem `state`, `refresh_token` aceito na query, "cifra" com SHA-256 do `client_id`, `http://` aceito e `error` refletido sem escape (`sync/auth.rs`, `sync/servers.rs`).
- [~] `known_hosts` em claro: apagado ao trancar; segue em claro enquanto o cofre está aberto.
- [ ] Lotes ilegíveis ignorados em silêncio e marcados como vistos (`sync/operations.rs`).
- [~] Anti-rollback: snapshot fundido e nome conferido com o id; sem detecção de lote apagado.
- [ ] `cargo audit` no CI.

## Revisão 2 — 2026-12-17, branch `new-update` (nota 7,1)

- [x] Cabeçalho remoto nunca é atualizado: depois de trocar a senha, o Drive continua abrindo com a antiga (`sync/remote.rs`).
- [ ] Sem teto para `m_cost`: um `header.bin` hostil pode pedir gigabytes ao Argon2id (`vault/crypto.rs`).
- [ ] `SYNC_RERUN` descartado: o pedido feito durante uma rodada nunca roda (`backend/sync.rs`).
- [ ] Piso do KDF desligado sob `cfg(test)`; `auth.rs` sem testes.
- [x] Falha ao decifrar o `known_hosts` virava conteúdo vazio e saía como mutação, podendo apagar os hosts em todos os aparelhos (`vault/mutations.rs`).
- Decisão: a versão do formato voltou a 1 sem migração de propósito; nenhum cofre do formato anterior precisa ser lido (`constants.rs`).

## Trazido do cofre `chaves`

- [x] Senha normalizada em NFC antes de derivar a chave.
- [x] Senha em `Zeroizing` do início ao fim do ciclo de vida.
- [x] Trancamento por inatividade, usando `inactivity_lock_minutes` das configurações.
- [ ] Limpar a área de transferência depois de copiar um segredo: o app ainda não copia segredos.
- [~] Conteúdo decifrado apagado da memória: hoje só é descartado ao trancar.
