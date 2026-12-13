use cortexio::{archive, local};
use std::{fs, io::Write, path::PathBuf, time::Instant};

fn report(label: &str, start: Instant) -> std::io::Result<()> {
    let status = fs::read_to_string("/proc/self/status")?;
    let peak = status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .unwrap_or("");
    println!("{label}: {:.3} s, {peak}", start.elapsed().as_secs_f64());
    Ok(())
}

/// Incompressible bytes, so neither holes nor compression flatter a copy.
fn noise(file: &mut fs::File, mut length: u64, seed: u64) -> std::io::Result<()> {
    let mut state = seed | 1;
    let mut block = vec![0u8; 1024 * 1024];
    while length > 0 {
        for chunk in block.as_chunks_mut::<8>().0 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *chunk = state.to_le_bytes();
        }
        let count = length.min(block.len() as u64) as usize;
        file.write_all(&block[..count])?;
        length -= count as u64;
    }
    Ok(())
}

/// Copies and archives in `TMPDIR`; point it at the filesystem under test.
fn main() -> std::io::Result<()> {
    const BYTES: u64 = 512 * 1024 * 1024;
    let fixture = tempfile::tempdir()?;
    let file = fixture.path().join("payload.bin");
    noise(&mut fs::File::create(&file)?, BYTES, 7)?;
    let tree = fixture.path().join("tree");
    for folder in 0..50 {
        let folder_path = tree.join(format!("folder-{folder:02}"));
        fs::create_dir_all(&folder_path)?;
        for index in 0..100 {
            let mut small = fs::File::create(folder_path.join(format!("file-{index:03}")))?;
            noise(&mut small, 4096 + (index * 613) as u64, index as u64)?;
        }
    }
    // Time the copies, not writing back the freshly created fixture.
    local::flush(fixture.path())?;
    let mut progress = |_, _| Ok(());
    for (label, source) in [
        ("512 MiB local copy", &file),
        ("5,000 small files local copy", &tree),
    ] {
        let copy = fixture.path().join("copy");
        fs::create_dir(&copy)?;
        let start = Instant::now();
        local::transfer(
            std::slice::from_ref(source),
            &copy,
            false,
            local::Conflict::Stop,
            &mut progress,
        )?;
        report(label, start)?;
        fs::remove_dir_all(&copy)?;
    }
    for extension in ["tar.zst", "zip"] {
        let listed = fixture.path().join(format!("tree.{extension}"));
        archive::create(
            &listed,
            &[file.clone(), tree.clone()],
            3,
            None,
            &mut progress,
        )?;
        let start = Instant::now();
        let (_, index) = archive::Archive { file: listed }.list_indexed(
            std::path::Path::new("/"),
            usize::MAX,
            &mut progress,
        )?;
        report(
            &format!("512 MiB + 5,000-member {extension} index scan"),
            start,
        )?;
        let saved = fixture.path().join("saved.index");
        fs::write(&saved, index.expect("index").encode())?;
        let start = Instant::now();
        archive::Index::decode(&fs::read(&saved)?)?;
        report(
            &format!("512 MiB + 5,000-member {extension} saved index load"),
            start,
        )?;
    }
    let sources: &[PathBuf] = std::slice::from_ref(&file);
    let archive_path = fixture.path().join("payload.tar.zst");
    let start = Instant::now();
    archive::create(&archive_path, sources, 3, None, &mut progress)?;
    report("512 MiB TAR.ZST creation", start)?;
    let output = fixture.path().join("extracted");
    let start = Instant::now();
    archive::Archive { file: archive_path }.extract(&[], &output, None, &mut progress)?;
    assert_eq!(fs::metadata(output.join("payload.bin"))?.len(), BYTES);
    report("512 MiB TAR.ZST extraction", start)
}
