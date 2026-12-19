//! Constantes de domínio compartilhadas entre vault, protocolos e apresentação.

/// Serviço usado como namespace no keychain do sistema operacional.
pub const APP_KEYRING_SERVICE: &str = "com.urubucode.openptl";

/// Pasta raiz do armazenamento criptografado local.
pub const STORAGE_DIR_NAME: &str = "OpenPtl";
/// Pasta que agrupa os cofres. Cada cofre tem um diretório próprio dentro
/// dela, com o conjunto completo de arquivos criptografados.
pub const VAULTS_DIR_NAME: &str = "vaults";
/// Índice dos cofres existentes e de qual está selecionado. Não é
/// criptografado: guarda apenas rótulo e data, nunca conteúdo — o mesmo nível
/// de exposição que `openptl.bin`, que já traz salt e verificador em claro.
pub const VAULTS_REGISTRY_FILE_NAME: &str = "vaults.bin";
/// Rótulo do cofre criado ao migrar uma instalação de cofre único.
pub const DEFAULT_VAULT_LABEL: &str = "Pessoal";
/// Restos de instalacoes anteriores, apagados na abertura. Nenhuma versao
/// atual le qualquer um dos dois.
pub const LEGACY_VAULT_FILE_NAME: &str = "vault.enc.json";
pub const LEGACY_PROFILE_DIR_NAME: &str = "default";
/// Limite do rótulo, para o índice não virar depósito de texto.
pub const VAULT_LABEL_MAX_LEN: usize = 60;
/// Arquivo principal de metadados do vault.
pub const OPENPTL_FILE_NAME: &str = "openptl.bin";
/// Arquivo com o payload de perfis criptografado.
pub const PROFILE_FILE_NAME: &str = "profile.bin";
/// Índice criptografado com os ids de host e keychain existentes.
pub const MANIFEST_FILE_NAME: &str = "manifest.bin";
/// Store criptografado de known_hosts, em arquivo próprio.
pub const KNOWN_HOSTS_FILE_NAME: &str = "known_hosts.bin";
/// Notas do usuário, em arquivo próprio pelo mesmo motivo do known_hosts.
pub const NOTES_FILE_NAME: &str = "notes.bin";
/// Logins de site, em arquivo próprio pelo mesmo motivo.
pub const SITE_LOGINS_FILE_NAME: &str = "site_logins.bin";
/// Pastas de conexões.
pub const GROUPS_FILE_NAME: &str = "groups.bin";
/// Chaves de acesso dos sites.
pub const PASSKEYS_FILE_NAME: &str = "passkeys.bin";
/// Senhas anteriores e lixeira dos logins de site. Local a este aparelho.
pub const SITE_ARCHIVE_FILE_NAME: &str = "site_archive.bin";
/// O que a IA pode usar. Local a este aparelho.
pub const AGENT_ACCESS_FILE_NAME: &str = "agent_access.bin";
/// Aplicativos autorizados neste aparelho. JSON cifrado, e nao bincode:
/// a lista de escopos vai crescer.
pub const APPS_FILE_NAME: &str = "apps.bin";
pub const AGENT_MANAGE_FILE_NAME: &str = "agent_manage.bin";
/// Extensões de navegador autorizadas. Local a este aparelho.
pub const BROWSER_PAIRINGS_FILE_NAME: &str = "browser_pairings.bin";
/// Chave que identifica este aplicativo para as extensões.
pub const KEYRING_BROWSER_IDENTITY: &str = "browser-identity";
/// Resumos das chaves já pareadas, para reconhecê-las com o cofre trancado.
pub const KEYRING_BROWSER_KNOWN: &str = "browser-known";
/// Destino de sincronização do cofre (Drive ou GitHub). Local a este
/// aparelho: não entra no log de mutações.
pub const SYNC_TARGET_FILE_NAME: &str = "sync_target.bin";
/// Preferência de sincronização automática do cofre.
pub const AUTO_SYNC_FILE_NAME: &str = "auto_sync.bin";

/// Preferencias de aparencia, fora do cofre: valem antes de ele abrir.
pub const PREFERENCES_FILE_NAME: &str = "preferences.json";

/// Plataforma descoberta de cada conexao. Cache derivado, fora do cofre.
pub const PLATFORMS_FILE_NAME: &str = "platforms.json";
/// Estado do log de mutações: relógio lógico, fila de envio e mapa CRDT.
/// Nunca vai para o Drive: é o diário local do dispositivo.
pub const MUTATIONS_FILE_NAME: &str = "mutations.bin";

/// Embrulho da chave mestra aberto pela assinatura de um Ledger. Opcional e
/// só local: nunca vai para o Drive.
pub const LEDGER_FILE_NAME: &str = "ledger.bin";

/// Extensão esperada nos arquivos de payload criptografado.
pub const STORAGE_FILE_EXTENSION: &str = "bin";

/// Versão do cabeçalho e dos arquivos do cofre.
///
/// Reiniciada em 1 com o formato de chave embrulhada: o anterior derivava a
/// chave de cifra direto da senha, não tinha AAD nem separação de domínio, e
/// nenhum cofre daquele formato precisa ser lido — o projeto não estava em uso.
pub const CURRENT_STORAGE_VERSION: u32 = 1;
/// Versão do esquema do payload cifrado.
pub const CURRENT_PAYLOAD_VERSION: u32 = 1;
/// Versão do formato de lote de mutações trafegado entre dispositivos.
///
/// 2: existe `site_login`. 3: existe `passkey`. 4: existem `group` e
/// `placement`. 5: o grupo tem `color` e `icon`. Só o lote que leva o
/// domínio novo usa a versão nova, para aparelho desatualizado continuar
/// sincronizando enquanto ninguém guardar um.
///
/// A 5 foi precisa, e não cautela: o diff emite `Set campo = null` para todo
/// campo que o diário tem e o modelo local não (`libs/mutations/diff.rs`).
/// Sem subir a versão, um aparelho ainda na 4 apagaria a cor e o ícone que
/// este acabou de gravar, calado, toda vez que tocasse no grupo. Parar a
/// sincronização e dizer `sync_requires_update` é alto; desfazer a escolha
/// de alguém sem avisar é pior.
pub const MUTATION_SCHEMA_VERSION: u32 = 5;
/// A versão de um lote com chave de acesso e sem pastas.
pub const MUTATION_PASSKEY_SCHEMA_VERSION: u32 = 3;
/// A versão de um lote com login de site e sem chave de acesso.
pub const MUTATION_LOGIN_SCHEMA_VERSION: u32 = 2;
/// A versão de um lote sem nenhum domínio novo.
pub const MUTATION_BASE_SCHEMA_VERSION: u32 = 1;

/// Chaves auxiliares do keychain usadas pela sincronização.
pub const KEYRING_REFRESH_TOKEN: &str = "google-drive-refresh-token";
pub const KEYRING_USER_EMAIL: &str = "google-user-email";
pub const KEYRING_USER_NAME: &str = "google-user-name";
pub const KEYRING_USER_PICTURE: &str = "google-user-picture";

/// Identificadores do Google Drive usados pelo armazenamento remoto.
pub const DRIVE_FOLDER_MIME_TYPE: &str = "application/vnd.google-apps.folder";
pub const DRIVE_ROOT_FOLDER_NAME: &str = "OpenPtl";
pub const DRIVE_TOP_PARENT_ID: &str = "root";

/// Prefixo do cabecalho remoto, versionado por UUIDv7.
///
/// Versionado porque o Drive nao tem compare-and-swap: trocar a senha mestre
/// publica um cabecalho NOVO em vez de reescrever o antigo. Com nome fixo, o
/// `ensure_remote_header` via que ja existia um e nunca o atualizava, entao um
/// aparelho novo precisava da senha ANTIGA para sempre.
pub const REMOTE_HEADER_PREFIX: &str = "header-";
/// Prefixo dos snapshots remotos. É o único metadado de nome que expomos ao
/// Drive: sem ele, descobrir o snapshot exigiria baixar a pasta inteira.
pub const REMOTE_SNAPSHOT_PREFIX: &str = "snapshot-";
/// Quantidade de lotes remotos que dispara a compactação num snapshot novo.
pub const REMOTE_COMPACTION_THRESHOLD: usize = 200;

/// Tempo máximo de espera pelo retorno do navegador durante o login.
pub const AUTH_CALLBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// Lista oficial de servidores de autenticação. É consultada a cada login e
/// mesclada com os servidores que o usuário cadastrou localmente.
pub const AUTH_SERVERS_URL: &str =
    "https://raw.githubusercontent.com/UrubuCode/OpenPtl/refs/heads/main/auth-servers.json";
/// Tempo máximo para buscar a lista oficial. Falhar aqui não impede o login:
/// o aplicativo segue com os servidores que já conhece.
pub const AUTH_SERVERS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Manifestos de versão publicados junto com cada release.
pub const RELEASE_MANIFEST_STABLE_URL: &str =
    "https://github.com/UrubuCode/OpenPtl/releases/latest/download/latest.json";
pub const RELEASE_MANIFEST_CANARY_URL: &str =
    "https://github.com/UrubuCode/OpenPtl/releases/download/canary-latest/latest.json";

/// Chave pública minisign das releases. É a mesma que o instalador do Tauri
/// usava: os artefatos já publicados continuam válidos.
pub const RELEASE_PUBLIC_KEY: &str =
    "untrusted comment: minisign public key: 6E304272803B7E81\nRWSBfjuAckIwbu3kj/A7fXPqRAm0U4Vdh6hB//vYmtuMTglvEJrhxqZx\n";

/// Identificação enviada ao consultar as releases.
pub const RELEASE_USER_AGENT: &str = "OpenPtl-Updater";

/// Nome sugerido para o repositório privado que guarda os cofres no GitHub.
/// Quando a instalação do aplicativo libera mais de um repositório e nenhum
/// foi escolhido, é este o procurado.
pub const GITHUB_DEFAULT_REPOSITORY_NAME: &str = "openptl-vault";
/// Versão da API REST do GitHub pedida em toda requisição.
pub const GITHUB_API_VERSION: &str = "2022-11-28";
/// Identificação enviada ao GitHub, que recusa requisições sem ela.
pub const GITHUB_USER_AGENT: &str = "OpenPtl";
/// Mensagem de todo commit gerado pela sincronização. Fixa de propósito: o
/// histórico do repositório não pode contar o que mudou nem em qual aparelho.
pub const GITHUB_COMMIT_MESSAGE: &str = "sync";
/// Maior objeto aceito no envio. A API de conteúdo recebe o arquivo em base64
/// dentro de um JSON; acima disto o envio é recusado aqui, com erro claro.
pub const GITHUB_MAX_OBJECT_BYTES: usize = 50 * 1024 * 1024;
/// Tentativas de uma chamada ao GitHub antes de desistir, contando esperas por
/// limite de requisições e disputas de escrita no mesmo ramo.
pub const GITHUB_REQUEST_ATTEMPTS: u32 = 4;
/// Espera máxima por um limite de requisições. Acima disto a rodada falha com
/// o motivo, em vez de parecer travada.
pub const GITHUB_RATE_LIMIT_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// `client_id` do GitHub App "OpenPtl". É público: o fluxo de dispositivo não
/// usa `client_secret`. Registrado em github.com/settings/apps; vazio, o login
/// pelo GitHub é recusado.
pub const GITHUB_APP_CLIENT_ID: &str = "Iv23li2umd9mFpLj33Ai";
/// Página onde o usuário instala o aplicativo no repositório do cofre, no
/// formato `https://github.com/apps/<slug>/installations/new`.
pub const GITHUB_APP_INSTALL_URL: &str = "https://github.com/apps/openptl/installations/new";
/// Endpoints do fluxo de dispositivo. Ficam em github.com, não na API.
pub const GITHUB_DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
pub const GITHUB_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
/// Só endereços daqui são abertos no navegador durante o login.
pub const GITHUB_VERIFICATION_PREFIX: &str = "https://github.com/";
/// Token de renovação do GitHub no keychain. Chave própria: a do Drive
/// continua sendo `KEYRING_REFRESH_TOKEN`, e uma sessão não apaga a outra.
pub const KEYRING_GITHUB_REFRESH_TOKEN: &str = "github-refresh-token";
pub const KEYRING_GITHUB_USER_LOGIN: &str = "github-user-login";
/// Intervalo entre consultas quando o GitHub não informa um.
pub const GITHUB_DEVICE_DEFAULT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
/// Quanto o intervalo cresce a cada `slow_down`, como manda a RFC 8628.
pub const GITHUB_DEVICE_SLOW_DOWN_STEP: std::time::Duration = std::time::Duration::from_secs(5);
/// Validade do código quando o GitHub não informa uma.
pub const GITHUB_DEVICE_DEFAULT_EXPIRY: std::time::Duration = std::time::Duration::from_secs(900);
/// Falhas de rede seguidas toleradas enquanto se espera a confirmação.
pub const GITHUB_DEVICE_MAX_NETWORK_FAILURES: u32 = 3;
/// Folga antes do vencimento em que o token de acesso já é renovado.
pub const GITHUB_TOKEN_REFRESH_MARGIN: std::time::Duration = std::time::Duration::from_secs(300);
/// Tempo máximo de cada requisição do login.
pub const GITHUB_AUTH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
