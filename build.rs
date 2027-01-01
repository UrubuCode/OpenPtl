//! Compiles the Slint interface and bundles the translation catalogues.
//!
//! The catalogues live in `lang/<tag>.json` as a flat map from the English
//! sentence to its translation. Slint's bundler reads gettext `.po` files, so
//! this script converts each catalogue into one under `OUT_DIR` rather than
//! keeping `.po` files in the tree: a `.po` is a compiled artefact of the
//! JSON, and two copies of the same text drift apart.
//!
//! Bundling happens at build time on purpose. The approval dialogs are the
//! security boundary, and a catalogue read from disk would let any process of
//! the same user reword "allow the AI to delete these connections".

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The key carrying the plural rule of a catalogue, rather than a sentence.
const PLURAL_KEY: &str = "@plural";

/// The gettext plural rule used when a catalogue declares none: one form for
/// exactly one, another for everything else, which is what English does.
const DEFAULT_PLURAL: &str = "nplurals=2; plural=(n != 1);";

fn main() {
    println!("cargo:rerun-if-changed=lang");

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let bundle = out.join("translations");
    let _ = fs::remove_dir_all(&bundle);

    for (tag, catalogue) in catalogues() {
        let directory = bundle.join(&tag).join("LC_MESSAGES");
        fs::create_dir_all(&directory).expect("create the bundle directory");
        fs::write(directory.join("openptl.po"), portable_object(&catalogue))
            .expect("write the portable object");
    }

    let config = slint_build::CompilerConfiguration::new()
        .with_bundled_translations(&bundle)
        // Without this the component name becomes an implicit context, so the
        // same English sentence in two components would need two entries.
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);

    // One window per FORM, and only one is compiled. The state layer and the
    // flows in `src/ui` are the same for both; what changes is only how the
    // screen is composed. A phone is the phone form always; a computer is it
    // too when `OPENPTL_FORM=phone`, which is how the phone's screens are
    // looked at without a phone.
    println!("cargo:rerun-if-env-changed=OPENPTL_FORM");
    println!("cargo:rustc-check-cfg=cfg(phone)");
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let android = target == "android";
    let phone = android
        || target == "ios"
        || std::env::var("OPENPTL_FORM").as_deref() == Ok("phone");
    if phone {
        println!("cargo:rustc-cfg=phone");
    }
    if android {
        // Android 15 and up run on devices with 16 KiB memory pages, and a
        // shared library linked with the old 4 KiB maximum does not load
        // there: the process dies before `android_main`, so the app opens and
        // closes with no window and no message. The NDK only made this the
        // default in r28 and the CI runner carries r27.
        //
        // It goes HERE and not in `.cargo/config.toml`, where it was ignored:
        // `cargo-apk2` sets `RUSTFLAGS` itself and the environment variable
        // wins over `target.*.rustflags`. A build script's link argument is
        // applied by cargo and nothing overrides it.
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }

    let window = if phone {
        "ui/mobile.slint"
    } else {
        "ui/main.slint"
    };
    println!("cargo:rerun-if-changed={window}");
    slint_build::compile_with_config(window, config).expect("compile the Slint interface");
}

/// Every `lang/<tag>.json`, parsed and sorted by tag.
fn catalogues() -> BTreeMap<String, BTreeMap<String, serde_json::Value>> {
    let mut found = BTreeMap::new();
    let Ok(entries) = fs::read_dir(Path::new("lang")) else {
        return found;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let Some(tag) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let raw = fs::read_to_string(&path).expect("read the catalogue");
        let parsed: BTreeMap<String, serde_json::Value> = serde_json::from_str(&raw)
            .unwrap_or_else(|error| panic!("{} is not a catalogue: {error}", path.display()));
        found.insert(tag.to_owned(), parsed);
    }

    found
}

/// Renders a catalogue as a gettext portable object.
///
/// A string value is a plain entry; an array is the plural forms, in the
/// order the rule in the header numbers them.
fn portable_object(catalogue: &BTreeMap<String, serde_json::Value>) -> String {
    let rule = catalogue
        .get(PLURAL_KEY)
        .and_then(serde_json::Value::as_str)
        .unwrap_or(DEFAULT_PLURAL);

    let mut text = String::from("msgid \"\"\nmsgstr \"\"\n");
    text.push_str(&format!("\"Plural-Forms: {rule}\\n\"\n\n"));

    for (english, translation) in catalogue {
        if english == PLURAL_KEY {
            continue;
        }

        // An explicit context travels in the key as `context\u{4}sentence`,
        // which is how gettext itself packs one into a single lookup.
        let (context, source) = match english.split_once('\u{4}') {
            Some((context, source)) => (Some(context), source),
            None => (None, english.as_str()),
        };
        if let Some(context) = context {
            text.push_str(&format!("msgctxt {}\n", quote(context)));
        }

        match translation {
            serde_json::Value::String(value) => {
                text.push_str(&format!("msgid {}\n", quote(source)));
                text.push_str(&format!("msgstr {}\n\n", quote(value)));
            }
            serde_json::Value::Array(forms) => {
                // A plural key carries BOTH English forms, written the way
                // Slint writes one: `@tr("{n} file" | "{n} files" % count)`.
                // gettext looks a plural up by the pair, so a `msgid_plural`
                // that merely repeated the singular would never match.
                let (singular, plural) = source
                    .split_once(" | ")
                    .unwrap_or_else(|| panic!("{source}: a plural key is `singular | plural`"));
                text.push_str(&format!("msgid {}\n", quote(singular)));
                text.push_str(&format!("msgid_plural {}\n", quote(plural)));
                for (index, form) in forms.iter().enumerate() {
                    let value = form.as_str().unwrap_or_default();
                    text.push_str(&format!("msgstr[{index}] {}\n", quote(value)));
                }
                text.push('\n');
            }
            _ => panic!("{english}: a catalogue entry is a string or a list of plural forms"),
        }
    }

    text
}

/// Quotes a string the way a portable object expects it.
fn quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}
