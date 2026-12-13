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
            .include_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
            .build();
        println!("cargo:rerun-if-changed=src/desktop.h");
        println!("cargo:rerun-if-changed=src/thumbnails.h");
        println!("cargo:rerun-if-changed=qml/Main.qml");
    }
}
