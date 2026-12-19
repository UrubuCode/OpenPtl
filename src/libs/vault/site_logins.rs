//! Logins de site, em `site_logins.bin`.
//!
//! O arquivo é decifrado a cada pedido e zerado ao sair de escopo: ao
//! contrário dos perfis, estes segredos não ficam na memória enquanto o cofre
//! está aberto.

use super::*;
use crate::constants::SITE_LOGINS_FILE_NAME;
use crate::libs::models::{SiteLogin, SiteLoginSummary, SiteLoginsBinPayload, SiteMatch, SiteUri};
use crate::libs::mutations::{EntityKind, MutationStore};
use crate::libs::totp::Totp;

impl VaultManager {
    fn site_logins_path(&self) -> PathBuf {
        self.storage_root.join(SITE_LOGINS_FILE_NAME)
    }

    /// Lista por título, sem segredos.
    pub fn site_logins_list(&self) -> Result<Vec<SiteLoginSummary>> {
        self.assert_unlocked()?;
        let mut logins: Vec<_> = self
            .read_site_logins_store()?
            .logins
            .iter()
            .map(|login| SiteLoginSummary {
                id: login.id.clone(),
                title: login.title.clone(),
                username: login.username.clone(),
                uris: login.uris.clone(),
                has_totp: !login.totp.is_empty(),
                favorite: login.favorite,
            })
            .collect();
        logins.sort_by_key(|login| (login.title.to_lowercase(), login.username.to_lowercase()));
        Ok(logins)
    }

    /// O login inteiro, com a senha: só para editar ou preencher.
    pub fn site_login(&self, id: &str) -> Result<SiteLogin> {
        self.assert_unlocked()?;
        self.read_site_logins_store()?
            .logins
            .into_iter()
            .find(|login| login.id == id)
            .ok_or_else(|| anyhow!("Login não encontrado"))
    }

    pub fn site_login_save(&mut self, mut login: SiteLogin) -> Result<SiteLogin> {
        self.assert_unlocked()?;
        normalize(&mut login)?;
        let now = Utc::now().timestamp();
        login.updated_at = now;

        let mut payload = self.read_site_logins_store()?;
        if login.id.is_empty() {
            login.id = uuid::Uuid::new_v4().to_string();
            login.created_at = now;
            payload.logins.push(login.clone());
        } else {
            // Id que sumiu foi removido em outro aparelho: recriar em silêncio
            // desfaria a remoção.
            let existing = payload
                .logins
                .iter_mut()
                .find(|item| item.id == login.id)
                .ok_or_else(|| anyhow!("Este login foi removido. Crie um novo."))?;
            login.created_at = existing.created_at;
            *existing = login.clone();
        }

        self.write_site_logins_store(&payload)?;
        self.capture_mutations()?;
        Ok(login)
    }

    /// Acrescenta vários logins de uma vez.
    ///
    /// Existe porque importar chamando `site_login_save` em laço é
    /// **quadrático**: cada chamada lê e reescreve o arquivo inteiro e, pior,
    /// chama `capture_mutations`, que serializa TODO o cofre — conexões,
    /// chaves, notas, hosts — para comparar com o diário. Mil logins eram mil
    /// retratos do cofre inteiro. Aqui é uma leitura, uma escrita e um
    /// retrato, e o tempo passa a crescer em linha reta.
    ///
    /// `on_step` recebe quantos já foram preparados, para a barra andar. Ele
    /// nunca vê o conteúdo: só o número.
    ///
    /// Um login inválido não derruba o lote; ele volta na contagem de
    /// recusados. Perder noventa importações por causa de uma seria pior.
    pub fn site_logins_add_many(
        &mut self,
        logins: Vec<SiteLogin>,
        mut on_step: impl FnMut(usize),
    ) -> Result<(usize, usize)> {
        self.assert_unlocked()?;
        let now = Utc::now().timestamp();
        let mut payload = self.read_site_logins_store()?;
        let (mut added, mut refused) = (0, 0);

        for (index, mut login) in logins.into_iter().enumerate() {
            on_step(index + 1);
            if normalize(&mut login).is_err() {
                refused += 1;
                continue;
            }
            login.id = uuid::Uuid::new_v4().to_string();
            login.created_at = now;
            login.updated_at = now;
            payload.logins.push(login);
            added += 1;
        }

        if added > 0 {
            self.write_site_logins_store(&payload)?;
            self.capture_mutations()?;
        }
        Ok((added, refused))
    }

    pub fn site_login_delete(&mut self, id: &str) -> Result<()> {
        self.assert_unlocked()?;
        let mut payload = self.read_site_logins_store()?;
        let before = payload.logins.len();
        payload.logins.retain(|login| login.id != id);
        if payload.logins.len() == before {
            return Err(anyhow!("Login não encontrado"));
        }
        self.write_site_logins_store(&payload)?;
        self.capture_mutations()
    }

    /// Apaga todos os logins, num lote só.
    ///
    /// Em lote pela mesma razão da importação: um a um, cada remoção reescreve
    /// o arquivo e tira um retrato do cofre inteiro para o diário.
    ///
    /// Não passa pela lixeira. A lixeira existe para o clique errado numa
    /// linha; isto aqui é um pedido explícito, com confirmação na tela, e
    /// encher a lixeira com tudo o que se quis apagar só atrapalharia quem
    /// está recomeçando a lista.
    pub fn site_logins_clear(&mut self) -> Result<usize> {
        self.assert_unlocked()?;
        let mut payload = self.read_site_logins_store()?;
        let removed = payload.logins.len();
        if removed == 0 {
            return Ok(0);
        }
        payload.logins.clear();
        self.write_site_logins_store(&payload)?;
        self.capture_mutations()?;
        Ok(removed)
    }

    /// O diário tem logins, mas o arquivo nunca foi escrito aqui.
    ///
    /// Acontece ao atualizar um aparelho que já recebia o estado de outro mais
    /// novo. Sem reconhecer o caso, a primeira captura compararia "nenhum
    /// login" com o diário e apagaria todos, em todos os aparelhos.
    pub(super) fn site_logins_unwritten(&self, store: &MutationStore) -> bool {
        !self.site_logins_path().exists()
            && !store.state.live_records(EntityKind::SiteLogin).is_empty()
    }

    pub(super) fn read_site_logins_store(&self) -> Result<SiteLoginsBinPayload> {
        let path = self.site_logins_path();
        if !path.exists() {
            return Ok(SiteLoginsBinPayload {
                version: CURRENT_PAYLOAD_VERSION,
                logins: Vec::new(),
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(SITE_LOGINS_FILE_NAME, ""),
            SITE_LOGINS_FILE_NAME,
        )
    }

    pub(super) fn write_site_logins_store(&self, payload: &SiteLoginsBinPayload) -> Result<()> {
        self.archive_site_logins(&payload.logins)?;
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            payload,
            &key,
            &self.aad_for(SITE_LOGINS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.site_logins_path(), &encrypted)
    }
}

fn normalize(login: &mut SiteLogin) -> Result<()> {
    let mut uris: Vec<SiteUri> = Vec::new();
    for item in &login.uris {
        let uri = normalize_site(&item.uri)?;
        if !uris.iter().any(|known| known.uri == uri) {
            let matching = item.matching;
            uris.push(SiteUri { uri, matching });
        }
    }
    login.uris = uris;
    // Chave ruim aparece agora, e não na hora de entrar no site.
    if !login.totp.is_empty() {
        Totp::parse(login.totp.expose())?;
    }
    login.username = login.username.trim().to_string();
    login.title = login.title.trim().to_string();
    if login.title.is_empty() {
        let first = login
            .uris
            .first()
            .ok_or_else(|| anyhow!("Informe um nome ou o endereço do site"))?;
        login.title = first
            .uri
            .split_once("://")
            .map(|(_, host)| host.to_string())
            .unwrap_or_default();
    }
    Ok(())
}

/// Há uma chave só na tela para todos os endereços: ela está ligada quando
/// nenhum vale para subdomínio.
pub fn sites_are_exact(uris: &[SiteUri]) -> bool {
    let wide = |item: &SiteUri| item.matching == SiteMatch::BaseDomain;
    !uris.is_empty() && !uris.iter().any(wide)
}

/// Troca os endereços pelos digitados, sem perder a regra de cada um.
///
/// Só muda a regra de quem já estava lá se o usuário mexeu na chave, e mesmo
/// assim "nunca" continua "nunca": a tela não o mostra, então ninguém pediu
/// para tirá-lo.
pub fn replace_sites(login: &mut SiteLogin, typed: Vec<String>, exact: bool) {
    let chosen = if exact {
        SiteMatch::Host
    } else {
        SiteMatch::BaseDomain
    };
    let untouched = sites_are_exact(&login.uris) == exact;
    let before = std::mem::take(&mut login.uris);
    login.uris = typed
        .into_iter()
        .map(|uri| {
            let known = normalize_site(&uri)
                .ok()
                .and_then(|origin| before.iter().find(|item| item.uri == origin));
            let matching = match known.map(|item| item.matching) {
                Some(rule) if untouched || rule == SiteMatch::Never => rule,
                _ => chosen,
            };
            SiteUri { uri, matching }
        })
        .collect();
}

/// Reduz o que foi digitado à origem: `exemplo.com/entrar` vira
/// `https://exemplo.com`.
/// A origem de um endereco digitado: `https://exemplo.com`, sem caminho.
///
/// Publica porque o importador de navegador precisa da MESMA normalizacao
/// para saber se um login ja existe. Uma segunda versao dela em outro
/// arquivo concordaria hoje e divergiria na primeira correcao.
pub fn normalize_site(input: &str) -> Result<String> {
    let typed = input.trim();
    let invalid = || anyhow!("Endereço de site inválido: {typed}");
    let full = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    let url = reqwest::Url::parse(&full).map_err(|_| invalid())?;
    let web = matches!(url.scheme(), "http" | "https");
    // `https://banco.com@outro.org` é outro.org, e engana quem lê.
    if !web || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(invalid());
    }
    Ok(url.origin().ascii_serialization())
}
