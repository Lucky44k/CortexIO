fn main() {
    #[cfg(feature = "desktop")]
    {
        use cxx_qt_build::{CxxQtBuilder, QmlModule};
        // Main.qml ships as a plain resource: ahead-of-time compiled QML would tie the binary
        // to the exact Qt minor version through private Qt symbols. Qt caches it after the
        // first start instead.
        CxxQtBuilder::new_qml_module(QmlModule::new("CortexIO"))
            // Thumbnails use Qt Quick's image provider classes.
            .qt_module("Quick")
            .file("src/browser.rs")
            .qrc_resources([
                "qml/Main.qml",
                "packaging/cortexio.svg",
                "icons/folder-light.svg",
                "icons/folder-dark.svg",
            ])
            .qrc(translations())
            .include_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
            .build();
        println!("cargo:rerun-if-changed=src/desktop.h");
        println!("cargo:rerun-if-changed=src/thumbnails.h");
        println!("cargo:rerun-if-changed=qml/Main.qml");
    }
}

#[cfg(feature = "desktop")]
fn translations() -> std::path::PathBuf {
    use std::{env, fs, path::PathBuf, process::Command};

    println!("cargo:rerun-if-env-changed=QMAKE");
    let qmake = env::var_os("QMAKE");
    let bins = qmake
        .iter()
        .map(|path| path.as_os_str())
        .chain(["qmake6", "qmake-qt6", "qmake"].map(std::ffi::OsStr::new))
        .find_map(|program| {
            let output = Command::new(program)
                .args(["-query", "QT_HOST_BINS"])
                .output()
                .ok()?;
            output
                .status
                .success()
                .then(|| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
        })
        .expect("Qt 6 qmake is required to locate lrelease");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    let qrc = out.join("translations.qrc");
    let mut resources = String::from(r#"<RCC><qresource prefix="/qt/qml/CortexIO/qml/i18n">"#);
    for language in ["en", "de", "es"] {
        let catalog = format!("qml/i18n/qml_{language}.ts");
        let binary = format!("qml_{language}.qm");
        println!("cargo:rerun-if-changed={catalog}");
        let status = Command::new(bins.join("lrelease"))
            .args(["-fail-on-unfinished", &catalog, "-qm"])
            .arg(out.join(&binary))
            .status()
            .expect("Qt 6 lrelease is required to compile translations");
        assert!(status.success(), "Unable to compile {catalog}");
        resources.push_str(&format!("<file>{binary}</file>"));
    }
    resources.push_str("</qresource></RCC>");
    fs::write(&qrc, resources).expect("Write Qt translation resource manifest");
    qrc
}
