# Plano: armazenar o cofre no GitHub

Objetivo: o GitHub vira um destino de sincronização ao lado do Google Drive. Cada cofre escolhe um destino; o formato dos arquivos remotos não muda.

## Decisões

- **Um destino por cofre.** Drive ou GitHub, escolhido ao ligar a sincronização. Os dois ao mesmo tempo funcionariam pelo CRDT, mas dobram os casos de erro; fica para depois.
- **Repositório privado criado pelo app no primeiro login** quando a instalação não libera nenhum (`POST /user/repos`, `openptl-vault`, com commit inicial). Se o repositório criado não entrar na instalação, a tela pede para acrescentá-lo. Um cofre que já escolheu repositório nunca ganha outro. Mesmo layout com o mesmo layout da pasta do Drive: `<vault-id>/header-*.bin`, `<vault-id>/snapshot-<uuidv7>.bin` e `<vault-id>/<uuidv7>.bin`.
- **API de conteúdo do GitHub, sem `git` local.** Cada arquivo enviado vira um commit pela API (`PUT /repos/{owner}/{repo}/contents/{path}`). Arquivo só é criado, nunca atualizado, então não há SHA para disputar nem conflito de merge.
- **GitHub App, não OAuth App.** Um GitHub App "OpenPtl" com uma única permissão de repositório: `Contents: Read and write`. O usuário instala o app escolhendo **só** o repositório do cofre. O token alcança apenas esse repositório; com o escopo `repo` de um OAuth App alcançaria todo o código do usuário.
- **Login pelo fluxo de dispositivo do GitHub App** (`POST /login/device/code`, depois `POST /login/oauth/access_token`): o app mostra um código, o usuário confirma em github.com/login/device. Só o `client_id`, que é público, vai no binário: sem `client_secret` e sem o broker do `server/`, que continua sendo só do Google.
- **Token que expira.** O token de usuário dura 8 horas e vem com token de renovação de cerca de 6 meses. O de renovação vai para o keychain; o de acesso fica só em memória. Renovação vencida volta ao fluxo de dispositivo.
- **Biblioteca:** `octocrab` para a API.
- **Outros servidores git depois.** GitLab, Gitea ou servidor próprio entram como mais uma implementação do trait da etapa 1, usando `gix` (git em Rust, sem `git` instalado). Fica fora desta entrega: o push do `gix` é a parte menos madura e exige um clone local para manter.

## Pré-requisito (ação do dono do projeto)

Registrar o GitHub App em github.com/settings/apps/new:
- Nome "OpenPtl", sem webhook.
- Permissões de repositório `Contents: Read and write` e `Administration: Read and write` (esta só para criar o repositório do cofre), e nenhuma outra.
- "Enable Device Flow" ligado.
- Instalação permitida em qualquer conta.

O `client_id` e o endereço de instalação entram em `constants.rs`. A chave privada do app não é usada pelo OpenPtl; se for gerada, guardar no cofre `chaves`.

## Etapas

1. **Interface de armazenamento remoto (refatoração, sem mudança visível).**
   Hoje `operations.rs` e `remote.rs` chamam funções soltas de `drive.rs`. Criar em `libs/sync/store.rs` um trait com o que a sincronização usa:
   `ensure_vault_folder`, `list`, `create`, `download`, `delete` e `list_vaults`, com um tipo de metadado neutro no lugar de `DriveFileMetadata`.
   Implementar para o Drive movendo o código atual. Todos os testes de sincronização continuam passando sem alteração.
2. **Implementação do GitHub** em `libs/sync/github.rs`: localizar o repositório pela instalação (`GET /user/installations` e `GET /user/installations/{id}/repositories`), listar o diretório do cofre, criar arquivo, baixar e apagar. Arquivos são binários: enviar em base64 e baixar pelo endpoint de blob, porque o de conteúdo corta em 1 MB.
3. **Login** em `libs/sync/github_auth.rs`: fluxo de dispositivo, com espera respeitando `interval` e `slow_down`, cancelamento pelo `CancelToken`, renovação do token e token de renovação no keychain com chave própria.
4. **Escolha do destino.** Guardar por cofre qual destino ele usa, num `.bin` próprio (o formato local é posicional: não acrescentar campo a struct já persistida). A fachada `backend/sync.rs` escolhe a implementação do trait por esse valor.
5. **Tela.** Na área de sincronização: escolher Drive ou GitHub; guiar a criação do repositório privado (link para github.com/new já preenchido) e a instalação do app nele (link para a página de instalação); mostrar o código do fluxo de dispositivo, a conta e o repositório conectados. Se a instalação liberar mais de um repositório, o usuário escolhe qual.
6. **Depois desta entrega: servidor git qualquer.** Implementação do trait com `gix`: clone raso local, um commit por arquivo criado e, em push recusado, busca e nova tentativa. Login por token ou chave SSH informada pelo usuário.
7. **Testes.** Um armazenamento em memória que implementa o trait, para rodar a suíte de sincronização sem rede, mais testes do GitHub contra respostas gravadas.

## Riscos e limites

- **O histórico do git guarda tudo.** A compactação apaga lotes do diretório, mas eles continuam no histórico do repositório. Cifrados, não vazam conteúdo; o repositório só cresce. Documentar, e oferecer recriar o repositório se ficar grande.
- **Limite de requisições:** 5.000 por hora por token, que folga para um cofre pessoal. Tratar 403/429 com espera.
- **Metadados:** o GitHub vê quantos lotes existem e quando cada um foi enviado, o mesmo que o Google vê hoje. Os nomes continuam opacos.
- **Commits:** cada envio gera um commit com mensagem fixa e sem conteúdo identificável.
- **Permissão insuficiente:** se a instalação não incluir o repositório, a API responde 404, não 403. A tela deve dizer para revisar a instalação, não que o repositório não existe.
- **Coordenação:** a sincronização está sendo mexida por outro dev na `new-update`. A etapa 1 toca os mesmos arquivos e deve entrar logo depois do trabalho dele, para não gerar conflito.
