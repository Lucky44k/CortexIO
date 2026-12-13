use cortexio::archive::{Archive, create};
use cortexio::vfs::Backend;
use std::{fs, io, path::Path};

#[test]
fn archive_formats_round_trip_and_extract_selected_directory() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    fs::create_dir_all(source.join("folder/empty"))?;
    fs::write(source.join("folder/file.txt"), b"CortexIO")?;
    fs::write(source.join("other.txt"), b"other")?;

    for extension in ["zip", "tar", "tar.gz", "tar.xz", "tar.zst"] {
        let cancelled = temp.path().join(format!("cancelled.{extension}"));
        let error = create(
            &cancelled,
            std::slice::from_ref(&source),
            4,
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
        create(&file, std::slice::from_ref(&source), 4, &mut |_, _| Ok(()))?;
        let archive = Archive { file };
        let entries = archive.list(Path::new("/"), &mut |_, _| Ok(()))?;
        assert_eq!(entries.len(), 1, "{extension}");
        assert_eq!(entries[0].name, "source", "{extension}");
        assert!(entries[0].directory, "{extension}");
        archive.verify(&mut |_, _| Ok(()))?;

        let output = temp.path().join(extension);
        archive.extract(&["source/folder".into()], &output, &mut |_, _| Ok(()))?;
        assert_eq!(
            fs::read(output.join("source/folder/file.txt"))?,
            b"CortexIO"
        );
        assert!(output.join("source/folder/empty").is_dir());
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
    create(&zip, std::slice::from_ref(&source), 0, &mut |_, _| Ok(()))?;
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
        create(&file, std::slice::from_ref(&source), 4, &mut |_, _| Ok(()))?;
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
    create(&file, std::slice::from_ref(&source), 1, &mut |_, _| Ok(()))?;
    let original = fs::read(&file)?;
    assert_eq!(
        create(&file, &[source], 1, &mut |_, _| Ok(()))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&file)?, original);

    let archive = Archive { file };
    let output = temp.path().join("output");
    let error = archive
        .extract(&[], &output, &mut |done, _| {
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
            .extract(&[], &output, &mut |_, _| Ok(()))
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
    create(&file, &[source], 1, &mut progress).unwrap();
    let archive = Archive { file };
    let (root, index) = archive
        .list_indexed(std::path::Path::new("/"), 64_000, &mut progress)
        .unwrap();
    assert_eq!(root[0].name, "source");
    let path = std::path::Path::new("/source");
    assert_eq!(index.unwrap().list(path).unwrap()[0].name, "member.txt");
    let (child, index) = archive.list_indexed(path, 1, &mut progress).unwrap();
    assert!(index.is_none());
    assert_eq!(child[0].name, "member.txt");
}
