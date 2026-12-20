//! The GitHub storage against a local server that imitates the API.
//!
//! The server keeps files in memory and answers in the documented format
//! of the endpoints used: installations, trees, blobs and contents.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::github::{build_client, GitHubStore};
use super::github_model::{decode_blob, retry_for, select_repository, Blob, RepositoryInfo, Retry};
use super::store::{RemoteFile, RemoteStore};

const VAULT: &str = "0198f3a0-0000-7000-8000-000000000001";
const TOKEN: &str = "ghu_token-de-teste";

#[derive(Default)]
struct Fake {
    /// `vault/file` → content.
    files: BTreeMap<String, Vec<u8>>,
    repositories: Vec<Value>,
    /// Forced responses, consumed before the normal routing.
    forced: Vec<(u16, String, Value)>,
    /// `METHOD path` of each request received.
    seen: Vec<String>,
    authorizations: Vec<String>,
    /// The repository created by the app does NOT enter the installation.
    created_not_granted: bool,
}

type Shared = Arc<Mutex<Fake>>;

fn repository(name: &str, private: bool) -> Value {
    json!({
        "id": 1, "name": name, "full_name": format!("dona/{name}"),
        "private": private, "default_branch": "main",
        "owner": { "login": "dona", "id": 7 }
    })
}

fn sha_of(content: &[u8]) -> String {
    Sha256::digest(content)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn respond(fake: &mut Fake, method: &str, path: &str, body: &[u8]) -> (u16, String, Value) {
    if !fake.forced.is_empty() {
        return fake.forced.remove(0);
    }
    let plain = path.split('?').next().unwrap_or_default();
    let ok = |value: Value| (200, String::new(), value);
    let missing = || (404, String::new(), json!({ "message": "Not Found" }));

    if method == "POST" && plain == "/user/repos" {
        let request: Value = serde_json::from_slice(body).unwrap_or_default();
        let name = request["name"].as_str().unwrap_or_default();
        if fake.repositories.iter().any(|repo| repo["name"] == name) {
            return (
                422,
                String::new(),
                json!({ "message": "name already exists" }),
            );
        }
        let created = repository(name, request["private"].as_bool().unwrap_or(false));
        if !fake.created_not_granted {
            fake.repositories.push(created.clone());
        }
        return (201, String::new(), created);
    }
    if plain == "/user/installations" {
        return ok(json!({ "total_count": 1, "installations": [{ "id": 42 }] }));
    }
    if plain == "/user/installations/42/repositories" {
        return ok(json!({
            "total_count": fake.repositories.len(),
            "repositories": fake.repositories
        }));
    }
    let Some(rest) = plain.strip_prefix("/repos/dona/openptl-vault/") else {
        return missing();
    };

    if rest == "git/trees/main" {
        if fake.files.is_empty() {
            return (
                409,
                String::new(),
                json!({ "message": "Git Repository is empty." }),
            );
        }
        let mut vaults: Vec<&str> = fake
            .files
            .keys()
            .filter_map(|key| key.split('/').next())
            .collect();
        vaults.dedup();
        let tree: Vec<Value> = vaults
            .iter()
            .map(|vault| json!({ "path": vault, "type": "tree", "sha": format!("tree-{vault}") }))
            .chain([json!({ "path": "README.md", "type": "blob", "sha": "leiame" })])
            .collect();
        return ok(json!({ "sha": "raiz", "tree": tree, "truncated": false }));
    }
    if let Some(vault) = rest.strip_prefix("git/trees/tree-") {
        let prefix = format!("{vault}/");
        let tree: Vec<Value> = fake
            .files
            .iter()
            .filter_map(|(key, content)| Some((key.strip_prefix(&prefix)?, content)))
            .map(|(name, content)| json!({ "path": name, "type": "blob", "sha": sha_of(content) }))
            .collect();
        return ok(json!({ "sha": format!("tree-{vault}"), "tree": tree, "truncated": false }));
    }
    if let Some(sha) = rest.strip_prefix("git/blobs/") {
        let Some(content) = fake.files.values().find(|content| sha_of(content) == sha) else {
            return missing();
        };
        // Like GitHub: base64 broken into lines.
        let encoded = STANDARD.encode(content);
        let wrapped: Vec<&str> = encoded
            .as_bytes()
            .chunks(60)
            .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
            .collect();
        return ok(json!({ "sha": sha, "encoding": "base64", "content": wrapped.join("\n") }));
    }
    let Some(file) = rest.strip_prefix("contents/") else {
        return missing();
    };
    let request: Value = serde_json::from_slice(body).unwrap_or_default();
    match method {
        "PUT" if fake.files.contains_key(file) => (
            422,
            String::new(),
            json!({ "message": "Invalid request.\n\n\"sha\" wasn't supplied." }),
        ),
        "PUT" => {
            let content = STANDARD
                .decode(request["content"].as_str().unwrap_or_default())
                .unwrap_or_default();
            let sha = sha_of(&content);
            fake.files.insert(file.to_string(), content);
            (
                201,
                String::new(),
                json!({ "content": { "name": file, "path": file, "sha": sha }, "commit": {} }),
            )
        }
        "DELETE" => match fake.files.get(file) {
            Some(content) if Some(sha_of(content).as_str()) == request["sha"].as_str() => {
                fake.files.remove(file);
                ok(json!({ "content": null, "commit": {} }))
            }
            Some(_) => (409, String::new(), json!({ "message": "does not match" })),
            None => missing(),
        },
        _ => missing(),
    }
}

async fn serve(listener: TcpListener, shared: Shared) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head_end, length) = loop {
                let Ok(read) = stream.read(&mut chunk).await else {
                    return;
                };
                if read == 0 {
                    return;
                }
                raw.extend_from_slice(&chunk[..read]);
                if let Some(at) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..at]).to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    break (at + 4, length);
                }
            };
            while raw.len() < head_end + length {
                let Ok(read) = stream.read(&mut chunk).await else {
                    return;
                };
                if read == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..read]);
            }

            let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
            let mut first = head.lines().next().unwrap_or_default().split_whitespace();
            let method = first.next().unwrap_or_default().to_string();
            let path = first.next().unwrap_or_default().to_string();
            let authorization = head
                .lines()
                .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
                .unwrap_or_default()
                .to_string();

            let (status, extra, body) = {
                let mut fake = shared.lock().expect("test server");
                fake.seen.push(format!("{method} {path}"));
                fake.authorizations.push(authorization);
                respond(&mut fake, &method, &path, &raw[head_end..])
            };
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
        });
    }
}

async fn start(repositories: Vec<Value>) -> (Shared, String) {
    let shared: Shared = Arc::new(Mutex::new(Fake {
        repositories,
        ..Fake::default()
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("port");
    let address = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(serve(listener, Arc::clone(&shared)));
    (shared, address)
}

async fn connect(address: &str) -> anyhow::Result<GitHubStore> {
    GitHubStore::connect_to(build_client(TOKEN, Some(address))?, None).await
}

async fn connected() -> (Shared, GitHubStore) {
    let (shared, address) = start(vec![repository("openptl-vault", true)]).await;
    let store = connect(&address).await.expect("connection");
    (shared, store)
}

fn info(name: &str, private: bool) -> RepositoryInfo {
    serde_json::from_value(repository(name, private)).expect("repository")
}

#[tokio::test]
async fn files_round_trip_through_the_api() {
    let (shared, store) = connected().await;
    assert_eq!(store.repository(), "dona/openptl-vault");

    // A freshly created repository, still with no commit.
    assert!(store.list_vaults().await.expect("vaults").is_empty());
    assert_eq!(
        store
            .ensure_vault_folder(VAULT, false)
            .await
            .expect("folder"),
        None
    );

    let folder = store
        .ensure_vault_folder(VAULT, true)
        .await
        .expect("folder")
        .expect("created");
    let content: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
    let created = store
        .create(&folder, "lote.bin", content.clone())
        .await
        .expect("upload");
    store
        .create(&folder, "notas.txt", b"fora do layout".to_vec())
        .await
        .expect("upload");

    let listed = store.list(&folder).await.expect("listing");
    assert_eq!(listed, vec![created.clone()], "only the .bin files enter");
    assert_eq!(store.download(&created).await.expect("download"), content);
    assert_eq!(
        store.list_vaults().await.expect("vaults"),
        vec![VAULT.to_string()]
    );

    store.delete(&folder, &created).await.expect("removal");
    store
        .delete(&folder, &created)
        .await
        .expect("deleting what is already gone is not an error");
    assert!(store.list(&folder).await.expect("listing").is_empty());

    let fake = shared.lock().expect("server");
    assert!(fake
        .authorizations
        .iter()
        .all(|line| line.ends_with(&format!("Bearer {TOKEN}"))));
}

#[tokio::test]
async fn a_file_that_already_arrived_is_adopted_instead_of_failing() {
    let (shared, store) = connected().await;
    let earlier = b"envio cuja resposta se perdeu".to_vec();
    shared
        .lock()
        .expect("server")
        .files
        .insert(format!("{VAULT}/lote.bin"), earlier.clone());

    let adopted = store
        .create(VAULT, "lote.bin", b"nova tentativa".to_vec())
        .await
        .expect("the batch is already there");

    assert_eq!(adopted.id, sha_of(&earlier));
    assert_eq!(store.download(&adopted).await.expect("download"), earlier);
}

#[tokio::test]
async fn a_lost_write_race_is_retried() {
    let (shared, store) = connected().await;
    shared.lock().expect("server").forced.push((
        409,
        String::new(),
        json!({ "message": "is at 1 but expected 2" }),
    ));

    store
        .create(VAULT, "lote.bin", b"conteudo".to_vec())
        .await
        .expect("the second attempt goes through");

    let fake = shared.lock().expect("server");
    let writes = fake
        .seen
        .iter()
        .filter(|line| line.starts_with("PUT"))
        .count();
    assert_eq!(writes, 2);
}

#[tokio::test]
async fn a_short_rate_limit_is_waited_out() {
    let (shared, store) = connected().await;
    shared.lock().expect("server").forced.push((
        429,
        "retry-after: 1\r\n".to_string(),
        json!({ "message": "API rate limit exceeded" }),
    ));

    assert!(store.list_vaults().await.expect("vaults").is_empty());
}

#[tokio::test]
async fn a_long_rate_limit_fails_with_the_reason() {
    let (shared, store) = connected().await;
    shared.lock().expect("server").forced.push((
        403,
        "retry-after: 3600\r\n".to_string(),
        json!({ "message": "You have exceeded a secondary rate limit" }),
    ));

    let error = store.list(VAULT).await.expect_err("limite");
    assert!(error.to_string().contains("request limit"));
}

#[tokio::test]
async fn a_missing_grant_points_to_the_installation_and_hides_the_token() {
    let (_shared, store) = connected().await;
    let ghost = RemoteFile {
        id: "inexistente".to_string(),
        name: "lote.bin".to_string(),
    };

    let message = store.download(&ghost).await.expect_err("404").to_string();

    assert!(message.contains("installation"), "{message}");
    assert!(!message.contains(TOKEN));
}

#[tokio::test]
async fn a_chosen_repository_that_lost_access_is_not_recreated() {
    // The vault already chose a repository: losing access to it is an
    // installation problem, and creating another would split the vault in two places.
    let (shared, address) = start(Vec::new()).await;
    let client = build_client(TOKEN, Some(&address)).expect("client");
    let message = match GitHubStore::connect_to(client, Some("dona/openptl-vault")).await {
        Ok(_) => panic!("there is no granted repository"),
        Err(error) => error.to_string(),
    };
    assert!(message.contains("Install it"), "{message}");
    let fake = shared.lock().expect("fake");
    assert!(!fake.seen.iter().any(|seen| seen == "POST /user/repos"));
}

#[test]
fn a_public_repository_is_refused() {
    let error = select_repository(vec![info("openptl-vault", false)], None).expect_err("publico");
    assert!(error.to_string().contains("public"));
}

#[test]
fn several_granted_repositories_need_a_choice() {
    let granted = vec![info("codigo", true), info("outro", true)];
    assert!(select_repository(granted.clone(), None).is_err());

    let chosen = select_repository(granted.clone(), Some("Dona/Outro")).expect("preferred");
    assert_eq!(chosen.full_name(), "dona/outro");
    assert!(select_repository(granted, Some("dona/ausente")).is_err());

    let suggested = vec![info("codigo", true), info("openptl-vault", true)];
    let chosen = select_repository(suggested, None).expect("suggested name");
    assert_eq!(chosen.name, "openptl-vault");
    assert_eq!(chosen.branch, "main");
}

#[test]
fn a_blob_is_decoded_across_line_breaks() {
    let blob = Blob {
        content: "AAEC\nAwQF\n".to_string(),
        encoding: "base64".to_string(),
    };
    assert_eq!(decode_blob(&blob).expect("blob"), vec![0, 1, 2, 3, 4, 5]);

    let odd = Blob {
        content: "abc".to_string(),
        encoding: "utf-8".to_string(),
    };
    assert!(decode_blob(&odd).is_err());
}

#[test]
fn only_rate_limits_and_races_are_retried() {
    let mut limited = http::HeaderMap::new();
    limited.insert("x-ratelimit-remaining", "0".parse().expect("header"));
    limited.insert("x-ratelimit-reset", "1030".parse().expect("header"));

    assert_eq!(retry_for(404, None, "Not Found", 1000, 1), Retry::No);
    assert_eq!(
        retry_for(403, None, "Resource not accessible by integration", 1000, 1),
        Retry::No,
        "a permission 403 does not improve by waiting"
    );
    assert_eq!(
        retry_for(403, Some(&limited), "", 1000, 1),
        Retry::RateLimited(std::time::Duration::from_secs(31))
    );
    assert_eq!(
        retry_for(429, None, "", 1000, 1),
        Retry::RateLimited(std::time::Duration::from_secs(30))
    );
    assert!(matches!(retry_for(409, None, "", 1000, 1), Retry::Soon(_)));
    assert!(matches!(retry_for(503, None, "", 1000, 1), Retry::Soon(_)));
}

#[tokio::test]
async fn with_nothing_granted_the_vault_repository_is_created_private() {
    let (shared, address) = start(Vec::new()).await;
    let store = connect(&address)
        .await
        .expect("connection creating the repository");
    assert_eq!(store.repository(), "dona/openptl-vault");

    let fake = shared.lock().expect("fake");
    assert!(fake.seen.iter().any(|seen| seen == "POST /user/repos"));
    assert_eq!(fake.repositories[0]["private"], true);
}

#[tokio::test]
async fn a_created_repository_outside_the_installation_asks_to_add_it() {
    let (shared, address) = start(Vec::new()).await;
    shared.lock().expect("fake").created_not_granted = true;
    let Err(error) = connect(&address).await else {
        panic!("connected without access to the created repository");
    };
    assert!(error.to_string().contains("installation"), "{error}");
}

#[tokio::test]
async fn with_other_repositories_granted_the_vault_repository_is_still_created() {
    let (shared, address) =
        start(vec![repository("codigo", true), repository("site", false)]).await;
    let store = connect(&address)
        .await
        .expect("creates alongside the others");
    assert_eq!(store.repository(), "dona/openptl-vault");
    let fake = shared.lock().expect("fake");
    assert!(fake.seen.iter().any(|seen| seen == "POST /user/repos"));
}
