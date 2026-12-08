//! Generation of the self-contained, documented `hideo.toml` template.

use std::io::Write;

use camino::{Utf8Path, Utf8PathBuf};

use crate::error::ConfigError;

/// Complete annotated configuration, embedded at compile time from the repository root.
pub const DEFAULT_CONFIG: &[u8] = include_bytes!("../hideo.toml");

/// Write the embedded configuration to `path`, optionally replacing an existing file.
pub fn write(path: &Utf8Path, force: bool) -> Result<(), ConfigError> {
    let parent = parent_directory(path);
    let mut temporary = tempfile::NamedTempFile::new_in(&parent).map_err(|error| {
        ConfigError(format!("cannot create configuration file {path}: {error}"))
    })?;
    write_template(&mut temporary, path)?;

    let persisted = if force {
        temporary.persist(path)
    } else {
        temporary.persist_noclobber(path)
    };
    persisted.map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            ConfigError(format!("{path} already exists; use --force to replace it"))
        } else {
            ConfigError(format!(
                "cannot write configuration file {path}: {}",
                error.error
            ))
        }
    })?;
    Ok(())
}

fn write_template(writer: &mut impl Write, path: &Utf8Path) -> Result<(), ConfigError> {
    writer
        .write_all(DEFAULT_CONFIG)
        .map_err(|error| ConfigError(format!("cannot write configuration file {path}: {error}")))
}

fn parent_directory(path: &Utf8Path) -> Utf8PathBuf {
    path.parent()
        .filter(|parent| !parent.as_str().is_empty())
        .unwrap_or_else(|| Utf8Path::new("."))
        .to_owned()
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn embedded_config_is_the_checked_in_reference() {
        let checked_in = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/hideo.toml")).unwrap();
        assert_eq!(DEFAULT_CONFIG, checked_in);
        let text = std::str::from_utf8(DEFAULT_CONFIG).unwrap();
        crate::config::Config::from_toml(text, Utf8Path::new(".")).unwrap();
    }

    #[test]
    fn writes_new_config_and_refuses_to_replace_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = Utf8Path::from_path(directory.path())
            .unwrap()
            .join("hideo.toml");

        write(&path, false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), DEFAULT_CONFIG);

        std::fs::write(&path, b"custom").unwrap();
        let error = write(&path, false).unwrap_err();
        assert!(error.0.contains("--force"), "{}", error.0);
        assert_eq!(std::fs::read(&path).unwrap(), b"custom");
    }

    #[test]
    fn force_replaces_existing_config() {
        let directory = tempfile::tempdir().unwrap();
        let path = Utf8Path::from_path(directory.path())
            .unwrap()
            .join("hideo.toml");
        std::fs::write(&path, b"custom").unwrap();

        write(&path, true).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), DEFAULT_CONFIG);
    }

    #[test]
    fn reports_persist_failure() {
        let directory = tempfile::tempdir().unwrap();
        let path = Utf8Path::from_path(directory.path())
            .unwrap()
            .join("target");
        std::fs::create_dir(&path).unwrap();

        let error = write(&path, true).unwrap_err();
        assert!(error.0.contains("cannot write configuration file"));
    }

    #[test]
    fn reports_creation_failure() {
        let directory = tempfile::tempdir().unwrap();
        let path = Utf8Path::from_path(directory.path())
            .unwrap()
            .join("missing/hideo.toml");
        let error = write(&path, false).unwrap_err();
        assert!(error.0.contains("cannot create configuration file"));
    }

    #[test]
    fn reports_write_failure() {
        struct FailingWriter;

        impl Write for FailingWriter {
            fn write(&mut self, _buffer: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("no space"))
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let error = write_template(&mut FailingWriter, Utf8Path::new("hideo.toml")).unwrap_err();
        assert!(error.0.contains("no space"));
    }

    #[test]
    fn parent_directory_uses_current_directory_for_bare_names() {
        assert_eq!(
            parent_directory(Utf8Path::new("hideo.toml")),
            Utf8Path::new(".")
        );
        assert_eq!(
            parent_directory(Utf8Path::new("config/hideo.toml")),
            Utf8Path::new("config")
        );
    }
}
