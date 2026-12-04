//! Binary data in native configuration backups, separate from preferences.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest as _, Sha256};

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(super) type Favicons = BTreeMap<String, String>;
pub(super) type DecodedFavicons = BTreeMap<String, Vec<u8>>;

pub(super) fn load_containers(path: &Path) -> Result<crate::containers::Containers, String> {
    let file = path.with_file_name("containers.toml");
    let text =
        fs::read_to_string(&file).map_err(|error| format!("Read {}: {error}", file.display()))?;
    crate::containers::Containers::parse(&text)
}

pub(super) fn read_favicons(session: &Path) -> Result<Favicons, String> {
    let cache = session.with_file_name("session-icons");
    if !check_cache_directory(&cache)? {
        return Ok(BTreeMap::new());
    }
    let entries =
        fs::read_dir(&cache).map_err(|error| format!("Read {}: {error}", cache.display()))?;
    let mut icons = BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("Read {}: {error}", cache.display()))?;
        if let Some((key, icon)) = read_cached_icon(&entry, session)? {
            icons.insert(key, icon);
        }
    }
    Ok(icons)
}

fn check_cache_directory(cache: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(cache) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Ok(_) => Err(format!("{} is not a real directory.", cache.display())),
        Err(error) => Err(format!("Read {}: {error}", cache.display())),
    }
}

fn read_cached_icon(
    entry: &fs::DirEntry,
    session: &Path,
) -> Result<Option<(String, String)>, String> {
    let file = entry.file_name();
    let Some(key) = file.to_str().and_then(|file| file.strip_suffix(".png")) else {
        return Ok(None);
    };
    let Some(path) = crate::session::favicon_path(session, key) else {
        return Ok(None);
    };
    let file_type = entry
        .file_type()
        .map_err(|error| format!("Read {}: {error}", path.display()))?;
    if !file_type.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|error| format!("Read {}: {error}", path.display()))?;
    validate_icon(key, &bytes)?;
    Ok(Some((key.to_owned(), STANDARD.encode(bytes))))
}

pub(super) fn decode_favicons(icons: Favicons) -> Result<DecodedFavicons, String> {
    icons
        .into_iter()
        .map(|(key, encoded)| {
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|error| format!("Read favicon bytes: {error}"))?;
            validate_icon(&key, &bytes)?;
            Ok((key, bytes))
        })
        .collect()
}

fn validate_icon(key: &str, png: &[u8]) -> Result<(), String> {
    if !png.starts_with(PNG_SIGNATURE) || key != format!("{:x}", Sha256::digest(png)) {
        return Err("Favicon must have a PNG signature and a matching SHA-256 key.".into());
    }
    Ok(())
}

pub(super) fn restore_favicons(session: &Path, icons: DecodedFavicons) -> Result<(), String> {
    check_cache_directory(&session.with_file_name("session-icons"))?;
    for (key, png) in icons {
        let path = crate::session::favicon_path(session, &key).expect("validated favicon key");
        crate::session::write_atomic(&path, |file| Ok(file.write_all(&png)?))
            .map_err(|error| format!("{error:#}"))?;
    }
    Ok(())
}
