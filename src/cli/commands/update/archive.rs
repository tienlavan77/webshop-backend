//! Bounded owner-inheriting extraction of the two manifest-pinned executables.
//! Giải nén có giới hạn; chỉ nhận hai executable có hash trong manifest.

use super::model::{MAX_UNPACKED, Manifest, invalid};
use crate::shared::error::AppError;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path},
};

/// Hash a file without buffering the executable in memory.
/// Hash file mà không nạp toàn bộ executable vào bộ nhớ.
pub fn hash_file(path: &Path) -> Result<String, AppError> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let size = file.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        digest.update(&buffer[..size]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

/// Reject symlinks, traversal, duplicate files, oversized archives and hash mismatches.
/// Chặn symlink, traversal, file trùng, gói quá lớn và sai hash.
pub fn extract(archive: &Path, destination: &Path, manifest: &Manifest) -> Result<(), AppError> {
    if fs::metadata(archive)?.len() != manifest.artifact.size
        || hash_file(archive)? != manifest.artifact.sha256
    {
        return Err(invalid("Release archive size/SHA-256 mismatch"));
    }
    let decoder = flate2::read::GzDecoder::new(File::open(archive)?);
    let mut tar = tar::Archive::new(decoder.take(MAX_UNPACKED + 1024 * 1024));
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if !path.components().all(|p| matches!(p, Component::Normal(_))) {
            return Err(invalid("Unsafe archive path"));
        }
        if entry.header().entry_type().is_dir() && path == Path::new("bin") {
            continue;
        }
        let name = path
            .to_str()
            .ok_or_else(|| invalid("Non-UTF8 archive path"))?;
        if !entry.header().entry_type().is_file()
            || !manifest.binaries.contains_key(name)
            || !seen.insert(name.to_string())
        {
            return Err(invalid(
                "Archive contains an unexpected, linked or duplicate entry",
            ));
        }
        total = total
            .checked_add(entry.size())
            .ok_or_else(|| invalid("Archive size overflow"))?;
        if total > MAX_UNPACKED {
            return Err(invalid("Unpacked release exceeds size limit"));
        }
        fs::create_dir_all(destination.join("bin"))?;
        crate::cli::commands::deployment::inherit_owner(&destination.join("bin"), destination)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(destination.join("bin"), fs::Permissions::from_mode(0o755))?;
        }
        let output = destination.join(&path);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)?;
        crate::cli::commands::deployment::inherit_owner(&output, &destination.join("bin"))?;
        let copied = std::io::copy(&mut entry, &mut file)?;
        if copied != entry.size() {
            return Err(invalid("Truncated archive entry"));
        }
        file.flush()?;
        file.sync_all()?;
        if hash_file(&output)? != manifest.binaries[name] {
            return Err(invalid("Unpacked binary SHA-256 mismatch"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(output, fs::Permissions::from_mode(0o755))?;
        }
    }
    if seen.len() != manifest.binaries.len() {
        return Err(invalid("Release is missing executables"));
    }
    Ok(())
}

/// Revalidate an installed release before executing it or using it for rollback.
/// Kiểm tra lại release đã cài trước khi chạy hoặc dùng rollback.
pub fn verify_installed(root: &Path, manifest: &Manifest) -> Result<(), AppError> {
    for (name, expected) in &manifest.binaries {
        let path = root.join(name);
        if !fs::symlink_metadata(&path)?.is_file() || hash_file(&path)? != *expected {
            return Err(invalid("Installed binary differs from signed manifest"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::model;
    use super::*;

    /// Construct a gzipped tar fixture including hostile entry types when requested.
    /// Tạo tar gzip fixture, gồm entry nguy hiểm khi yêu cầu.
    fn package(
        root: &Path,
        extra: Option<(&str, tar::EntryType)>,
    ) -> (std::path::PathBuf, Manifest) {
        let path = root.join("release.tar.gz");
        let encoder = flate2::write::GzEncoder::new(
            File::create(&path).unwrap(),
            flate2::Compression::fast(),
        );
        let mut builder = tar::Builder::new(encoder);
        let mut manifest = model::fixture();
        for (name, contents) in [
            ("bin/webshop", b"cli".as_slice()),
            ("bin/webshop-server", b"server".as_slice()),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, name, contents).unwrap();
            manifest
                .binaries
                .insert(name.into(), format!("{:x}", Sha256::digest(contents)));
        }
        if let Some((name, entry_type)) = extra {
            let mut header = tar::Header::new_gnu();
            header.set_size(0);
            header.set_mode(0o777);
            header.set_entry_type(entry_type);
            if entry_type.is_symlink() || entry_type.is_hard_link() {
                header.set_link_name("/tmp/outside").unwrap();
            }
            // Raw path bytes exercise traversal rather than relying on the builder's guard.
            header.as_mut_bytes()[..100].fill(0);
            header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            builder.append(&header, std::io::empty()).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
        manifest.artifact.size = fs::metadata(&path).unwrap().len();
        manifest.artifact.sha256 = hash_file(&path).unwrap();
        (path, manifest)
    }

    /// Extract and verify both executables; reject altered archives and installed bytes.
    /// Giải nén/xác minh hai executable; chặn gói và binary bị thay đổi.
    #[test]
    fn archive_integrity_and_installed_fingerprints() {
        let temp = tempfile::tempdir().unwrap();
        let (path, manifest) = package(temp.path(), None);
        let destination = temp.path().join("payload");
        extract(&path, &destination, &manifest).unwrap();
        verify_installed(&destination, &manifest).unwrap();
        fs::write(destination.join("bin/webshop"), b"changed").unwrap();
        assert!(verify_installed(&destination, &manifest).is_err());
        fs::write(&path, b"corrupted").unwrap();
        assert!(extract(&path, &temp.path().join("bad"), &manifest).is_err());
    }

    /// Reject unsafe entries even when the compressed archive hash is valid.
    /// Chặn entry nguy hiểm ngay cả khi hash gói nén hợp lệ.
    #[test]
    fn signed_archive_cannot_escape_or_add_entries() {
        for (name, kind) in [
            ("../escape", tar::EntryType::Regular),
            ("/tmp/escape", tar::EntryType::Regular),
            ("bin/webshop", tar::EntryType::Regular),
            ("bin/webshop", tar::EntryType::Symlink),
            ("bin/webshop", tar::EntryType::Link),
            ("other", tar::EntryType::Regular),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let (path, manifest) = package(temp.path(), Some((name, kind)));
            assert!(
                extract(&path, &temp.path().join("payload"), &manifest).is_err(),
                "{name}"
            );
            assert!(!temp.path().join("escape").exists());
        }
    }
}
