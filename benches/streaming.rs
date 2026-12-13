use cortexio::{archive, local};
use std::{fs, path::PathBuf, time::Instant};

fn report(label: &str, start: Instant) -> std::io::Result<()> {
    let status = fs::read_to_string("/proc/self/status")?;
    let peak = status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .unwrap_or("");
    println!("{label}: {:.2} s, {peak}", start.elapsed().as_secs_f64());
    Ok(())
}

fn main() -> std::io::Result<()> {
    const BYTES: u64 = 512 * 1024 * 1024;
    let fixture = tempfile::tempdir()?;
    let file = fixture.path().join("payload.bin");
    fs::File::create(&file)?.set_len(BYTES)?;
    let sources: &[PathBuf] = std::slice::from_ref(&file);
    let mut progress = |_, _| Ok(());
    let copy = fixture.path().join("copy");
    fs::create_dir(&copy)?;
    let start = Instant::now();
    local::transfer(sources, &copy, false, local::Conflict::Stop, &mut progress)?;
    report("512 MiB local copy", start)?;
    fs::remove_dir_all(&copy)?;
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
