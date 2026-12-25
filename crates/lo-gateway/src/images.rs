//! The game's images kept by the server (`game_images.py`): a server without a game client gets them from a player's client, as a zip of
//! its plugin's dump, into `<save folder>/game_images`.

use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const INDEX: &str = "dizin.json";
const MAX_FILES: usize = 400;
/// Unpacked: a dump is about 110 MB.
const MAX_TOTAL: u64 = 600 * 1024 * 1024;
pub const MAX_UPLOAD: u64 = 400 * 1024 * 1024;
const ODD: &str = "The zip does not look like the game images.";

pub enum Problem {
    /// The zip is refused; the message is for the player.
    Zip(&'static str),
    Disk(std::io::Error),
}

impl From<std::io::Error> for Problem {
    fn from(e: std::io::Error) -> Problem {
        Problem::Disk(e)
    }
}

pub fn folder(save: &Path) -> PathBuf {
    save.join("game_images")
}

/// Are the images there (the index is written last)?
pub fn ready(save: &Path) -> bool {
    folder(save).join(INDEX).is_file()
}

fn named(base: &str) -> bool {
    let stem = base
        .strip_suffix(".png")
        .or_else(|| base.strip_suffix(".json"));
    stem.is_some_and(|s| {
        (1..=120).contains(&s.chars().count())
            && s.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
    })
}

/// One file of the zip, never more than it announced.
fn entry(z: &mut zip::ZipArchive<std::fs::File>, i: usize) -> Result<Vec<u8>, Problem> {
    let f = z.by_index(i).map_err(|_| Problem::Zip(ODD))?;
    let size = f.size();
    let mut out = Vec::new();
    f.take(size + 1)
        .read_to_end(&mut out)
        .map_err(|_| Problem::Zip(ODD))?;
    if out.len() as u64 != size {
        return Err(Problem::Zip(ODD));
    }
    Ok(out)
}

/// Installs a zip of the plugin's image folder in place of what was there -> the number of files.
pub fn install(zip_path: &Path, save: &Path) -> Result<usize, Problem> {
    let file = std::fs::File::open(zip_path)?;
    let mut z = zip::ZipArchive::new(file).map_err(|_| Problem::Zip("Not a zip file."))?;
    let mut names = BTreeMap::new();
    let (mut files, mut total) = (0usize, 0u64);
    for i in 0..z.len() {
        let f = z.by_index_raw(i).map_err(|_| Problem::Zip(ODD))?;
        if f.is_dir() {
            continue;
        }
        files += 1;
        total = total.saturating_add(f.size());
        let full = f.name().replace('\\', "/");
        let parts: Vec<&str> = full.split('/').collect();
        let base = parts[parts.len() - 1];
        if files > MAX_FILES
            || total > MAX_TOTAL
            || parts.len() > 2
            || parts.contains(&"..")
            || full.starts_with('/')
            || !named(base)
        {
            return Err(Problem::Zip(ODD));
        }
        names.insert(base.to_string(), i);
    }
    if names.is_empty() {
        return Err(Problem::Zip(ODD));
    }
    let Some(index) = names.remove(INDEX) else {
        return Err(Problem::Zip(
            "The zip has no dizin.json: zip the BepInEx/openorbit/images folder of a game client.",
        ));
    };
    let index = entry(&mut z, index)?;
    let d: Value = serde_json::from_slice(&index).map_err(|_| Problem::Zip(ODD))?;
    if d.get("pages").is_none() {
        return Err(Problem::Zip(ODD));
    }
    let dest = folder(save);
    let tmp = save.join(format!(".game_images_{}", crate::accounts::random_key(6)));
    std::fs::create_dir_all(&tmp)?;
    let count = names.len() + 1;
    let mut place = || -> Result<(), Problem> {
        for (base, i) in &names {
            let data = entry(&mut z, *i)?;
            std::fs::write(tmp.join(base), data)?;
        }
        // last, like the plugin: a half copy never counts
        std::fs::write(tmp.join(INDEX), &index)?;
        let old = save.join("game_images.old");
        let _ = std::fs::remove_dir_all(&old);
        if dest.is_dir() {
            std::fs::rename(&dest, &old)?;
        }
        std::fs::rename(&tmp, &dest)?;
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    };
    let out = place();
    if out.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    out.map(|()| count)
}
