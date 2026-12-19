//! Importar senhas de um navegador, pelo CSV que ele exporta.
//!
//! O OpenPtl não abre o banco de senhas de navegador nenhum: a razão está em
//! `libs/browsers.rs`. Aqui só se lê o arquivo que a pessoa exportou e
//! escolheu entregar.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Result};

use super::Backend;
use crate::libs::browsers::{self, Found};
use crate::libs::login_csv::{self, Imported, MAX_BYTES};
use crate::libs::models::{SiteLogin, SiteMatch, SiteUri};
use crate::libs::vault::normalize_site;

/// O que a prévia mostra, sem nenhuma senha.
pub struct ImportPlan {
    pub rows: Vec<PlannedLogin>,
}

pub struct PlannedLogin {
    pub title: String,
    pub site: String,
    pub username: String,
    /// Já existe no cofre, com o mesmo site e o mesmo usuário.
    pub repeated: bool,
    /// O login completo, guardado para a hora de gravar.
    pub login: SiteLogin,
}

/// O que a gravação conseguiu.
///
/// `refused` existe porque um endereço que o cofre recusa não pode derrubar
/// o lote inteiro: perder noventa importações por causa de uma seria pior do
/// que importar noventa e contar a que ficou de fora.
pub struct ImportOutcome {
    pub added: usize,
    pub refused: usize,
}

impl ImportPlan {
    pub fn fresh(&self) -> usize {
        self.rows.iter().filter(|row| !row.repeated).count()
    }
}

impl Backend {
    pub fn browsers_installed(&self) -> Vec<Found> {
        browsers::installed()
    }

    pub fn browser_open(&self, id: &str) -> Result<()> {
        browsers::open(id)
    }

    /// Lê o arquivo e monta a prévia FORA da thread da interface.
    ///
    /// Ler o CSV e comparar com o cofre inteiro custa proporcionalmente ao
    /// tamanho dos dois, e um cofre de navegador tem milhares de senhas.
    pub fn browser_csv_plan_async<F>(self: &Arc<Self>, path: PathBuf, on_done: F)
    where
        F: FnOnce(Result<ImportPlan>) + Send + 'static,
    {
        let backend = Arc::clone(self);
        self.runtime
            .spawn_blocking(move || on_done(backend.browser_csv_plan(&path)));
    }

    /// Lê o arquivo e monta a prévia, sem gravar nada.
    pub fn browser_csv_plan(&self, path: &Path) -> Result<ImportPlan> {
        let size = fs::metadata(path)
            .map_err(|error| anyhow!("Não deu para ler o arquivo: {error}"))?
            .len();
        if size > MAX_BYTES {
            return Err(anyhow!("Arquivo grande demais para ser um CSV de senhas"));
        }

        let text = fs::read_to_string(path)
            .map_err(|error| anyhow!("Não deu para ler o arquivo: {error}"))?;
        let found = login_csv::parse(&text)?;

        // O que já está no cofre, por (site, usuário). O resumo não traz
        // senha, que é o que se quer: comparar não precisa dela.
        let existing: Vec<(String, String)> = self
            .site_logins()?
            .into_iter()
            .flat_map(|login| {
                let user = login.username.to_lowercase();
                login
                    .uris
                    .into_iter()
                    .map(move |uri| (uri.uri.to_lowercase(), user.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();

        let rows = found
            .into_iter()
            .map(|item| plan_one(item, &existing))
            .collect();
        Ok(ImportPlan { rows })
    }

    /// Grava FORA da thread da interface.
    ///
    /// Cada login e uma cifragem mais uma escrita em disco; mil deles dentro
    /// do callback do Slint congelam a janela por segundos, e o sistema marca
    /// o programa como travado — porque ele esta.
    /// Grava FORA da thread da interface, avisando o andamento.
    ///
    /// `on_step(feitos, total)` chega de outra thread e serve só para a
    /// barra: nunca carrega conteúdo, só números.
    pub fn browser_csv_import_async<P, F>(
        self: &Arc<Self>,
        plan: ImportPlan,
        on_step: P,
        on_done: F,
    ) where
        P: Fn(usize, usize) + Send + 'static,
        F: FnOnce(Result<ImportOutcome>) + Send + 'static,
    {
        let backend = Arc::clone(self);
        self.runtime
            .spawn_blocking(move || on_done(backend.browser_csv_import(&plan, on_step)));
    }

    /// Guarda num lote só o que a prévia mostrou, pulando o que já existe.
    ///
    /// Em lote, e não um a um, porque cada gravação avulsa reescreve o
    /// arquivo e tira um retrato do cofre inteiro para o diário: mil logins
    /// eram mil retratos, e era isso que travava.
    ///
    /// Só acrescenta: nenhum login existente é alterado. Um importador que
    /// sobrescreve apaga em silêncio a senha que a pessoa trocou aqui depois.
    pub fn browser_csv_import(
        &self,
        plan: &ImportPlan,
        on_step: impl Fn(usize, usize),
    ) -> Result<ImportOutcome> {
        let fresh: Vec<SiteLogin> = plan
            .rows
            .iter()
            .filter(|row| !row.repeated)
            .map(|row| row.login.clone())
            .collect();

        let total = fresh.len();
        let (added, refused) = self
            .vault()?
            .site_logins_add_many(fresh, |done| on_step(done, total))?;
        Ok(ImportOutcome { added, refused })
    }
}

fn plan_one(item: Imported, existing: &[(String, String)]) -> PlannedLogin {
    // Mesma normalizacao que o cofre usa ao gravar; endereco que ele
    // recusaria entra como veio e falha na gravacao, com o motivo dele.
    let site = normalize_site(&item.url).unwrap_or_else(|_| item.url.clone());
    let repeated = existing
        .iter()
        .any(|(uri, user)| *uri == site.to_lowercase() && *user == item.username.to_lowercase());

    PlannedLogin {
        title: item.title.clone(),
        site: site.clone(),
        username: item.username.clone(),
        repeated,
        login: SiteLogin {
            title: item.title,
            username: item.username,
            password: item.password,
            notes: item.note.into(),
            uris: vec![SiteUri {
                uri: site,
                matching: SiteMatch::default(),
            }],
            ..SiteLogin::default()
        },
    }
}
