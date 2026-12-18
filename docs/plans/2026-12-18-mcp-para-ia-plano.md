# Uso por IA via MCP: plano de construção

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Objetivo:** uma IA lista, conecta, executa comandos e desconecta de servidores SSH pelo OpenPtl aberto, sem ver credencial.

**Arquitetura:** `openptl mcp` traduz MCP (stdin/stdout) para um canal local próprio. O aplicativo, em `backend/agent/`, decide permissões, pergunta na janela e executa numa conexão SSH só da IA.

**Tecnologia:** Rust, russh (canal `exec`), tokio, Slint. Nenhuma dependência nova.

**Desenho:** `docs/plans/2026-12-18-mcp-para-ia.md` (aprovado em 2026-12-18). Execução escolhida: na própria sessão, com revisão independente no fim.

## Restrições gerais

- Rust até 500 linhas por arquivo, `.slint` até 250; `backend` é a única fachada; nada bloqueante em callback; um global `*Store` por fluxo.
- Prazo do comando: padrão 60 s, máximo 600 s. Pergunta sem resposta: 2 min.
- Saída: 64 KiB por fluxo, metade do começo e metade do fim. Até 4 conexões, um comando por vez em cada.
- Tudo desligado por padrão; `agent_access.bin` fora da sincronização e na lista de exceções da limpeza.
- Comando e saída nunca vão ao diário (`Journal`). Credencial nunca em resposta.

## Foco da revisão

1. Comando com quebra de linha ou caractere invisível: a janela mostra o comando inteiro e real. (Tarefa 3)
2. A IA desiste com a pergunta aberta: a pergunta some e nada executa. (Tarefa 3)
3. Servidor despeja saída sem fim: memória limitada e prazo respeitado. (Tarefa 1)
4. Perfil excluído, editado ou sem liberação com a conexão aberta: o próximo comando é recusado. (Tarefa 3)
5. Cofre trancado enquanto a conexão ainda está sendo feita: ela não sobrevive. (Tarefa 3)

---

### Tarefa 1: executar um comando por SSH

**Arquivos:** criar `src/libs/ssh/exec.rs`; mudar `src/libs/ssh/mod.rs`, `session.rs`.

**Produz:**
- `SshSession::exec(&self, command: &str, limit: Duration, cancel: &CancelToken) -> Result<ExecOutput>`
- `ExecOutput { stdout: Captured, stderr: Captured, exit_code: Option<u32>, ended: Ended }`, `Ended { Finished, TimedOut, Cancelled }`
- `Captured::new(limit: usize)`, `push(&mut self, &[u8])`, `text(&self) -> String`, `omitted(&self) -> u64`

- [ ] Testes de `Captured`: abaixo do limite devolve tudo; 10 MiB empurrados guardam no máximo 64 KiB, com começo, fim e total omitido certos; UTF-8 partido não quebra.
- [ ] Testes com servidor russh em memória na porta 0 de `127.0.0.1`: saída, erros e código separados; comando sem fim termina em `TimedOut`; cancelar termina em `Cancelled`.
- [ ] Implementar: canal de sessão, `exec(true, command)`, laço com `select!`; ao cortar, sinal TERM e fechar o canal.

### Tarefa 2: permissões no cofre

**Arquivos:** criar `src/libs/models/agent_access.rs`, `src/libs/vault/agent_access.rs`; mudar `constants.rs`, `persistence.rs`.

**Produz:**
- `AgentMode { Ask, Free }` (padrão `Ask`), `AgentServer { connection_id: String, mode: AgentMode }`, `AgentAccess { version: u32, enabled: bool, servers: Vec<AgentServer> }`
- `VaultManager::agent_access(&self) -> Result<AgentAccess>`, `agent_access_save(&mut self, &AgentAccess) -> Result<()>`

- [ ] Testes: nasce desligado e vazio; sobrevive a `persist` e a trancar; não gera lote de sincronização; bytes da versão 1 fixos.
- [ ] Implementar como `browser_pairings.rs`.

### Tarefa 3: o lado do aplicativo

**Arquivos:** criar `src/backend/agent/{mod,access,approval,requests,server,tests}.rs`; mudar `backend/mod.rs`, `vaults.rs`, `browser/server.rs` (laço de escuta reaproveitado), `libs/browser_link.rs` (endereço por nome).

**Consome:** tarefas 1 e 2. **Produz:**
- Pedidos em JSON com `tipo`: `listar`, `conectar {servidor, agente}`, `executar {conexao, comando, prazo}`, `desconectar {conexao}`. Respostas com `tipo` e `dados`.
- `Backend::agent_access()`, `agent_access_save()`, `agent_question() -> Option<AgentQuestion>`, `agent_answer(id: u64, AgentAnswer)`, `agent_activity() -> Vec<AgentEvent>`, `agent_cut()`
- `AgentQuestion { id, kind: Connect{free} | Command(String) | Host{fingerprint}, server, agent }`, `AgentAnswer { Refuse, Allow, AllowAll }`

- [ ] Testes: desligado e trancado respondem só isso; servidor não liberado não aparece nem conecta; conectar pergunta; comando recusado não chega ao servidor; "permitir tudo" vale só naquela conexão; pergunta vencida não executa; cliente que sai retira a pergunta; resposta com `id` velho é ignorada.
- [ ] Testes de corte: trancar pelo aplicativo, pela extensão, trocar de cofre, desligar, tirar a liberação, botão. Conexão em andamento ao trancar não sobrevive.
- [ ] Testes: host desconhecido pergunta e só grava a chave; chave trocada recusa sem perguntar; nenhuma resposta contém a credencial.
- [ ] Implementar. O corte observa o estado do cofre a partir de `VaultManager` (sessão aberta), para valer em todos os caminhos de trancar.

### Tarefa 4: `openptl mcp`

**Arquivos:** criar `src/mcp/{mod,protocol}.rs`; mudar `main.rs`.

**Produz:** `mcp::run() -> anyhow::Result<()>`; JSON-RPC por linha com `initialize`, `notifications/initialized`, `notifications/cancelled`, `ping`, `tools/list`, `tools/call`.

- [ ] Testes: negocia a versão; lista as 4 ações com esquema; erro de ação volta com `isError`; método desconhecido dá -32601; cancelar fecha o pedido no aplicativo; aplicativo fechado explica o que fazer; stdout só tem protocolo.
- [ ] Implementar sem abrir janela, sem trava de instância e sem ler o cofre.

### Tarefa 5: telas

**Arquivos:** criar `src/ui/agent_flow.rs`, `ui/state/agent.slint`, `ui/pages/agent.slint`, `ui/pages/agent-approval.slint`; mudar `main.slint`, `overlays.slint`, barra lateral, `ui/mod.rs`, `bridge.rs`.

- [ ] Página "IA": chave geral, riscos, comando de cadastro com copiar, servidores com liberar e modo, atividade e "Cortar acesso".
- [ ] Pergunta: servidor, "diz ser", comando inteiro com rolagem; permitir só habilita após 500 ms e não responde a Enter; pede atenção na barra de tarefas.
- [ ] Teste: caracteres de controle e de direção saem visíveis (`visible_command(&str) -> String`).

### Tarefa 6: prova de ponta a ponta e documentos

- [ ] Roteiro com cofre descartável, servidor SSH de teste e cliente MCP de verdade: lista, conecta, executa, recusa, corta.
- [ ] Claude Code lista e executa contra o mesmo ambiente.
- [ ] `CLAUDE.md`, fmt, Clippy, testes, compilação final e revisão independente.
