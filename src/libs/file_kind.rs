//! A que família um arquivo remoto pertence, pelo nome.
//!
//! Serve para a cor na listagem. Fica em Rust, e não na interface, porque é
//! uma tabela com casos de borda — nome inteiro, extensão dupla, arquivo
//! oculto sem extensão — e tabela com caso de borda merece teste.
//!
//! A interface recebe só o nome da família e escolhe a cor na paleta: a
//! decisão de qual azul é dela, não daqui.

/// A família de um arquivo, como a interface a conhece.
///
/// `&'static str` e não enum porque atravessa para o Slint como texto, e um
/// enum a mais nos dois lados só serviria para manter dois lados em sincronia.
pub fn classify(name: &str) -> &'static str {
    let lower = name.to_lowercase();

    // Nome inteiro primeiro: `Dockerfile` e `.env.production` não têm
    // extensão útil, e `id_rsa` tem o nome como única pista de que é chave.
    if let Some(kind) = by_whole_name(&lower) {
        return kind;
    }

    by_extension(extension(&lower))
}

/// A extensão, em minúscula, sem o ponto.
///
/// Um arquivo oculto sem extensão (`.bashrc`) não tem extensão: o ponto
/// inicial é parte do nome. Tratar `bashrc` como extensão faria `.bashrc` e
/// `tudo.bashrc` caírem no mesmo lugar por acidente.
fn extension(lower: &str) -> &str {
    match lower.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => "",
    }
}

fn by_whole_name(lower: &str) -> Option<&'static str> {
    // Credenciais: o nome inteiro é a pista, e errar aqui é esconder um
    // segredo no meio de arquivos comuns.
    const SECRETS: [&str; 8] = [
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "id_ed25519",
        "known_hosts",
        "authorized_keys",
        ".htpasswd",
        ".netrc",
    ];
    if SECRETS.contains(&lower) || lower == ".env" || lower.starts_with(".env.") {
        return Some("secret");
    }

    const CONFIGS: [&str; 12] = [
        "dockerfile",
        "makefile",
        "vagrantfile",
        "procfile",
        "docker-compose.yml",
        "nginx.conf",
        ".gitignore",
        ".gitconfig",
        ".dockerignore",
        ".editorconfig",
        ".bashrc",
        ".profile",
    ];
    if CONFIGS.contains(&lower) {
        return Some("config");
    }

    if lower == "license" || lower == "readme" || lower == "changelog" {
        return Some("doc");
    }

    None
}

fn by_extension(ext: &str) -> &'static str {
    match ext {
        "env" | "pem" | "key" | "crt" | "cer" | "p12" | "pfx" | "asc" | "gpg" | "kdbx"
        | "keystore" | "jks" => "secret",

        "conf" | "cfg" | "ini" | "toml" | "yaml" | "yml" | "properties" | "service" | "socket"
        | "timer" | "rules" | "desktop" => "config",

        "json" | "jsonc" | "ndjson" | "xml" | "csv" | "tsv" | "sql" | "db" | "sqlite"
        | "sqlite3" | "parquet" | "yml.dist" => "data",

        "js" | "mjs" | "cjs" | "jsx" => "js",
        "ts" | "tsx" | "mts" | "cts" => "ts",
        "rs" => "rust",

        "html" | "htm" | "css" | "scss" | "sass" | "less" | "vue" | "svelte" | "astro" => "web",

        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" | "py" | "rb" | "pl" | "lua"
        | "php" | "r" => "script",

        "go" | "c" | "h" | "cpp" | "hpp" | "cc" | "java" | "kt" | "cs" | "swift" | "zig"
        | "scala" | "ex" | "exs" | "dart" => "code",

        "md" | "markdown" | "rst" | "txt" | "adoc" | "tex" | "pdf" | "doc" | "docx" | "odt" => {
            "doc"
        }

        "log" | "out" | "err" => "log",

        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp" | "tiff" | "avif" => {
            "image"
        }

        "mp4" | "mkv" | "mov" | "webm" | "avi" | "mp3" | "wav" | "flac" | "ogg" | "m4a" => "media",

        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "deb" | "rpm"
        | "iso" | "jar" => "archive",

        "exe" | "dll" | "so" | "dylib" | "bin" | "o" | "a" | "msi" | "appimage" | "wasm" => {
            "binary"
        }

        _ => "plain",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_stand_out_from_ordinary_files() {
        assert_eq!(classify(".env"), "secret");
        assert_eq!(classify(".env.production"), "secret");
        assert_eq!(classify("id_ed25519"), "secret");
        assert_eq!(classify("servidor.pem"), "secret");
        assert_eq!(classify("known_hosts"), "secret");
    }

    /// Nomes sem extensao que ainda assim sao configuracao.
    #[test]
    fn a_whole_name_can_decide_the_family() {
        assert_eq!(classify("Dockerfile"), "config");
        assert_eq!(classify("makefile"), "config");
        assert_eq!(classify("nginx.conf"), "config");
        assert_eq!(classify(".bashrc"), "config");
        assert_eq!(classify("LICENSE"), "doc");
    }

    /// Um oculto sem extensao nao pode herdar a familia pelo proprio nome.
    #[test]
    fn a_leading_dot_is_part_of_the_name_and_not_an_extension() {
        assert_eq!(extension(".bashrc"), "");
        assert_eq!(extension("tudo.bashrc"), "bashrc");
        assert_eq!(extension("sem-ponto"), "");
        assert_eq!(extension("a.b.c"), "c");
    }

    #[test]
    fn the_common_families_each_get_their_own() {
        assert_eq!(classify("app.js"), "js");
        assert_eq!(classify("App.tsx"), "ts");
        assert_eq!(classify("main.rs"), "rust");
        assert_eq!(classify("pacote.json"), "data");
        assert_eq!(classify("config.ini"), "config");
        assert_eq!(classify("deploy.sh"), "script");
        assert_eq!(classify("foto.PNG"), "image");
        assert_eq!(classify("backup.tar.gz"), "archive");
        assert_eq!(classify("acesso.log"), "log");
        assert_eq!(classify("qualquer.coisa"), "plain");
        assert_eq!(classify("sem_extensao"), "plain");
    }
}
