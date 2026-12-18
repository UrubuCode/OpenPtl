//! Leitura e revogação do arquivo `known_hosts`.
//!
//! O conteúdo pertence ao cofre, que o exporta para um caminho de trabalho e o
//! recaptura depois. Aqui fica apenas o formato OpenSSH: ler, interpretar e
//! remover linhas. A verificação da chave apresentada por um servidor é do
//! transporte, não deste módulo.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::libs::models::KnownHostEntry;

/// Lista as entradas do arquivo, ignorando linhas vazias e comentários.
pub fn known_hosts_list(path_override: Option<&str>) -> Result<Vec<KnownHostEntry>> {
    let path = resolve_known_hosts_path(path_override)?;
    ensure_known_hosts_file(&path)?;

    let raw = fs::read_to_string(&path)
        .with_context(|| format!("Falha ao ler known_hosts em {}", path.display()))?;

    let mut entries = Vec::new();
    for line in raw.lines() {
        if let Some(entry) = parse_known_host_line(line, &path) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

fn parse_known_host_line(line: &str, source_path: &Path) -> Option<KnownHostEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    let parts = trimmed.split_whitespace().collect::<Vec<_>>();
    if parts.len() < 3 {
        return None;
    }

    let host_token = parts[0].split(',').next().unwrap_or(parts[0]);
    let (host, port) = parse_host_port(host_token);
    let key_type = parts[1].to_string();
    let fingerprint = decode_known_host_fingerprint(parts[2]);

    Some(KnownHostEntry {
        host,
        port,
        key_type,
        fingerprint,
        line_raw: trimmed.to_string(),
        path: source_path.to_string_lossy().to_string(),
    })
}

fn parse_host_port(host_token: &str) -> (String, u16) {
    if host_token.starts_with('[') {
        if let Some(close_idx) = host_token.find(']') {
            let host = host_token[1..close_idx].to_string();
            if let Some(port_text) = host_token.get(close_idx + 2..) {
                if let Ok(port) = port_text.parse::<u16>() {
                    return (host, port);
                }
            }
            return (host, 22);
        }
    }
    (host_token.to_string(), 22)
}

fn decode_known_host_fingerprint(base64_key: &str) -> String {
    match BASE64.decode(base64_key) {
        Ok(bytes) => host_fingerprint(&bytes),
        Err(_) => "-".to_string(),
    }
}

fn host_fingerprint(host_key: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(host_key);
    format!("SHA256:{}", BASE64.encode(hasher.finalize()))
}

fn ensure_known_hosts_file(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "Falha ao criar diretorio de known_hosts: {}",
                parent.display()
            )
        })?;
    }
    if !path.exists() {
        fs::write(path, "")
            .with_context(|| format!("Falha ao criar arquivo known_hosts em {}", path.display()))?;
    }
    Ok(())
}

fn resolve_known_hosts_path(configured: Option<&str>) -> Result<PathBuf> {
    let from_settings = configured
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let path = if let Some(path) = from_settings {
        PathBuf::from(path)
    } else {
        default_known_hosts_path()?
    };

    if path.is_absolute() {
        Ok(path)
    } else {
        std::env::current_dir()
            .map_err(|error| anyhow!("Falha ao resolver diretorio atual: {}", error))
            .map(|cwd| cwd.join(path))
    }
}

fn default_known_hosts_path() -> Result<PathBuf> {
    if let Some(home) = env::var_os("HOME") {
        return Ok(PathBuf::from(home).join(".ssh").join("known_hosts"));
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        return Ok(PathBuf::from(home).join(".ssh").join("known_hosts"));
    }
    Err(anyhow!(
        "Nao foi possivel descobrir HOME/USERPROFILE para known_hosts"
    ))
}

/// Um host confiável, como registro sincronizável.
///
/// Um por par (padrão de host, chave pública). A chave entra na identidade de
/// propósito: ed25519 e rsa do mesmo servidor coexistem, e rotação vira lápide
/// no registro antigo mais um registro novo. Se a chave fosse apenas um campo
/// de (host, porta), dois aparelhos aceitando chaves diferentes — uma delas
/// possivelmente de um intermediário — seriam resolvidos em silêncio pelo LWW.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedHost {
    /// Padrão como veio na linha. Pode ser `|1|salt|hash` (host anonimizado).
    pub host: String,
    pub port: u16,
    pub key_type: String,
    /// Base64 do blob da chave, como no arquivo.
    pub key: String,
    /// `@cert-authority`, `@revoked`, ou vazio.
    pub marker: String,
}

impl TrustedHost {
    /// Id determinístico: dois aparelhos que aceitam a mesma chave convergem
    /// para o mesmo registro, sem combinar nada. O hash só dá tamanho fixo e
    /// evita separadores na chave do mapa; o log já é cifrado.
    pub fn record_id(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(known_host_token(&self.host, self.port).as_bytes());
        hasher.update(b"\n");
        hasher.update(self.key_type.as_bytes());
        hasher.update(b"\n");
        hasher.update(self.key.as_bytes());
        to_hex(&hasher.finalize())
    }

    /// A linha como ela vai para o arquivo de trabalho.
    pub fn to_line(&self) -> String {
        let token = known_host_token(&self.host, self.port);
        if self.marker.is_empty() {
            format!("{} {} {}", token, self.key_type, self.key)
        } else {
            format!("{} {} {} {}", self.marker, token, self.key_type, self.key)
        }
    }
}

/// Lê todos os hosts de um conteúdo de `known_hosts`.
///
/// Uma linha com vários padrões (`a,b,1.2.3.4`) vira um registro por padrão:
/// revogar um deles não pode depender de reescrever a linha dos outros. O
/// parser anterior só olhava o primeiro padrão e confundia o marcador com o
/// host.
pub fn parse_trusted_hosts(content: &str) -> Vec<TrustedHost> {
    let mut hosts = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let mut parts = trimmed.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };

        let (marker, host_field) = if first.starts_with('@') {
            match parts.next() {
                Some(value) => (first.to_string(), value),
                None => continue,
            }
        } else {
            (String::new(), first)
        };

        let (Some(key_type), Some(key)) = (parts.next(), parts.next()) else {
            continue;
        };

        for pattern in host_field.split(',') {
            if pattern.is_empty() {
                continue;
            }
            let (host, port) = parse_host_port(pattern);
            hosts.push(TrustedHost {
                host,
                port,
                key_type: key_type.to_string(),
                key: key.to_string(),
                marker: marker.clone(),
            });
        }
    }

    hosts
}

/// Monta o arquivo de trabalho a partir dos registros.
///
/// Ordem explícita, não a de chegada: a materialização precisa ser igual em
/// todos os aparelhos para que o arquivo não vire uma diferença falsa.
pub fn render_trusted_hosts(hosts: &[TrustedHost]) -> String {
    let mut ordered: Vec<&TrustedHost> = hosts.iter().collect();
    ordered.sort_by(|a, b| {
        (&a.host, a.port, &a.key_type, &a.key).cmp(&(&b.host, b.port, &b.key_type, &b.key))
    });

    let mut out = String::new();
    for host in ordered {
        out.push_str(&host.to_line());
        out.push('\n');
    }
    out
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}

pub fn known_host_token(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{}]:{}", host, port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uma linha com varios padroes vira um registro por padrao.
    ///
    /// Revogar um deles nao pode depender de reescrever a linha dos outros.
    #[test]
    fn a_line_with_many_patterns_becomes_one_record_each() {
        let hosts = parse_trusted_hosts("a.example,b.example,10.0.0.1 ssh-ed25519 AAAA\n");
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[0].host, "a.example");
        assert_eq!(hosts[2].host, "10.0.0.1");
        // Mesma chave, hosts diferentes: ids diferentes.
        assert_ne!(hosts[0].record_id(), hosts[1].record_id());
    }

    /// O marcador nao pode ser confundido com o host, como o parser antigo fazia.
    #[test]
    fn a_marker_is_not_mistaken_for_the_host() {
        let hosts = parse_trusted_hosts("@cert-authority ca.example ssh-rsa BBBB\n");
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].host, "ca.example");
        assert_eq!(hosts[0].marker, "@cert-authority");
    }

    /// Duas chaves do mesmo host coexistem: ed25519 e rsa sao registros
    /// distintos, e rotacao vira lapide no antigo mais registro novo.
    #[test]
    fn two_keys_of_the_same_host_are_distinct_records() {
        let hosts = parse_trusted_hosts("srv.example ssh-ed25519 AAAA\nsrv.example ssh-rsa BBBB\n");
        assert_eq!(hosts.len(), 2);
        assert_ne!(hosts[0].record_id(), hosts[1].record_id());
    }

    /// A porta entra na identidade pelo token canonico.
    #[test]
    fn the_port_is_part_of_the_identity() {
        let padrao = parse_trusted_hosts("srv.example ssh-ed25519 AAAA\n");
        let outra = parse_trusted_hosts("[srv.example]:2222 ssh-ed25519 AAAA\n");
        assert_eq!(outra[0].port, 2222);
        assert_ne!(padrao[0].record_id(), outra[0].record_id());
    }

    /// A renderizacao e deterministica: a ordem de chegada nao pode virar uma
    /// diferenca falsa entre aparelhos.
    #[test]
    fn rendering_is_deterministic_regardless_of_order() {
        let um = parse_trusted_hosts("b.example ssh-rsa BBBB\na.example ssh-ed25519 AAAA\n");
        let dois = parse_trusted_hosts("a.example ssh-ed25519 AAAA\nb.example ssh-rsa BBBB\n");
        assert_eq!(render_trusted_hosts(&um), render_trusted_hosts(&dois));
    }

    /// Ida e volta pelo arquivo preserva porta e marcador.
    #[test]
    fn a_round_trip_keeps_port_and_marker() {
        let original = "@cert-authority [srv.example]:2222 ssh-rsa BBBB\n";
        let hosts = parse_trusted_hosts(original);
        assert_eq!(render_trusted_hosts(&hosts), original);
    }
}
