//! Recoverable moves for recordings owned by the application.
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 240
        && !name.contains(['/', '\\', '\0'])
        && Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name)
        && name.to_ascii_lowercase().ends_with(".wav")
}

fn move_recording(root: &Path, name: &str, restore: bool) -> Result<PathBuf> {
    ensure!(valid_name(name), "Invalid recording filename");
    let root = root
        .canonicalize()
        .context("Recording folder is unavailable")?;
    let trash = root.join(".trash");
    std::fs::create_dir_all(&trash)?;
    ensure!(
        !std::fs::symlink_metadata(&trash)?.file_type().is_symlink(),
        "Invalid recording trash folder"
    );
    let (source, target) = if restore {
        (trash.join(name), root.join(name))
    } else {
        (root.join(name), trash.join(name))
    };
    ensure!(
        std::fs::symlink_metadata(&source)?.file_type().is_file(),
        "Recording is not a regular file"
    );
    ensure!(
        !target.try_exists()?,
        "A recording with this name already exists"
    );
    std::fs::rename(&source, &target)?;
    Ok(target)
}

pub fn trash(root: &Path, location: &Path) -> Result<String> {
    let root = root
        .canonicalize()
        .context("Recording folder is unavailable")?;
    let parent = location
        .parent()
        .context("Recording has no parent folder")?
        .canonicalize()?;
    ensure!(
        parent == root,
        "Only recordings in the Auvemir recording folder can be moved to trash"
    );
    let name = location
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid recording filename")?;
    move_recording(&root, name, false)?;
    Ok(name.to_owned())
}

pub fn restore(root: &Path, name: &str) -> Result<PathBuf> {
    move_recording(root, name, true)?;
    Ok(root.join(name))
}

pub fn list(root: &Path) -> Result<Vec<String>> {
    let trash = root.join(".trash");
    if !trash.exists() {
        return Ok(Vec::new());
    }
    ensure!(
        !std::fs::symlink_metadata(&trash)?.file_type().is_symlink(),
        "Invalid recording trash folder"
    );
    let mut names = Vec::new();
    for entry in std::fs::read_dir(trash)? {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && let Some(name) = entry.file_name().to_str()
            && valid_name(name)
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trash_and_restore_preserve_data_and_reject_paths() {
        let root =
            std::env::temp_dir().join(format!("auvemir-trash-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("Voice 123.wav");
        std::fs::write(&file, b"audio").unwrap();
        let name = trash(&root, &file).unwrap();
        assert!(!file.exists());
        assert_eq!(list(&root).unwrap(), vec![name.clone()]);
        assert!(restore(&root, "../other.wav").is_err());
        std::fs::write(&file, b"other").unwrap();
        assert!(restore(&root, &name).is_err());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            std::fs::read(restore(&root, &name).unwrap()).unwrap(),
            b"audio"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
