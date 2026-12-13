pub mod archive;
pub mod cache;
mod ftp;
pub mod local;
pub(crate) mod offline;
pub mod remote;
mod smb;
pub mod transfer;
pub mod vfs;

#[cfg(feature = "desktop")]
pub mod browser;
#[cfg(feature = "desktop")]
mod desktop;

#[cfg(feature = "desktop")]
mod measurement {
    use std::{sync::OnceLock, time::Instant};

    static MEASUREMENT: OnceLock<Instant> = OnceLock::new();

    pub(crate) fn measure(event: &str) {
        if let Some(start) = MEASUREMENT.get() {
            eprintln!(
                "cortexio {event} {:.3} ms",
                start.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    pub fn start_measurement() {
        if std::env::var_os("CORTEXIO_MEASURE").is_some() {
            MEASUREMENT
                .set(Instant::now())
                .expect("measurement initialized once");
        }
    }

    pub fn desktop_loaded() {
        measure("window-loaded");
    }
}

#[cfg(feature = "desktop")]
use measurement::measure;
#[cfg(feature = "desktop")]
pub use measurement::{desktop_loaded, start_measurement};
