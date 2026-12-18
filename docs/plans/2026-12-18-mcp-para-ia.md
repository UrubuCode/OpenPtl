# Uso do OpenPtl por IA, via MCP

Estado: desenho para aprovação. Itens com **[proposta]** são escolhas de quem
escreveu, ainda não confirmadas pelo Marcos.

## Intenção

Um LLM (Claude Code, Codex, Cursor) abre uma conexão SSH e controla a máquina
usando o OpenPtl como ponte, sem precisar saber senha nem chave. O OpenPtl lê a
credencial no cofre, faz o login e devolve só o resultado dos comandos.

## Objetivos da primeira versão

- A IA lista os servidores liberados, conecta, executa comandos e desconecta.
- O OpenPtl nunca põe credencial em resposta nem em erro. A saída do comando não
  é filtrada: se o servidor a mostrar, ela vai (ver Riscos).
- O usuário confirma, acompanha e corta.

## Fora da primeira versão

SFTP, terminal interativo, `sudo` com senha, túneis, acesso da IA aos logins de
site ou a qualquer segredo do cofre, criar ou editar conexões, chat dentro do
OpenPtl, acesso pela rede.

## O que seria fracasso

- A IA executar algo que o usuário não viu, num servidor em modo de perguntar.
- Dizer que existe "só leitura": filtrar comandos não garante isso.
- Continuar com acesso depois de o cofre ser trancado.

## Abordagens consideradas

1. **Servidor MCP (escolhida pelo Marcos).** Padrão aceito por várias IAs; o
   aplicativo sabe exatamente o que é pedido.
2. Comando de terminal (`openptl executar loja "df -h"`). Mais simples e serve a
   scripts, mas é pior para sessão aberta e para saber quem pede.
3. IA dentro do OpenPtl. Mais integrada; exige chave de API, custo e muita tela.
   Pode vir depois, sobre as mesmas ações.

## Como funciona

```text
IA ──MCP por stdin/stdout──► `openptl mcp` ──canal local──► OpenPtl aberto ──SSH──► servidor
```

- **[proposta]** A ponte é o próprio executável com o argumento `mcp`, e não um
  segundo programa: a release publica um arquivo só. Nesse modo ele não abre
  janela, não pega a trava de instância e não lê o cofre; só traduz MCP e
  repassa. Nada além do protocolo sai em stdout.
- **[proposta]** Canal próprio, separado do da extensão, com o mesmo mecanismo
  (named pipe ou socket `0600`, só do usuário, sem conexão remota).
- **[proposta]** Sem pareamento por código. Um programa do mesmo usuário poderia
  ler qualquer chave guardada pela ponte, então ela não provaria quem chama. A
  barreira é a confirmação na janela, em toda conexão. O nome da IA é o que ela
  declara no MCP e aparece como "diz ser Claude Code".

## Ações

| Ação | Recebe | Devolve |
| --- | --- | --- |
| `listar_servidores` | nada | id e nome dos liberados; sem endereço nem usuário |
| `conectar` | id do servidor | id da conexão |
| `executar` | conexão, comando, prazo em segundos | saída, erros, código de saída, se foi cortado |
| `desconectar` | conexão | nada |

- A conexão é só da IA. Ela não vê nem usa os terminais do usuário.
- Cada comando roda num canal `exec` próprio, sem PTY. Pasta e variáveis não
  passam de um para o outro; a descrição da ação avisa para usar `cd x && y`.
- **[proposta]** Prazo padrão de 60 s, máximo de 600 s. Ao vencer, o canal é
  fechado e a resposta avisa que o processo pode continuar no servidor.
- **[proposta]** Até 64 KiB de saída e 64 KiB de erros; acima disso ficam o
  começo e o fim, com a indicação do que foi omitido.
- **[proposta]** Um comando por vez em cada conexão, até 4 conexões.
- `sudo` que pede senha falha, por não haver terminal, e o erro é devolvido.

## Permissões

1. **Chave geral**, desligada por padrão, nas Configurações, uma por cofre.
   **[proposta]** O canal fica aberto com o aplicativo, porque trancado ele não
   consegue ler a chave; responde só "cofre trancado" ou "uso por IA desligado",
   sem mais nada. A tela mostra o comando para cadastrar o OpenPtl na IA.
2. **Servidor liberado para IA**, um a um; nenhum vem liberado.
3. **Conectar** sempre pergunta na janela.
4. **Executar**, conforme o modo do servidor:
   - *perguntar a cada comando* (padrão);
   - *livre durante a conexão*: a pergunta ao conectar diz isso com destaque.
   Na pergunta de um comando há também "Permitir tudo nesta conexão".

A pergunta mostra o servidor, quem diz estar pedindo e o comando **inteiro**,
com caracteres invisíveis e quebras de linha à vista. **[proposta]** O botão de
permitir não é acionado por Enter e só habilita depois de meio segundo. Sem
resposta em 2 minutos, nada é executado e a IA recebe essa informação.

Chave geral, servidores liberados e modo são deste aparelho: arquivo
`agent_access.bin` próprio, cifrado no cofre, fora da sincronização. Liberar em
um computador não libera nos outros. Com o cofre trancado, toda ação responde
"cofre trancado".

**[proposta]** Servidor de identidade **desconhecida**: a janela mostra a
impressão digital, e aceitar só grava a chave. O fluxo atual
(`src/ui/session_flow.rs`) abriria um terminal do usuário, então não serve como
está. Identidade **trocada**: recusada para a IA, sem pergunta; o usuário precisa
conectar ele mesmo e decidir.

**[proposta]** As chamadas esperam a resposta do usuário e o fim do comando. Se a
IA cancela, ou a ponte cai, a pergunta some e o comando é interrompido: ninguém
aprova algo que já não é esperado. A janela minimizada pede atenção na barra de
tarefas, com o recurso que o `winit` já oferece.

## Cortar

Trancar o cofre (inclusive por inatividade), trocar de cofre, desligar a chave
geral, tirar a liberação do servidor, fechar o aplicativo ou clicar em "Cortar
acesso" fecha na hora as conexões da IA e a resposta em andamento.
**[proposta]** Antes de fechar, pede ao servidor que termine o comando, mas isso
não é garantido: como no prazo vencido, a tela avisa que ele pode continuar lá. Hoje
trancar não fecha sessões SSH: isto precisa ser feito para as da IA, sem mudar
as do usuário. Trancar e trocar de cofre têm mais de um caminho (a extensão chama
o cofre direto; a troca passa por `reopen_vault`), e o corte precisa valer em
todos. Se a ponte cai, as conexões dela também fecham.

**[proposta]** Comando da IA não conta como atividade do usuário. Assim o
trancamento automático continua valendo, e interrompe um trabalho longo se
ninguém estiver no computador.

## Acompanhar

Página "IA" no aplicativo: conexões abertas, comandos com horário, resultado,
saída, o que foi recusado, e o botão de cortar. Fica só em memória e é apagada ao
trancar. O diário geral registra conexão, recusa, corte e código de saída, mas
**não** o texto do comando nem a saída, que podem conter segredo.

## Atualização do aplicativo

O atualizador grava o novo executável em outra pasta, então o cadastro feito na IA
continua apontando para o antigo. **[proposta]** Na primeira versão, ponte e
aplicativo conferem a versão do protocolo; se não servir, a IA recebe um erro
pedindo para refazer o cadastro, e a tela mostra o comando novo. Caminho fixo de
instalação fica para quando houver instalador.

## Riscos que o usuário precisa ver na tela

- A saída dos comandos vai para o provedor da IA. `cat .env` entrega o conteúdo.
- Texto vindo do servidor pode tentar enganar a IA. É o motivo de perguntar a
  cada comando ser o padrão.
- A proteção mais forte é um usuário limitado no servidor.

## Limites do projeto

Regras do `CLAUDE.md`: Rust até 500 linhas e `.slint` até 250 por arquivo,
`backend` como única fachada da interface, nada bloqueante em callback, um
global `*Store` por fluxo, `.bin` novo na lista de exceções da limpeza. Sem
dependência nova se o protocolo necessário couber em pouco código.

## Fica a critério de quem constrói

Formato interno do canal, divisão dos módulos, biblioteca MCP ou implementação
própria, textos finais e disposição das telas.

## Pronto quando

- Testes cobrem: recusa, prazo vencido, saída cortada, cada forma de corte,
  servidor não liberado, cofre trancado e credencial ausente de toda resposta.
- Um cliente MCP de verdade conecta e executa num servidor SSH de teste local.
- O Claude Code lista, conecta e executa, com as perguntas na janela.
