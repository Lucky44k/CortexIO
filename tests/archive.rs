use cortexio::archive::{Archive, PASSWORD_ERROR, create};
use cortexio::vfs::Backend;
use std::{fs, io, path::Path};

#[test]
fn archive_formats_round_trip_and_extract_selected_directory() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    fs::create_dir_all(source.join("folder/empty"))?;
    fs::write(source.join("folder/file.txt"), b"CortexIO")?;
    fs::write(source.join("other.txt"), b"other")?;
    fs::write(source.join("folder/empty.txt"), b"")?;

    for extension in ["zip", "7z", "tar", "tar.gz", "tar.xz", "tar.zst"] {
        let cancelled = temp.path().join(format!("cancelled.{extension}"));
        let error = create(
            &cancelled,
            std::slice::from_ref(&source),
            4,
            None,
            &mut |done, _| {
                if done > 0 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{extension}");
        assert!(!cancelled.exists(), "{extension}");

        let file = temp.path().join(format!("test.{extension}"));
        create(
            &file,
            std::slice::from_ref(&source),
            4,
            None,
            &mut |_, _| Ok(()),
        )?;
        let archive = Archive { file };
        let entries = archive.list(Path::new("/"), &mut |_, _| Ok(()))?;
        assert_eq!(entries.len(), 1, "{extension}");
        assert_eq!(entries[0].name, "source", "{extension}");
        assert!(entries[0].directory, "{extension}");
        archive.verify(&mut |_, _| Ok(()))?;

        let output = temp.path().join(extension);
        archive.extract(&["source/folder".into()], &output, None, &mut |_, _| Ok(()))?;
        assert_eq!(
            fs::read(output.join("source/folder/file.txt"))?,
            b"CortexIO"
        );
        assert!(output.join("source/folder/empty").is_dir());
        assert_eq!(
            fs::read(output.join("source/folder/empty.txt"))?,
            b"",
            "{extension}"
        );
        assert!(!output.join("source/other.txt").exists());
    }
    Ok(())
}

#[test]
fn archive_verification_detects_corruption_and_truncation() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    let payload = b"CortexIO archive verification data";
    fs::write(&source, payload)?;
    let zip = temp.path().join("test.zip");
    create(&zip, std::slice::from_ref(&source), 0, None, &mut |_, _| {
        Ok(())
    })?;
    let mut bytes = fs::read(&zip)?;
    let start = bytes
        .windows(payload.len())
        .position(|window| window == payload)
        .unwrap();
    bytes[start] ^= 1;
    fs::write(&zip, bytes)?;
    assert!(Archive { file: zip }.verify(&mut |_, _| Ok(())).is_err());

    for extension in ["tar", "tar.gz", "tar.xz", "tar.zst"] {
        let file = temp.path().join(format!("test.{extension}"));
        create(
            &file,
            std::slice::from_ref(&source),
            4,
            None,
            &mut |_, _| Ok(()),
        )?;
        let output = fs::OpenOptions::new().write(true).open(&file)?;
        output.set_len(output.metadata()?.len() - 3)?;
        assert!(
            Archive { file }.verify(&mut |_, _| Ok(())).is_err(),
            "{extension}"
        );
    }
    Ok(())
}

#[test]
fn archive_operations_preserve_existing_destinations_and_cancel_without_output() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    fs::write(&source, b"contents")?;
    let file = temp.path().join("test.tar");
    create(
        &file,
        std::slice::from_ref(&source),
        1,
        None,
        &mut |_, _| Ok(()),
    )?;
    let original = fs::read(&file)?;
    assert_eq!(
        create(&file, &[source], 1, None, &mut |_, _| Ok(()))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&file)?, original);

    let archive = Archive { file };
    let output = temp.path().join("output");
    let error = archive
        .extract(&[], &output, None, &mut |done, _| {
            if done > 0 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(!output.exists());
    fs::create_dir(&output)?;
    fs::write(output.join("keep.txt"), b"keep")?;
    assert_eq!(
        archive
            .extract(&[], &output, None, &mut |_, _| Ok(()))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(output.join("keep.txt"))?, b"keep");
    Ok(())
}

#[test]
fn archive_index_lists_virtual_directories_and_respects_budget() {
    use cortexio::archive::{Archive, create};
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("member.txt"), "test").unwrap();
    let file = temp.path().join("index.zip");
    let mut progress = |_, _| Ok(());
    create(&file, &[source], 1, None, &mut progress).unwrap();
    let archive = Archive { file };
    let (root, index) = archive
        .list_indexed(std::path::Path::new("/"), 64_000, &mut progress)
        .unwrap();
    assert_eq!(root[0].name, "source");
    let path = std::path::Path::new("/source");
    let index = index.unwrap();
    let original = &index.list(path).unwrap()[0];
    let encoded = index.encode();
    let index = cortexio::archive::Index::decode(&encoded).unwrap();
    let member = &index.list(path).unwrap()[0];
    assert_eq!(member.name, "member.txt");
    assert_eq!(member.size, Some(4));
    assert_eq!(member.modified, original.modified);
    assert!(cortexio::archive::Index::decode(&encoded[..encoded.len() - 1]).is_err());
    let (child, index) = archive.list_indexed(path, 1, &mut progress).unwrap();
    assert!(index.is_none());
    assert_eq!(child[0].name, "member.txt");
}

#[test]
fn encrypted_archives_round_trip_and_reject_wrong_passwords() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("secret.txt");
    fs::write(&source, b"CortexIO secret")?;
    for extension in ["7z", "zip"] {
        let file = temp.path().join(format!("locked.{extension}"));
        create(
            &file,
            std::slice::from_ref(&source),
            5,
            Some("pw"),
            &mut |_, _| Ok(()),
        )?;
        let archive = Archive { file };
        for password in [None, Some("wrong")] {
            let output = temp.path().join(format!("{extension}-{password:?}"));
            let error = archive
                .extract(&[], &output, password, &mut |_, _| Ok(()))
                .unwrap_err();
            assert_eq!(error.to_string(), PASSWORD_ERROR, "{extension}");
            assert!(!output.exists(), "{extension}");
        }
        let output = temp.path().join(extension);
        archive.extract(&[], &output, Some("pw"), &mut |_, _| Ok(()))?;
        assert_eq!(fs::read(output.join("secret.txt"))?, b"CortexIO secret");
    }
    // 7z also encrypts the names, ZIP does not.
    let listing = |file: &str| {
        Archive {
            file: temp.path().join(file),
        }
        .list(Path::new("/"), &mut |_, _| Ok(()))
    };
    assert_eq!(
        listing("locked.7z").unwrap_err().to_string(),
        PASSWORD_ERROR
    );
    assert_eq!(listing("locked.zip")?[0].name, "secret.txt");
    Ok(())
}

#[test]
fn parallel_gzip_output_is_standard_gzip() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("data.bin");
    // Several compression chunks with varying content.
    let data: Vec<u8> = (0..3_500_000u32).map(|value| (value % 251) as u8).collect();
    fs::write(&source, &data)?;
    let file = temp.path().join("data.tar.gz");
    create(
        &file,
        std::slice::from_ref(&source),
        6,
        None,
        &mut |_, _| Ok(()),
    )?;
    let status = std::process::Command::new("gzip")
        .arg("-t")
        .arg(&file)
        .status()?;
    assert!(status.success());
    let output = temp.path().join("output");
    Archive { file }.extract(&[], &output, None, &mut |_, _| Ok(()))?;
    assert_eq!(fs::read(output.join("data.bin"))?, data);
    Ok(())
}

#[test]
fn seven_zip_members_with_parent_paths_are_rejected() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("escape.7z");
    let mut writer = sevenz_rust2::ArchiveWriter::create(&file).map_err(io::Error::other)?;
    writer
        .push_archive_entry(
            sevenz_rust2::ArchiveEntry::new_file("../escape.txt"),
            Some(&b"x"[..]),
        )
        .map_err(io::Error::other)?;
    writer.finish()?;
    let output = temp.path().join("output");
    assert!(
        Archive { file }
            .extract(&[], &output, None, &mut |_, _| Ok(()))
            .is_err()
    );
    assert!(!output.exists());
    assert!(!temp.path().join("escape.txt").exists());
    Ok(())
}
