use cortexio::local;
use std::{env, fs, time::Instant};

fn main() -> std::io::Result<()> {
    let count = env::args()
        .skip(1)
        .find_map(|arg| arg.parse::<usize>().ok())
        .unwrap_or(100_000);
    let directory = tempfile::tempdir()?;
    for index in 0..count {
        fs::File::create(directory.path().join(format!("entry-{index:07}.txt")))?;
    }

    for metadata in [false, true] {
        let start = Instant::now();
        let entries = local::list(directory.path(), metadata, &mut |_, _| Ok(()))?;
        let elapsed = start.elapsed();
        assert_eq!(entries.len(), count);
        println!(
            "{count} entries, metadata {metadata}: {:.1} ms",
            elapsed.as_secs_f64() * 1000.0
        );
    }
    Ok(())
}
