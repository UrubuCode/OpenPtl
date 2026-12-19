//! Grupos de conexões, em `groups.bin`.

use super::mutations::record_into;
use super::*;
use crate::constants::GROUPS_FILE_NAME;
use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::models::{Group, GroupsBinPayload, Placement};
use crate::libs::mutations::{EntityKind, MutationStore};

impl VaultManager {
    pub fn group_tree(&self) -> Result<GroupTree> {
        Ok(GroupTree::new(self.read_groups_store()?))
    }

    /// Cria, renomeia ou muda de lugar. `id` vazio cria.
    pub fn group_save(&mut self, mut group: Group) -> Result<Group> {
        let mut payload = self.read_groups_store()?;
        let tree = GroupTree::new(payload.clone());
        group.name = group.name.trim().to_string();
        if group.name.is_empty() {
            return Err(anyhow!("Dê um nome ao grupo"));
        }
        // Cor e ícone desconhecidos viram o padrão em vez de erro. Vêm de um
        // aparelho mais novo, com uma tabela maior; recusar o grupo inteiro
        // por causa de um enfeite seria perder o que importa pelo que não
        // importa.
        group.color = crate::libs::group_style::clean_colour(&group.color);
        group.icon = crate::libs::group_style::clean_icon(&group.icon);
        if group.parent_id != ROOT && tree.get(&group.parent_id).is_none() {
            return Err(anyhow!("O grupo de destino não existe mais"));
        }
        let twin = tree.find(&group.parent_id, &group.name);
        if twin.is_some_and(|found| found.id != group.id) {
            return Err(anyhow!("Já há um grupo com esse nome aqui"));
        }
        if group.id.is_empty() {
            group.id = uuid::Uuid::new_v4().to_string();
            group.created_at = Utc::now().timestamp();
            payload.groups.push(group.clone());
        } else {
            if group.parent_id != ROOT && tree.is_within(&group.parent_id, &group.id) {
                return Err(anyhow!("Um grupo não cabe dentro dele mesmo"));
            }
            let saved = payload.groups.iter_mut().find(|item| item.id == group.id);
            let saved = saved.ok_or_else(|| anyhow!("Este grupo não existe mais"))?;
            group.created_at = saved.created_at;
            *saved = group.clone();
        }
        self.write_groups_store(&payload)?;
        self.capture_mutations()?;
        Ok(group)
    }

    /// Só o grupo some: o que está nele sobe um nível.
    pub fn group_delete(&mut self, id: &str) -> Result<()> {
        let mut payload = self.read_groups_store()?;
        let tree = GroupTree::new(payload.clone());
        let parent = tree.get(id).map(|group| group.parent_id.clone());
        let parent = parent.ok_or_else(|| anyhow!("Este grupo não existe mais"))?;
        payload.groups.retain(|group| group.id != id);
        for group in &mut payload.groups {
            if group.parent_id == id {
                group.parent_id = parent.clone();
            }
        }
        for place in &mut payload.places {
            if place.group_id == id {
                place.group_id = parent.clone();
            }
        }
        payload.places.retain(|place| place.group_id != ROOT);
        self.write_groups_store(&payload)?;
        self.capture_mutations()
    }

    /// Exclui todas as conexões e grupos, num lote só. Chaves, confiáveis,
    /// logins e notas ficam.
    pub fn connections_clear(&mut self) -> Result<()> {
        let mut folders = self.read_groups_store()?;
        folders.groups.clear();
        folders.places.clear();
        self.write_groups_store(&folders)?;
        let payload = self.payload_mut()?;
        payload.connections.clear();
        touch_local_change(payload);
        self.persist()
    }

    /// Põe a conexão num grupo, ou na raiz.
    pub fn connection_place(&mut self, connection_id: &str, group_id: &str) -> Result<()> {
        self.connections_place(&[connection_id.to_string()], group_id)
    }

    /// Várias de uma vez, num lote só.
    pub fn connections_place(&mut self, ids: &[String], group_id: &str) -> Result<()> {
        let mut payload = self.read_groups_store()?;
        if group_id != ROOT && !payload.groups.iter().any(|group| group.id == group_id) {
            return Err(anyhow!("O grupo de destino não existe mais"));
        }
        let before = payload.places.clone();
        payload.places.retain(|place| !ids.contains(&place.id));
        if group_id != ROOT {
            let ids: std::collections::BTreeSet<_> = ids.iter().collect();
            payload.places.extend(ids.into_iter().map(|id| Placement {
                id: id.clone(),
                group_id: group_id.into(),
            }));
        }
        if payload.places == before {
            return Ok(());
        }
        self.write_groups_store(&payload)?;
        self.capture_mutations()
    }

    /// O grupo deste caminho, criando o que faltar. Vazio é a raiz.
    pub fn group_at(&mut self, path: &[String]) -> Result<String> {
        let mut parent = ROOT.to_string();
        for name in path {
            let known = self.group_tree()?.find(&parent, name).map(|g| g.id.clone());
            parent = match known {
                Some(id) => id,
                None => {
                    let group = Group {
                        name: name.clone(),
                        parent_id: parent,
                        ..Group::default()
                    };
                    self.group_save(group)?.id
                }
            };
        }
        Ok(parent)
    }

    /// O diário tem grupos, mas o arquivo nunca foi escrito aqui. O mesmo caso
    /// de `site_logins_unwritten`.
    pub(super) fn groups_unwritten(&self, store: &MutationStore) -> bool {
        let known = [EntityKind::Group, EntityKind::Placement];
        !self.groups_path().exists()
            && known
                .iter()
                .any(|kind| !store.state.live_records(*kind).is_empty())
    }

    fn groups_path(&self) -> PathBuf {
        self.storage_root.join(GROUPS_FILE_NAME)
    }

    pub(super) fn read_groups_store(&self) -> Result<GroupsBinPayload> {
        self.assert_unlocked()?;
        let path = self.groups_path();
        if !path.exists() {
            return Ok(GroupsBinPayload {
                version: CURRENT_PAYLOAD_VERSION,
                ..GroupsBinPayload::default()
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        let decoded = decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(GROUPS_FILE_NAME, ""),
            GROUPS_FILE_NAME,
        );
        match decoded {
            Ok(payload) => Ok(payload),
            // Gravado por uma versão que não conhecia `color` e `icon`.
            //
            // `groups.bin` é posicional, então um campo a mais o torna
            // ilegível — mas ele é um cache: o diário de mutações guarda cada
            // grupo campo a campo, em JSON, e é dele que este arquivo nasce.
            // Reconstruir devolve a verdade; não é remendo.
            //
            // Devolver vazio aqui é que seria o desastre: `logical_snapshot`
            // leria zero grupos, `record_local` emitiria a exclusão de todos
            // eles, e a organização sumiria também nos outros aparelhos.
            Err(_) => self.groups_from_log(),
        }
    }

    /// Os grupos como o diário os conhece.
    fn groups_from_log(&self) -> Result<GroupsBinPayload> {
        let state = self.read_mutation_store()?.state;
        let mut groups = Vec::new();
        for (id, object) in state.live_records(EntityKind::Group) {
            groups.push(record_into::<Group>(Group::default(), &id, &object)?);
        }
        let mut places = Vec::new();
        for (id, object) in state.live_records(EntityKind::Placement) {
            places.push(record_into::<Placement>(
                Placement::default(),
                &id,
                &object,
            )?);
        }
        Ok(GroupsBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            groups,
            places,
        })
    }

    pub(super) fn write_groups_store(&self, payload: &GroupsBinPayload) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            payload,
            &key,
            &self.aad_for(GROUPS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.groups_path(), &encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use crate::constants::{MUTATION_BASE_SCHEMA_VERSION, MUTATION_SCHEMA_VERSION};
    use tempfile::{tempdir, TempDir};

    const PASSWORD: &str = "senha-mestra-longa";

    fn open_vault() -> (TempDir, VaultManager) {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        (dir, vault)
    }

    fn group(name: &str, parent: &str) -> Group {
        Group {
            name: name.into(),
            parent_id: parent.into(),
            ..Group::default()
        }
    }

    fn host(vault: &mut VaultManager, name: &str) -> String {
        let profile = ConnectionProfile {
            name: name.into(),
            host: "10.0.0.1".into(),
            ..ConnectionProfile::default()
        };
        vault.connection_save(profile).expect("conexao").id
    }

    fn deliver(from: &VaultManager, to: &mut VaultManager) {
        let session = from.begin_sync().expect("sessao");
        let batches: Vec<_> = from
            .pending_batches(&session)
            .expect("lotes")
            .into_iter()
            .map(|batch| (batch.mutation_id.to_string(), batch))
            .collect();
        let session = to.begin_sync().expect("sessao");
        to.ingest_remote(&session, &batches, Vec::new())
            .expect("receber");
    }

    #[test]
    fn folders_are_made_moved_and_protected_from_nonsense() {
        let (_dir, mut vault) = open_vault();
        let clients = vault.group_save(group(" Clientes ", ROOT)).expect("criar");
        assert_eq!(clients.name, "Clientes");
        let shop = vault.group_save(group("Loja", &clients.id)).expect("criar");
        assert!(
            vault.group_save(group("clientes", ROOT)).is_err(),
            "repetida"
        );
        assert!(vault.group_save(group("Clientes", &clients.id)).is_ok());
        assert!(vault.group_save(group("  ", ROOT)).is_err());
        assert!(vault.group_save(group("X", "sumiu")).is_err());

        let mut inside = clients.clone();
        inside.parent_id = shop.id.clone();
        assert!(vault.group_save(inside).is_err(), "dentro dela mesma");
        let mut moved = shop.clone();
        (moved.name, moved.parent_id) = ("Lojas".into(), ROOT.into());
        vault.group_save(moved).expect("mover e renomear");
        assert_eq!(vault.group_tree().expect("ler").label(&shop.id), "Lojas");
    }

    #[test]
    fn deleting_a_folder_never_deletes_what_is_in_it() {
        let (_dir, mut vault) = open_vault();
        let top = vault.group_save(group("Clientes", ROOT)).expect("criar").id;
        let middle = vault.group_save(group("Marke", &top)).expect("criar").id;
        let deep = vault
            .group_save(group("Testes", &middle))
            .expect("criar")
            .id;
        let id = host(&mut vault, "Servidor");
        vault.connection_place(&id, &middle).expect("guardar");
        assert!(vault.connection_place(&id, "sumiu").is_err());

        vault.group_delete(&middle).expect("excluir");
        let tree = vault.group_tree().expect("ler");
        assert_eq!(tree.group_of(&id), top);
        assert_eq!(tree.label(&deep), "Clientes / Testes");
        vault.group_delete(&top).expect("excluir");
        assert_eq!(vault.group_tree().expect("ler").group_of(&id), ROOT);
        assert_eq!(vault.connections_list().expect("lista").len(), 1);

        // Excluída a conexão, o lugar dela vai junto.
        vault.connection_place(&id, &deep).expect("guardar");
        vault.connection_delete(&id).expect("excluir");
        assert!(vault.read_groups_store().expect("ler").places.is_empty());
    }

    #[test]
    fn clearing_takes_connections_and_folders_and_nothing_else() {
        let (_a, mut first) = open_vault();
        let (_b, mut second) = open_vault();
        let folder = first.group_save(group("Clientes", ROOT)).expect("criar").id;
        let id = host(&mut first, "Servidor");
        first.connection_place(&id, &folder).expect("guardar");
        let key = KeychainEntry {
            name: "Chave".into(),
            private_key: Some("segredo".into()),
            ..KeychainEntry::default()
        };
        first.keychain_save(key).expect("chave");
        deliver(&first, &mut second);
        assert_eq!(second.connections_list().expect("lista").len(), 1);

        first.connections_clear().expect("limpar");
        first.lock();
        assert!(first.connections_clear().is_err(), "trancado");
        first.unlock(PASSWORD.into()).expect("abrir");
        deliver(&first, &mut second);
        for vault in [&first, &second] {
            assert!(vault.connections_list().expect("lista").is_empty());
            assert!(vault.group_tree().expect("ler").all().is_empty());
            assert_eq!(vault.keychain_list().expect("chaves").len(), 1);
        }
    }

    #[test]
    fn folders_survive_locking_travel_and_are_rebuilt() {
        let (_a, mut first) = open_vault();
        let (dir, mut second) = open_vault();
        let folder = first.group_save(group("Clientes", ROOT)).expect("criar").id;
        let id = host(&mut first, "Servidor");
        first.connection_place(&id, &folder).expect("guardar");
        first.persist().expect("a limpeza não leva o arquivo");
        first.lock();
        assert!(first.group_tree().is_err());
        first.unlock(PASSWORD.into()).expect("abrir");

        deliver(&first, &mut second);
        let label = |vault: &VaultManager| {
            let tree = vault.group_tree().expect("ler");
            tree.label(tree.group_of(&id))
        };
        assert_eq!(label(&second), "Clientes");
        // Aparelho recém-atualizado: o diário tem, o arquivo não.
        fs::remove_file(dir.path().join("cofre").join(GROUPS_FILE_NAME)).expect("apagar");
        host(&mut second, "Outro");
        assert_eq!(label(&second), "Clientes");
    }

    /// Só quem usa grupos exige o aplicativo novo nos outros aparelhos.
    #[test]
    fn only_folders_ask_for_the_newest_schema() {
        let (_dir, mut vault) = open_vault();
        host(&mut vault, "Servidor");
        let session = vault.begin_sync().expect("sessao");
        let versions = |vault: &VaultManager| -> Vec<u32> {
            let batches = vault.pending_batches(&session).expect("lotes");
            batches.iter().map(|batch| batch.schema_version).collect()
        };
        let before = versions(&vault);
        assert!(before.iter().all(|v| *v == MUTATION_BASE_SCHEMA_VERSION));
        let snapshot = |vault: &VaultManager| {
            let taken = vault.snapshot_for_compaction(&session).expect("retrato");
            taken.schema_version
        };
        assert!(snapshot(&vault) < MUTATION_SCHEMA_VERSION);
        vault.group_save(group("Clientes", ROOT)).expect("criar");
        assert_eq!(versions(&vault).last(), Some(&MUTATION_SCHEMA_VERSION));
        assert_eq!(snapshot(&vault), MUTATION_SCHEMA_VERSION);
    }

    /// Como a versão 1 gravava um grupo: quatro campos, sem cor nem ícone.
    #[derive(serde::Serialize)]
    struct GroupV1 {
        id: String,
        name: String,
        parent_id: String,
        created_at: i64,
    }

    #[derive(serde::Serialize)]
    struct PayloadV1 {
        version: u32,
        groups: Vec<GroupV1>,
        places: Vec<Placement>,
    }

    /// Os bytes da versão 1 NÃO abrem mais, e isso é esperado: `color` e
    /// `icon` entraram em `Group`, e o formato é posicional. O que torna isso
    /// aceitável aqui — e não em `ConnectionProfile` — é que `groups.bin`
    /// nasce do diário; o teste seguinte prova que nada se perde. Se um dia
    /// este arquivo deixar de ser derivado, campo novo volta a ser proibido.
    #[test]
    fn the_first_format_no_longer_decodes() {
        let bytes = b"\x01\x01\x01a\x01b\x01c\x02\x01\x01d\x01e";
        assert!(
            decode_bin::<GroupsBinPayload>(bytes, "v1").is_err(),
            "se isto passar, a struct voltou a caber no formato antigo e o \
             caminho de reconstrucao nunca mais sera exercitado",
        );
    }

    /// Atualizar o programa não pode custar a organização de ninguém.
    #[test]
    fn a_file_from_the_previous_format_is_rebuilt_from_the_log() {
        let (dir, mut vault) = open_vault();
        let top = vault.group_save(group("Clientes", ROOT)).expect("criar").id;
        let id = host(&mut vault, "Servidor");
        vault.connection_place(&id, &top).expect("guardar");

        // Põe no lugar de `groups.bin` o que a versao anterior teria gravado.
        let old = PayloadV1 {
            version: 1,
            groups: vec![GroupV1 {
                id: top.clone(),
                name: "Clientes".into(),
                parent_id: ROOT.into(),
                created_at: 1,
            }],
            places: vec![Placement {
                id: id.clone(),
                group_id: top.clone(),
            }],
        };
        let key = vault.local_file_key().expect("chave");
        let encrypted = encrypt_bin_payload(
            &old,
            &key,
            &vault.aad_for(GROUPS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )
        .expect("cifrar");
        let path = dir.path().join("cofre").join(GROUPS_FILE_NAME);
        write_bin_file(&path, &encrypted).expect("gravar");

        // O arquivo nao decodifica, e mesmo assim nada sumiu.
        let tree = vault.group_tree().expect("ler");
        assert_eq!(tree.all().len(), 1, "o grupo precisa sobreviver");
        assert_eq!(tree.group_of(&id), top, "a conexao continua no grupo");

        // E a proxima gravacao deixa o arquivo no formato novo.
        vault
            .group_save(group("Testes", ROOT))
            .expect("criar depois");
        let read = vault.read_groups_store().expect("reler");
        assert_eq!(read.groups.len(), 2);
    }

    /// Enfeite desconhecido não derruba o grupo.
    #[test]
    fn an_unknown_colour_falls_back_to_the_default() {
        let (_dir, mut vault) = open_vault();
        let saved = vault
            .group_save(Group {
                name: "Clientes".into(),
                color: "fucsia-neon".into(),
                icon: "chip".into(),
                ..Group::default()
            })
            .expect("criar");
        assert_eq!(saved.color, "", "o desconhecido vira o padrao");
        assert_eq!(saved.icon, "chip", "o conhecido fica");
    }

    /// Cor e ícone viajam para os outros aparelhos.
    #[test]
    fn the_style_travels_in_the_log() {
        let (_a, mut first) = open_vault();
        let (_b, mut second) = open_vault();
        first
            .group_save(Group {
                name: "Clientes".into(),
                color: "roxo".into(),
                icon: "chip".into(),
                ..Group::default()
            })
            .expect("criar");
        deliver(&first, &mut second);
        let tree = second.group_tree().expect("ler");
        let arrived = tree.all().first().cloned().expect("chegou");
        assert_eq!(arrived.color, "roxo");
        assert_eq!(arrived.icon, "chip");
    }
}
