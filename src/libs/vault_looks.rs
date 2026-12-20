//! Image, colour and icon of each vault, so the card is recognized at a glance.
//!
//! It lives outside the vault, next to the index and in the clear, because the
//! opening screen draws the card before the password. It stays on this device only.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use image::imageops::FilterType;
use image::{ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::libs::group_style::{clean_colour, clean_icon};

const FILE_NAME: &str = "vault_looks.json";
const IMAGES_DIR: &str = "looks";
const SIDE: u32 = 128;
const MAX_SOURCE_SIDE: u32 = 8192;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultLook {
    pub colour: String,
    pub icon: String,
    /// File name in `looks/`. It changes on every swap: Slint keeps the image of
    /// an already-read path in memory.
    pub image: Option<String>,
}

pub enum ImageChange {
    Keep,
    Remove,
    Set(RgbaImage),
}

/// Reads any PNG or JPEG and returns the badge: central square, shrunk and
/// cropped into a circle.
pub fn badge(source: &Path) -> Result<RgbaImage> {
    let mut reader = ImageReader::open(source)
        .context("Could not open the image")?
        .with_guessed_format()
        .context("Could not read the image")?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    reader.limits(limits);
    let full = reader.decode().context("The image must be PNG or JPEG")?;

    let mut out = full
        .resize_to_fill(SIDE, SIDE, FilterType::Lanczos3)
        .to_rgba8();
    let centre = SIDE as f32 / 2.0;
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let dx = x as f32 + 0.5 - centre;
        let dy = y as f32 + 0.5 - centre;
        // One transition pixel, so the edge does not look jagged.
        let cover = (centre - dx.hypot(dy)).clamp(0.0, 1.0);
        pixel.0[3] = (f32::from(pixel.0[3]) * cover) as u8;
    }
    Ok(out)
}

pub fn load(root: &Path) -> BTreeMap<String, VaultLook> {
    // Appearance is no reason to block opening: a bad file becomes the default.
    fs::read(root.join(FILE_NAME))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The path of the image, only if the stored name is a plain file name.
pub fn image_path(root: &Path, look: &VaultLook) -> Option<PathBuf> {
    let name = look.image.as_deref()?;
    (Path::new(name).file_name()?.to_str()? == name).then(|| root.join(IMAGES_DIR).join(name))
}

pub fn save(root: &Path, id: &str, colour: &str, icon: &str, change: ImageChange) -> Result<()> {
    let mut looks = load(root);
    let previous = looks.get(id).cloned().unwrap_or_default();
    let image = match change {
        ImageChange::Keep => previous.image.clone(),
        ImageChange::Remove => None,
        ImageChange::Set(pixels) => {
            let name = format!("{}.png", uuid::Uuid::new_v4().simple());
            fs::create_dir_all(root.join(IMAGES_DIR)).context("Failed to create the folder")?;
            pixels
                .save(root.join(IMAGES_DIR).join(&name))
                .context("Failed to save the image")?;
            Some(name)
        }
    };
    if image != previous.image {
        discard_image(root, &previous);
    }
    let look = VaultLook {
        colour: clean_colour(colour),
        icon: clean_icon(icon),
        image,
    };
    looks.insert(id.to_string(), look);
    write(root, &looks)
}

/// Forgets the appearance of a deleted vault.
pub fn remove(root: &Path, id: &str) -> Result<()> {
    let mut looks = load(root);
    let Some(look) = looks.remove(id) else {
        return Ok(());
    };
    discard_image(root, &look);
    write(root, &looks)
}

fn discard_image(root: &Path, look: &VaultLook) {
    if let Some(path) = image_path(root, look) {
        let _ = fs::remove_file(path);
    }
}

fn write(root: &Path, looks: &BTreeMap<String, VaultLook>) -> Result<()> {
    let bytes = serde_json::to_vec(looks).map_err(|error| anyhow!(error))?;
    fs::write(root.join(FILE_NAME), bytes).context("Failed to save the vault appearance")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(dir: &Path) -> PathBuf {
        let path = dir.join("larga.png");
        RgbaImage::from_pixel(300, 100, image::Rgba([200, 10, 10, 255]))
            .save(&path)
            .expect("test image");
        path
    }

    #[test]
    fn the_badge_is_a_small_circle() {
        let dir = tempfile::tempdir().expect("dir");
        let out = badge(&source(dir.path())).expect("badge");

        assert_eq!(out.dimensions(), (SIDE, SIDE));
        assert_eq!(out.get_pixel(0, 0).0[3], 0, "o canto fica transparente");
        assert_eq!(out.get_pixel(SIDE / 2, SIDE / 2).0, [200, 10, 10, 255]);
    }

    #[test]
    fn a_file_that_is_not_an_image_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("nota.png");
        fs::write(&path, b"texto").expect("file");

        assert!(badge(&path).is_err());
    }

    #[test]
    fn replacing_and_removing_leave_no_image_behind() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let pixels = badge(&source(root)).expect("badge");

        save(root, "a", "azul", "chip", ImageChange::Set(pixels.clone())).expect("save");
        let first = image_path(root, &load(root)["a"]).expect("image");
        save(root, "a", "azul", "chip", ImageChange::Keep).expect("keep");
        assert!(first.exists());

        save(root, "a", "verde", "chip", ImageChange::Set(pixels)).expect("swap");
        let second = image_path(root, &load(root)["a"]).expect("image");
        assert!(!first.exists());
        assert!(second.exists());

        remove(root, "a").expect("delete");
        assert!(!second.exists());
        assert!(load(root).is_empty());
    }

    #[test]
    fn a_stored_name_cannot_leave_the_folder() {
        let look = VaultLook {
            image: Some("../../segredo".into()),
            ..VaultLook::default()
        };

        assert!(image_path(Path::new("raiz"), &look).is_none());
    }
}
