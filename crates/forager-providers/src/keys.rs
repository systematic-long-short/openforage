#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::{ProviderEntry, ProviderError};

/// The provider's key: the first of its key variables that is set, else `~/.forager/auth/<provider>.key`.
///
/// # Errors
///
/// [`ProviderError::NoKey`] when neither holds a key.
pub fn key_for(provider: &ProviderEntry, home: &Path) -> Result<String, ProviderError> {
    let variables: Vec<&String> = provider
        .env
        .iter()
        .filter(|name| name.ends_with("_KEY") || name.ends_with("_TOKEN"))
        .collect();
    let file = home.join("auth").join(format!("{}.key", provider.id));
    variables
        .iter()
        .find_map(|name| {
            std::env::var(name.as_str())
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .or_else(|| {
            std::fs::read_to_string(&file)
                .ok()
                .map(|text| text.trim().to_owned())
        })
        .filter(|key| !key.is_empty())
        .ok_or_else(|| ProviderError::NoKey {
            provider: provider.id.clone(),
            variables: variables
                .iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>()
                .join(" or "),
            file: file.display().to_string(),
        })
}


/// Stores a provider's key owner-only under `home/auth`, where [`key_for`] reads it.
///
/// # Errors
///
/// The [`std::io::Error`] of the folder or the file.
pub fn store_key(home: &Path, id: &str, key: &str) -> std::io::Result<()> {
    let folder = home.join("auth");
    std::fs::create_dir_all(&folder)?;
    #[cfg(unix)]
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut file = opts.open(folder.join(format!("{id}.key")))?;
    std::io::Write::write_all(&mut file, key.as_bytes())
}
