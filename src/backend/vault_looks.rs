//! A aparência de cada cofre na tela de abertura.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;

use super::Backend;
use crate::libs::vault_looks::{self, ImageChange, VaultLook};

impl Backend {
    /// Cada aparência com o caminho da imagem, quando há uma.
    pub fn vault_looks(&self) -> Result<BTreeMap<String, (VaultLook, Option<PathBuf>)>> {
        let root = self.registry()?.storage_root().to_path_buf();
        Ok(vault_looks::load(&root)
            .into_iter()
            .map(|(id, look)| {
                let image = vault_looks::image_path(&root, &look);
                (id, (look, image))
            })
            .collect())
    }

    pub fn vault_set_look(
        &self,
        id: &str,
        colour: &str,
        icon: &str,
        image: ImageChange,
    ) -> Result<()> {
        // O registro fica travado até o fim: duas gravações não se atropelam.
        let registry = self.registry()?;
        vault_looks::save(registry.storage_root(), id, colour, icon, image)
    }
}
