fn main() {
    #[cfg(feature = "desktop")]
    {
        use cxx_qt_build::{CxxQtBuilder, QmlModule};
        CxxQtBuilder::new_qml_module(QmlModule::new("CortexIO").qml_file("qml/Main.qml"))
            // Thumbnails use Qt Quick's image provider classes.
            .qt_module("Quick")
            .file("src/browser.rs")
            .qrc_resources([
                "packaging/cortexio.svg",
                "icons/folder-light.svg",
                "icons/folder-dark.svg",
            ])
            .include_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
            .build();
        println!("cargo:rerun-if-changed=src/desktop.h");
        println!("cargo:rerun-if-changed=src/thumbnails.h");
    }
}
