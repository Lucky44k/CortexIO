use cortexio::local::{Conflict, child, transfer};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::{ffi::OsStringExt, fs::symlink},
};

#[test]
fn copies_native_names_and_links_without_following_them() {
    let fixture = tempfile::tempdir().unwrap();
    let src = fixture.path().join("entrée");
    let dst = fixture.path().join("destination");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dst).unwrap();
    let native = OsString::from_vec(vec![b'a', 0xff]);
    fs::write(src.join(&native), b"payload").unwrap();
    symlink("missing", src.join("link")).unwrap();
    transfer(&[src], &dst, false, Conflict::Stop, &mut |_, _| Ok(())).unwrap();
    assert_eq!(
        fs::read(dst.join("entrée").join(native)).unwrap(),
        b"payload"
    );
    assert_eq!(
        fs::read_link(dst.join("entrée/link")).unwrap(),
        OsStr::new("missing")
    );
}

#[test]
fn conflicts_and_interruption_preserve_originals() {
    let fixture = tempfile::tempdir().unwrap();
    let src = fixture.path().join("file");
    let dst = fixture.path().join("destination");
    fs::create_dir(&dst).unwrap();
    fs::write(&src, vec![1; 256 * 1024]).unwrap();
    fs::write(dst.join("file"), b"existing").unwrap();
    let copy = |mode, cancel: bool| {
        transfer(
            std::slice::from_ref(&src),
            &dst,
            false,
            mode,
            &mut |bytes, _| {
                if cancel && bytes > 0 {
                    Err(io::ErrorKind::Interrupted.into())
                } else {
                    Ok(())
                }
            },
        )
    };
    assert_eq!(
        copy(Conflict::Stop, false).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        copy(Conflict::KeepBoth, true).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 1);
    copy(Conflict::KeepBoth, false).unwrap();
    assert_eq!(fs::read(dst.join("file")).unwrap(), b"existing");
    assert_eq!(
        fs::metadata(dst.join("file (2)")).unwrap().len(),
        256 * 1024
    );
    assert!(child(&dst, OsStr::new("../file")).is_err());
}

#[test]
fn permissions_follow_the_pinned_inode_and_reject_links() {
    use cortexio::local::chmod;
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("file");
    let link = fixture.path().join("link");
    fs::write(&file, "").unwrap();
    symlink(&file, &link).unwrap();
    chmod(&file, 0o400).unwrap();
    assert!(chmod(&link, 0o777).is_err());
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o400
    );
}

#[test]
fn removal_checks_identity_handles_links_and_cancels_inside_a_directory() {
    use cortexio::local::remove_checked;
    use std::os::unix::fs::MetadataExt;
    let fixture = tempfile::tempdir().unwrap();
    let folder = fixture.path().join("folder");
    let untouched = fixture.path().join("untouched");
    fs::create_dir(&folder).unwrap();
    fs::write(&untouched, "keep").unwrap();
    symlink(&untouched, folder.join("link")).unwrap();
    fs::write(folder.join("file"), "delete").unwrap();
    let ino = fs::symlink_metadata(&folder).unwrap().ino();
    assert!(remove_checked(&folder, Some(ino.wrapping_add(1)), &mut |_, _| Ok(())).is_err());
    let mut checkpoints = 0;
    let error = remove_checked(&folder, Some(ino), &mut |_, _| {
        checkpoints += 1;
        if checkpoints > 1 {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);

    remove_checked(&folder, Some(ino), &mut |_, _| Ok(())).unwrap();
    assert!(!folder.exists());
    assert_eq!(fs::read_to_string(&untouched).unwrap(), "keep");
}

#[test]
fn cancellation_cleans_staged_read_only_directories() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    fs::write(source.join("item"), b"a").unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o555)).unwrap();

    let mut completed_data = 0;
    let result = transfer(
        std::slice::from_ref(&source),
        &destination,
        false,
        Conflict::Stop,
        &mut |bytes, _| {
            if bytes != 0 {
                completed_data += 1;
            }
            if completed_data > 1 {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        },
    );
    fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
}

#[test]
fn listing_returns_permission_denied_for_a_protected_directory() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let folder = fixture.path().join("protected");
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
    let result = cortexio::local::list(&folder, false, &mut |_, _| Ok(()));
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    // Privileged test runners can read the directory irrespective of its mode.
    if let Err(error) = result {
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }
}

#[test]
fn several_sources_are_published_together_with_their_contents() {
    let fixture = tempfile::tempdir().unwrap();
    let destination = fixture.path().join("destination");
    fs::create_dir(&destination).unwrap();
    let sources: Vec<_> = (0..2)
        .map(|index| {
            let source = fixture.path().join(format!("file-{index}"));
            fs::write(&source, vec![index as u8 + 1; 300_000]).unwrap();
            source
        })
        .collect();
    let total = 600_000;
    let cancelled = transfer(
        &sources,
        &destination,
        false,
        Conflict::Stop,
        &mut |done, _| {
            if done == total {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(cancelled.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
    transfer(
        &sources,
        &destination,
        false,
        Conflict::Stop,
        &mut |_, _| Ok(()),
    )
    .unwrap();
    for source in &sources {
        let copy = destination.join(source.file_name().unwrap());
        assert_eq!(fs::read(copy).unwrap(), fs::read(source).unwrap());
    }
}
