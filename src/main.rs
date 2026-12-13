use cortexio::browser;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};

fn main() -> std::process::ExitCode {
    cortexio::start_measurement();
    let mut app = QGuiApplication::new();
    app.as_mut()
        .expect("Qt application")
        .set_application_name(&QString::from("CortexIO"));
    QGuiApplication::set_desktop_file_name(&QString::from("cortexio"));
    browser::configure_icons();
    let mut engine = QQmlApplicationEngine::new();
    engine
        .as_mut()
        .expect("Qt engine")
        .load(&QUrl::from("qrc:/qt/qml/CortexIO/qml/Main.qml"));
    if !browser::has_window() {
        eprintln!("CortexIO could not load its main window");
        return std::process::ExitCode::FAILURE;
    }
    browser::install_thumbnails();
    cortexio::desktop_loaded();
    let code = app.as_mut().expect("Qt application").exec();
    drop(engine);
    browser::finish_background_io();
    std::process::ExitCode::from(u8::try_from(code).unwrap_or(1))
}
