use cortexio::transfer::{RESUMABLE, Side, State, copy};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

fn tree(root: &Path) -> io::Result<PathBuf> {
    let source = root.join("source");
    fs::create_dir_all(source.join("nested/deeper"))?;
    fs::write(source.join("nested/deeper/data.bin"), vec![7u8; 300_000])?;
    fs::write(source.join("nested/empty.txt"), b"")?;
    fs::write(source.join("top.txt"), b"top")?;
    Ok(source)
}

fn parts(folder: &Path) -> usize {
    walk(folder)
        .iter()
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".cortexio-part-")
        })
        .count()
}

fn walk(folder: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(walk(&path));
        }
        found.push(path);
    }
    found
}

#[test]
fn copies_trees_without_replacing_and_cleans_up_on_cancel() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = tree(temp.path())?;
    let target = temp.path().join("target");
    fs::create_dir(&target)?;

    let error = copy(
        Side::Local,
        Side::Local,
        std::slice::from_ref(&source),
        &target,
        &mut State::default(),
        &mut |done, _| {
            if done > 100_000 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(walk(&target).is_empty(), "cancel leaves nothing behind");

    copy(
        Side::Local,
        Side::Local,
        std::slice::from_ref(&source),
        &target,
        &mut State::default(),
        &mut |_, _| Ok(()),
    )?;
    assert_eq!(
        fs::read(target.join("source/nested/deeper/data.bin"))?,
        vec![7u8; 300_000]
    );
    assert_eq!(fs::read(target.join("source/nested/empty.txt"))?, b"");
    assert_eq!(fs::read(target.join("source/top.txt"))?, b"top");
    assert_eq!(parts(&target), 0);

    let error = copy(
        Side::Local,
        Side::Local,
        &[source],
        &target,
        &mut State::default(),
        &mut |_, _| Ok(()),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    Ok(())
}

#[test]
fn resumes_after_a_network_failure_from_the_written_bytes() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = tree(temp.path())?;
    let target = temp.path().join("target");
    fs::create_dir(&target)?;
    let mut state = State::default();

    let error = copy(
        Side::Local,
        Side::Local,
        std::slice::from_ref(&source),
        &target,
        &mut state,
        &mut |done, _| {
            if done > 200_000 {
                return Err(io::ErrorKind::ConnectionReset.into());
            }
            Ok(())
        },
    )
    .unwrap_err();
    assert!(error.to_string().starts_with(RESUMABLE), "{error}");
    let kept: Vec<_> = walk(&target)
        .into_iter()
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".cortexio-part-")
        })
        .collect();
    assert_eq!(kept.len(), 1, "the partial file is kept");
    let part = fs::metadata(&kept[0])?;
    assert!(part.len() > 0);

    copy(
        Side::Local,
        Side::Local,
        &[source],
        &target,
        &mut state,
        &mut |_, _| Ok(()),
    )?;
    let published = fs::metadata(target.join("source/nested/deeper/data.bin"))?;
    assert_eq!(
        published.ino(),
        part.ino(),
        "continued the kept part instead of restarting"
    );
    assert_eq!(
        fs::read(target.join("source/nested/deeper/data.bin"))?,
        vec![7u8; 300_000]
    );
    assert_eq!(parts(&target), 0);
    Ok(())
}

#[test]
fn restarts_when_the_source_changed_before_resuming() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("file.bin");
    fs::write(&source, vec![1u8; 300_000])?;
    let target = temp.path().join("target");
    fs::create_dir(&target)?;
    let mut state = State::default();
    copy(
        Side::Local,
        Side::Local,
        std::slice::from_ref(&source),
        &target,
        &mut state,
        &mut |done, _| {
            if done > 100_000 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            Ok(())
        },
    )
    .unwrap_err();
    fs::write(&source, vec![2u8; 250_000])?;
    copy(
        Side::Local,
        Side::Local,
        &[source],
        &target,
        &mut state,
        &mut |_, _| Ok(()),
    )?;
    assert_eq!(fs::read(target.join("file.bin"))?, vec![2u8; 250_000]);
    assert_eq!(parts(&target), 0);
    Ok(())
}

#[test]
fn rejects_links_and_leaves_nothing_behind() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = tree(temp.path())?;
    std::os::unix::fs::symlink("/etc/passwd", source.join("nested/link"))?;
    let target = temp.path().join("target");
    fs::create_dir(&target)?;
    let error = copy(
        Side::Local,
        Side::Local,
        std::slice::from_ref(&source),
        &target,
        &mut State::default(),
        &mut |_, _| Ok(()),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
    assert!(walk(&target).is_empty());
    Ok(())
}
