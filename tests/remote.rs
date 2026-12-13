use cortexio::{remote::Connection, vfs::Backend};
use std::{
    env, fs,
    io::{self, ErrorKind, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    thread,
};

#[test]
fn rejects_cleartext_and_embedded_credentials_before_network_access() {
    for endpoint in [
        "http://example.invalid/dav/",
        "https://someone:password@example.invalid/dav/",
        "sftp://someone@example.invalid/",
    ] {
        let error = Connection {
            name: "test".into(),
            username: "someone".into(),
            endpoint: endpoint.into(),
        }
        .connect(&mut |_, _| Ok(()))
        .err()
        .expect("an insecure endpoint should fail");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }
}

#[test]
fn accepts_dolphin_addresses_and_moves_the_user_out() {
    let connection = |endpoint: &str, username: &str| Connection {
        name: "test".into(),
        endpoint: endpoint.into(),
        username: username.into(),
    };
    let saved = connection("webdavs://first.last@example.invalid/webdav/Groups", "")
        .normalize()
        .unwrap();
    assert_eq!(saved.endpoint, "https://example.invalid/webdav/Groups");
    assert_eq!(saved.username, "first.last");
    saved.validate().unwrap();
    for (endpoint, username) in [
        ("webdav://example.invalid/dav/", ""),
        ("webdavs://user:secret@example.invalid/dav/", ""),
        ("smb://one@example.invalid/share", "two"),
    ] {
        let error = connection(endpoint, username).normalize().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{endpoint}");
    }
}

#[test]
fn cancellation_stops_connect_before_network_access() {
    let error = Connection {
        name: "test".into(),
        username: "someone".into(),
        endpoint: "https://example.invalid/dav/".into(),
    }
    .connect(&mut |_, _| Err(io::Error::other("cancelled")))
    .err()
    .expect("a cancelled connection should fail");
    assert_eq!(error.to_string(), "cancelled");
}

#[test]
fn rejects_plaintext_peers_for_both_remote_protocols() {
    for scheme in ["https", "sftp"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let peer = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        });
        let error = Connection {
            name: "test".into(),
            username: "someone".into(),
            endpoint: format!("{scheme}://{address}/"),
        }
        .connect(&mut |_, _| Ok(()))
        .err()
        .expect("a plaintext server should fail");
        peer.join().unwrap();
        assert_eq!(error.kind(), ErrorKind::Other);
        assert!(!error.to_string().contains(&address.to_string()));
    }
}

fn fixture_connection() -> Connection {
    Connection {
        name: "test".into(),
        endpoint: env::var("CORTEXIO_TEST_REMOTE_ENDPOINT").expect("disposable fixture endpoint"),
        username: env::var("CORTEXIO_TEST_REMOTE_USERNAME").unwrap_or_default(),
    }
}

#[test]
#[ignore = "requires a disposable HTTPS WebDAV or SFTP fixture"]
fn round_trip_through_remote_endpoint() {
    let remote = fixture_connection()
        .connect(&mut |_, _| Ok(()))
        .expect("connect to the remote fixture");
    let local = tempfile::tempdir().unwrap();
    let source = local.path().join("source");
    let payload: Vec<u8> = (0..196_608).map(|offset| (offset % 251) as u8).collect();
    fs::write(&source, &payload).unwrap();
    let dir = PathBuf::from(local.path().file_name().unwrap());
    let file = dir.join("report & %.txt");
    let renamed = dir.join("renamed.txt");
    let cancelled = dir.join("cancelled.txt");
    let target = local.path().join("download");
    let progress = &mut |_, _| Ok(());

    remote.mkdir(&dir).unwrap();
    remote.upload(&source, &file, progress).unwrap();
    let entries = remote.list(&dir, progress).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, file.file_name().unwrap());
    assert_eq!(entries[0].size, Some(payload.len() as u64));
    assert_eq!(
        remote.upload(&source, &file, progress).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(
        remote
            .upload(&source, &cancelled, &mut |bytes, _| {
                if bytes > 0 {
                    return Err(io::Error::other("cancelled"));
                }
                Ok(())
            })
            .unwrap_err()
            .to_string(),
        "cancelled"
    );
    assert_eq!(remote.list(&dir, progress).unwrap().len(), 1);
    remote.rename(&file, &renamed).unwrap();
    remote.download(&renamed, &target, progress).unwrap();
    assert_eq!(fs::read(&target).unwrap(), payload);
    assert_eq!(
        remote
            .download(&renamed, &target, progress)
            .unwrap_err()
            .kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(
        remote
            .download(&file, &local.path().join("missing"), progress)
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );
    assert_eq!(fs::read_dir(local.path()).unwrap().count(), 2);
    assert_eq!(
        remote.delete(Path::new("../outside")).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    remote.mkdir(&dir.join("nested")).unwrap();
    Backend::delete(&remote, &dir, progress).unwrap();
    assert!(remote.list(&dir, progress).is_err());
}

#[test]
#[ignore = "requires a disposable SFTP fixture with an outside symlink"]
fn rejects_sftp_paths_outside_the_root() {
    let remote = fixture_connection().connect(&mut |_, _| Ok(())).unwrap();
    let local = tempfile::tempdir().unwrap();
    let target = local.path().join("target");
    let progress = &mut |_, _| Ok(());
    assert_eq!(
        remote
            .list(Path::new("outside"), progress)
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        remote
            .download(Path::new("outside/file"), &target, progress)
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        remote.mkdir(Path::new("outside/dir")).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert!(!target.exists());
}

#[test]
#[ignore = "requires a disposable SFTP fixture absent from known_hosts"]
fn rejects_untrusted_sftp_host_keys() {
    let error = fixture_connection()
        .connect(&mut |_, _| Ok(()))
        .err()
        .expect("an unknown host key should fail");
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert_eq!(
        error.to_string(),
        "SSH host key did not match a trusted known_hosts entry"
    );
}

#[test]
#[ignore = "requires a disposable HTTPS WebDAV or SFTP fixture"]
fn resumes_remote_transfers_after_a_lost_connection() {
    use cortexio::transfer::{RESUMABLE, Side, State, copy};
    let remote = fixture_connection().connect(&mut |_, _| Ok(())).unwrap();
    let local = tempfile::tempdir().unwrap();
    let source = local.path().join("resume-source");
    fs::create_dir(&source).unwrap();
    let payload: Vec<u8> = (0..400_000).map(|offset| (offset % 241) as u8).collect();
    fs::write(source.join("data.bin"), &payload).unwrap();
    let drop_once = |state: &mut State, from, to, sources: &[PathBuf], target: &Path| {
        let error = copy(from, to, sources, target, state, &mut |done, _| {
            if done > 150_000 {
                return Err(ErrorKind::ConnectionReset.into());
            }
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().starts_with(RESUMABLE), "{error}");
        copy(from, to, sources, target, state, &mut |_, _| Ok(())).unwrap();
    };

    // Upload, interrupted and resumed.
    drop_once(
        &mut State::default(),
        Side::Local,
        Side::Remote(&remote),
        std::slice::from_ref(&source),
        Path::new(""),
    );
    // Download of the uploaded folder, interrupted and resumed.
    let back = local.path().join("back");
    fs::create_dir(&back).unwrap();
    drop_once(
        &mut State::default(),
        Side::Remote(&remote),
        Side::Local,
        &[PathBuf::from("resume-source")],
        &back,
    );
    assert_eq!(
        fs::read(back.join("resume-source/data.bin")).unwrap(),
        payload
    );
    let names: Vec<_> = remote
        .list(Path::new("resume-source"), &mut |_, _| Ok(()))
        .unwrap();
    assert_eq!(names.len(), 1, "no part files remain");
    remote.delete(Path::new("resume-source/data.bin")).unwrap();
    remote.delete(Path::new("resume-source")).unwrap();

    // A single top-level file, interrupted and resumed in both directions.
    drop_once(
        &mut State::default(),
        Side::Local,
        Side::Remote(&remote),
        &[source.join("data.bin")],
        Path::new(""),
    );
    let single = local.path().join("single");
    fs::create_dir(&single).unwrap();
    drop_once(
        &mut State::default(),
        Side::Remote(&remote),
        Side::Local,
        &[PathBuf::from("data.bin")],
        &single,
    );
    assert_eq!(fs::read(single.join("data.bin")).unwrap(), payload);
    remote.delete(Path::new("data.bin")).unwrap();
}
