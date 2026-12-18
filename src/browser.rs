#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++Qt" {
        include!(<QtCore/QAbstractListModel>);
        #[qobject]
        type QAbstractListModel;
    }

    unsafe extern "C++" {
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvector.h");
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
        include!("desktop.h");
        #[cxx_name = "writeClipboard"]
        fn write_clipboard(urls: &QStringList, moving: bool);
        #[cxx_name = "writeClipboardText"]
        fn write_clipboard_text(text: &QString);
        #[cxx_name = "readClipboard"]
        fn read_clipboard() -> QStringList;
        #[cxx_name = "hasWindow"]
        fn has_window() -> bool;
        #[cxx_name = "configureIcons"]
        fn configure_icons();
        #[cxx_name = "installThumbnails"]
        fn install_thumbnails();
        #[cxx_name = "thumbnailFormats"]
        fn thumbnail_formats() -> QStringList;
        #[cxx_name = "mimeInfo"]
        fn mime_info(name: &QString) -> QStringList;
        #[cxx_name = "splitCommand"]
        fn split_command(command: &QString) -> QStringList;
        #[cxx_name = "dateText"]
        fn date_text(seconds: i64) -> QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[base = QAbstractListModel]
        #[qproperty(QString, address)]
        #[qproperty(QString, status)]
        #[qproperty(bool, busy)]
        #[qproperty(bool, operation_active, cxx_name = "operationActive")]
        #[qproperty(f64, progress)]
        #[qproperty(QStringList, tabs)]
        #[qproperty(QStringList, tab_icons, cxx_name = "tabIcons")]
        #[qproperty(QString, places)]
        #[qproperty(i32, current_tab, cxx_name = "currentTab")]
        #[qproperty(i32, selection_count, cxx_name = "selectionCount")]
        #[qproperty(QString, selection_size, cxx_name = "selectionSize")]
        #[qproperty(QString, free_space, cxx_name = "freeSpace")]
        #[qproperty(QString, settings)]
        #[qproperty(QString, capabilities)]
        #[qproperty(QString, plugins)]
        #[qproperty(QString, error)]
        #[qproperty(QString, details)]
        type Browser = super::BrowserState;

        #[qinvokable]
        fn action(self: Pin<&mut Browser>, command: &QString, argument: &QString);
        #[qinvokable]
        fn select(self: Pin<&mut Browser>, row: i32, modifiers: i32);
        #[qinvokable]
        #[cxx_name = "selectRange"]
        fn select_range(self: Pin<&mut Browser>, first: i32, last: i32, add: bool);
        #[qinvokable]
        fn activate(self: Pin<&mut Browser>, row: i32);
        #[qinvokable]
        #[cxx_name = "requestMetadata"]
        fn request_metadata(self: Pin<&mut Browser>, row: i32);
        #[qinvokable]
        #[cxx_name = "dragUrls"]
        fn drag_urls(self: &Browser) -> QStringList;

        #[cxx_override]
        fn data(self: &Browser, index: &QModelIndex, role: i32) -> QVariant;
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Browser) -> QHash_i32_QByteArray;
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Browser, parent: &QModelIndex) -> i32;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut Browser>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut Browser>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        fn index(self: &Browser, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Browser>,
            first: &QModelIndex,
            last: &QModelIndex,
            roles: &QVector_i32,
        );
    }

    impl cxx_qt::Threading for Browser {}
}

use crate::desktop::{self, Latest, Listing, LocalDirectory, Plugin, Reader, Settings};
use crate::{
    archive::{self, Archive, Format},
    local::{self, Conflict},
    offline,
    remote::{Connection, Remote},
    transfer,
    vfs::{Backend, Entry, Location, Progress, invalid},
};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QStringList, QVariant,
    QVector,
};
pub use ffi::{configure_icons, has_window, install_thumbnails};

use notify::{RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    pin::Pin,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant, SystemTime},
};

static SETTINGS_WRITER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

pub(crate) fn split_command(command: &str) -> Vec<String> {
    ffi::split_command(&QString::from(command.trim()))
        .iter()
        .map(ToString::to_string)
        .collect()
}
pub fn finish_background_io() {
    if let Some(writer) = SETTINGS_WRITER.lock().unwrap().take() {
        let _ = writer.join();
    }
}

const FIRST_ROLE: i32 = 256;
const ROLE_NAMES: [&str; 9] = [
    "entryName",
    "entryKind",
    "entrySize",
    "entryModified",
    "entryDirectory",
    "entrySelected",
    "entryIcon",
    "entryId",
    "entryThumbnail",
];

fn qlist(items: impl IntoIterator<Item = String>) -> QStringList {
    let mut list = QStringList::default();
    for item in items {
        list.append(QString::from(item.as_str()));
    }
    list
}

/// A local date and time like `2026-12-13 16:58`.
/// "Today, 21:28", "Yesterday, 09:12", else the short system date and time.
fn date_text(time: std::time::SystemTime) -> Option<String> {
    let secs = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(ffi::date_text(i64::try_from(secs).ok()?).to_string())
}

/// Icon name and type name of a file, looked up once per extension on the GUI thread.
fn mime(entry: &Entry) -> Option<(String, String)> {
    thread_local! {
        static TYPES: std::cell::RefCell<HashMap<String, Option<(String, String)>>> =
            Default::default();
    }
    // Names without an extension, such as Makefile, are matched as a whole.
    let probe = match desktop::extension(entry) {
        "" => entry.name.to_string_lossy().into_owned(),
        extension => format!("file.{extension}"),
    };
    TYPES.with_borrow_mut(|types| {
        types
            .entry(probe)
            .or_insert_with_key(|probe| {
                let info = ffi::mime_info(&QString::from(probe.as_str()));
                let mut parts = info.iter().map(|part| part.to_string());
                Some((parts.next()?, parts.next()?))
            })
            .clone()
    })
}

fn canceled(flag: &AtomicBool) -> io::Result<()> {
    if flag.load(Relaxed) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"))
    } else {
        Ok(())
    }
}

struct Tab {
    history: Vec<Location>,
    index: usize,
    query: String,
}

impl Tab {
    fn new(location: Location) -> Self {
        Self {
            history: vec![location],
            index: 0,
            query: String::new(),
        }
    }

    fn location(&self) -> &Location {
        &self.history[self.index]
    }
}

struct ReadJob {
    location: Location,
    query: String,
    settings: Settings,
    session: Option<Arc<Remote>>,
    refresh: bool,
    cancel: Arc<AtomicBool>,
}

type Metadata = (Option<u64>, Option<SystemTime>);
type MetadataRequest = (u64, Vec<(i32, PathBuf)>);

type ReadResult = io::Result<(Listing, Option<Arc<Remote>>)>;
type Job = Box<dyn FnOnce(&mut Progress<'_>) -> io::Result<JobResult> + Send>;

#[derive(Default)]
struct JobResult {
    message: String,
    details: Option<String>,
    devices: Option<Vec<Value>>,
    connection: Option<Connection>,
    refresh: bool,
}

impl JobResult {
    fn changed() -> Self {
        Self {
            refresh: true,
            message: "Operation complete".into(),
            ..Self::default()
        }
    }
}

#[derive(Clone)]
struct Transfer {
    files: Vec<PathBuf>,
    destination: PathBuf,
    moving: bool,
    destination_snapshot: Option<LocalDirectory>,
    origin: Option<(LocalDirectory, Vec<SelectedFile>)>,
}

#[derive(Clone)]
struct SelectedFile {
    path: PathBuf,
    inode: Option<u64>,
}

impl SelectedFile {
    fn validate(&self) -> io::Result<()> {
        let meta = fs::symlink_metadata(&self.path)?;
        if self.inode.is_some_and(|inode| inode != meta.ino()) {
            return Err(io::Error::other(
                "An item changed since it was selected. Refresh and retry.",
            ));
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct BrowserState {
    address: QString,
    status: QString,
    busy: bool,
    operation_active: bool,
    progress: f64,
    tabs: QStringList,
    tab_icons: QStringList,
    places: QString,
    current_tab: i32,
    selection_count: i32,
    selection_size: QString,
    free_space: QString,
    settings: QString,
    capabilities: QString,
    plugins: QString,
    error: QString,
    details: QString,
    preferences: Settings,
    histories: Vec<Tab>,
    listing: Option<Listing>,
    displayed: Option<Location>,
    selected: Vec<bool>,
    anchor: Option<i32>,
    sessions: HashMap<String, Arc<Remote>>,
    discovered: Vec<Plugin>,
    devices: Vec<Value>,
    reads: Option<Arc<Latest<ReadJob>>>,
    remote_reads: Option<Arc<Latest<ReadJob>>>,
    saves: Option<Arc<Latest<Settings>>>,
    read_cancel: Option<Arc<AtomicBool>>,
    operation: Option<Arc<AtomicBool>>,
    conflict: Option<Transfer>,
    /// The last extraction request, kept for a retry with a password. Never holds the password.
    extraction: Option<Extraction>,
    /// The last transfer between locations, kept to resume it after a lost connection.
    transfer: Option<PendingTransfer>,
    /// Whether the running operation belongs to `transfer`.
    transfer_finishing: bool,
    /// Remote items copied to the clipboard: the clipboard contents written for them, the
    /// connection and the paths. Used while the clipboard still holds those contents.
    remote_clipboard: Option<(QStringList, String, Vec<PathBuf>)>,
    cut: Option<(QStringList, LocalDirectory, Vec<SelectedFile>)>,
    pending_cut: Option<QStringList>,
    dirty: bool,
    metadata: HashMap<i32, Metadata>,
    wanted_metadata: Vec<i32>,
    metadata_dispatch: bool,
    metadata_revision: u64,
    metadata_worker: Option<Arc<Latest<MetadataRequest>>>,
}

impl Drop for BrowserState {
    fn drop(&mut self) {
        if let Some(flag) = &self.read_cancel {
            flag.store(true, Relaxed);
        }
        if let Some(flag) = &self.operation {
            flag.store(true, Relaxed);
        }
        if let Some(queue) = &self.reads {
            queue.close();
        }
        if let Some(queue) = &self.saves {
            queue.close();
        }
        if let Some(queue) = &self.remote_reads {
            queue.close();
        }
        if let Some(queue) = &self.metadata_worker {
            queue.close();
        }
    }
}

impl ffi::Browser {
    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            self.listing
                .as_ref()
                .map_or(0, |list| list.order.len() as i32)
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::default();
        for (index, role) in ROLE_NAMES.iter().enumerate() {
            roles.insert(FIRST_ROLE + index as i32, QByteArray::from(*role));
        }
        roles
    }

    fn row(&self, row: i32) -> Option<&Entry> {
        let list = self.listing.as_ref()?;
        list.order
            .get(usize::try_from(row).ok()?)
            .map(|&index| &list.entries[index])
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        if !index.is_valid() {
            return QVariant::default();
        }
        let row = index.row();
        let Some(entry) = self.row(row) else {
            return QVariant::default();
        };
        let q = |value: &str| QVariant::from(&QString::from(value));
        let metadata = self.metadata.get(&row);
        match role - FIRST_ROLE {
            0 | -256 => q(&entry.name.to_string_lossy()),
            1 if entry.symlink => q("Symbolic link"),
            1 if entry.directory => q("Folder"),
            1 => match mime(entry) {
                Some((_, kind)) => q(&kind),
                None => match desktop::extension(entry) {
                    "" => q("File"),
                    extension => q(&extension.to_uppercase()),
                },
            },
            2 => q(&entry
                .size
                .or_else(|| metadata.and_then(|m| m.0))
                .map(size_text)
                .unwrap_or_default()),
            3 => q(&entry
                .modified
                .or_else(|| metadata.and_then(|m| m.1))
                .and_then(date_text)
                .unwrap_or_default()),
            4 => QVariant::from(&entry.directory),
            5 => QVariant::from(&self.selected.get(row as usize).copied().unwrap_or(false)),
            6 => q(&icon(entry)),
            7 => QVariant::from(&row),
            8 if self.preferences.grid && !entry.symlink && !entry.directory => {
                match (&self.displayed, thumbnail_format(entry)) {
                    (Some(Location::Local(parent)), true) => {
                        let path = parent.join(&entry.name);
                        let modified = entry
                            .modified
                            .or_else(|| metadata.and_then(|m| m.1))
                            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                            .map_or(0, |time| time.as_secs());
                        let hex: String = path
                            .as_os_str()
                            .as_bytes()
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect();
                        q(&format!("image://thumb/{hex}/{modified}"))
                    }
                    _ => q(""),
                }
            }
            8 => q(""),
            _ => QVariant::default(),
        }
    }

    fn request_metadata(mut self: Pin<&mut Self>, row: i32) {
        if self.row(row).is_none()
            || !matches!(self.displayed, Some(Location::Local(_)))
            || self.metadata.contains_key(&row)
            || self.wanted_metadata.contains(&row)
        {
            return;
        }
        let mut state = self.as_mut().rust_mut();
        if state.wanted_metadata.len() == 256 {
            state.wanted_metadata.remove(0);
        }
        state.wanted_metadata.push(row);
        if state.metadata_dispatch {
            return;
        }
        state.metadata_dispatch = true;
        let _ = self.qt_thread().queue(|this| this.dispatch_metadata());
    }

    fn dispatch_metadata(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().metadata_dispatch = false;
        let Ok(parent) = self.local_snapshot() else {
            return;
        };
        let request = self
            .wanted_metadata
            .iter()
            .filter_map(|&row| {
                self.row(row)
                    .map(|entry| (row, parent.path.join(&entry.name)))
            })
            .collect::<Vec<_>>();
        if !request.is_empty()
            && let Some(worker) = &self.metadata_worker
        {
            worker.send((self.metadata_revision, request));
        }
    }

    fn metadata_finished(mut self: Pin<&mut Self>, revision: u64, found: Vec<(i32, Metadata)>) {
        if revision != self.metadata_revision || found.is_empty() {
            return;
        }
        let (first, last) = {
            let mut state = self.as_mut().rust_mut();
            if state.metadata.len() + found.len() > 1024 {
                state.metadata.clear();
            }
            let mut first = i32::MAX;
            let mut last = -1;
            for (row, meta) in found {
                if !state.metadata.contains_key(&row) {
                    first = first.min(row);
                    last = last.max(row);
                }
                state.metadata.insert(row, meta);
            }
            let state = &mut *state;
            state
                .wanted_metadata
                .retain(|row| !state.metadata.contains_key(row));
            (first, last)
        };
        if first <= last {
            let parent = QModelIndex::default();
            let from = self.index(first, 0, &parent);
            let to = self.index(last, 0, &parent);
            let mut roles = QVector::default();
            roles.append(FIRST_ROLE + 2);
            roles.append(FIRST_ROLE + 3);
            self.data_changed(&from, &to, &roles);
        }
    }

    fn path(&self) -> &Location {
        self.histories[self.current_tab as usize].location()
    }

    fn initialize(mut self: Pin<&mut Self>) {
        if self.reads.is_some() {
            return;
        }
        let reads: Arc<Latest<ReadJob>> = Arc::default();
        let saves: Arc<Latest<Settings>> = Arc::default();
        self.as_mut().rust_mut().reads = Some(reads.clone());
        self.as_mut().rust_mut().saves = Some(saves.clone());
        let remote_reads: Arc<Latest<ReadJob>> = Arc::default();
        self.as_mut().rust_mut().remote_reads = Some(remote_reads.clone());
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let mut reader = Reader::default();
            while let Some(job) = remote_reads.receive() {
                process_read(&mut reader, job, &qt);
            }
        });
        let metadata: Arc<Latest<MetadataRequest>> = Arc::default();
        self.as_mut().rust_mut().metadata_worker = Some(metadata.clone());
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            while let Some((revision, paths)) = metadata.receive() {
                let found = paths
                    .into_iter()
                    .map(|(row, path)| {
                        let metadata = fs::symlink_metadata(path).ok();
                        let size = metadata
                            .as_ref()
                            .filter(|meta| !meta.is_dir())
                            .map(fs::Metadata::len);
                        let modified = metadata.and_then(|meta| meta.modified().ok());
                        (row, (size, modified))
                    })
                    .collect::<Vec<_>>();
                let _ = qt.queue(move |this| this.metadata_finished(revision, found));
            }
        });
        let qt = self.qt_thread();
        let writer = std::thread::spawn(move || {
            while let Some(settings) = saves.receive() {
                if let Err(error) = desktop::save_settings(&settings) {
                    let _ = qt.queue(move |this| {
                        this.set_error(QString::from(error.to_string().as_str()))
                    });
                }
            }
        });
        *SETTINGS_WRITER.lock().unwrap() = Some(writer);
        let qt = self.qt_thread();
        let watch_qt = self.qt_thread();
        std::thread::spawn(move || {
            let preferences = desktop::load_settings();
            let discovered = desktop::plugins();
            let devices = desktop::devices();
            let start = std::env::args_os()
                .nth(1)
                .map(|arg| {
                    if let Some(arg) = arg.to_str() {
                        desktop::location(
                            arg,
                            &Location::Local(
                                std::env::current_dir().unwrap_or_else(|_| desktop::home()),
                            ),
                        )
                        .unwrap_or_else(|_| Location::Local(PathBuf::from(arg)))
                    } else {
                        Location::Local(PathBuf::from(arg))
                    }
                })
                .unwrap_or_else(|| Location::Local(desktop::home()));
            let start = match start {
                Location::Local(file) if file.is_file() => match Format::detect(&file) {
                    Some(_) => Location::Archive {
                        file,
                        path: PathBuf::new(),
                    },
                    None => Location::Local(file.parent().unwrap_or(Path::new("/")).into()),
                },
                other => other,
            };
            let _ = qt.queue(move |mut this| {
                match preferences {
                    Ok(settings) => this.as_mut().rust_mut().preferences = settings,
                    Err(error) => this
                        .as_mut()
                        .set_error(QString::from(error.to_string().as_str())),
                }
                this.as_mut().rust_mut().devices = devices;
                this.as_mut().rust_mut().discovered = discovered;
                this.as_mut().rust_mut().histories.push(Tab::new(start));
                this.as_mut().publish_preferences(false);
                this.request(false, true);
            });

            let mut reader = Reader::default();
            let queued = Arc::new(AtomicBool::new(false));
            let mut watcher =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    if event.is_ok_and(|event| {
                        !event.kind.is_access()
                            && (event.kind.is_create()
                                || event.kind.is_remove()
                                || event.kind.is_modify())
                    }) && !queued.swap(true, Relaxed)
                    {
                        let queued = queued.clone();
                        let _ = watch_qt.queue(move |mut this| {
                            queued.store(false, Relaxed);
                            if this.operation.is_none() && !this.histories.is_empty() {
                                if this.selection_count == 0 {
                                    this.request(true, false);
                                } else {
                                    this.as_mut().rust_mut().dirty = true;
                                }
                            }
                        });
                    }
                })
                .ok();
            let mut watched: Option<PathBuf> = None;
            while let Some(job) = reads.receive() {
                let wanted = match &job.location {
                    Location::Local(path) => Some(path.clone()),
                    _ => None,
                };
                if watched != wanted
                    && let Some(watcher) = watcher.as_mut()
                {
                    if let Some(old) = watched.take() {
                        let _ = watcher.unwatch(&old);
                    }
                    if let Some(path) = wanted
                        && watcher.watch(&path, RecursiveMode::NonRecursive).is_ok()
                    {
                        watched = Some(path);
                    }
                }
                process_read(&mut reader, job, &qt);
            }
        });
        self.as_mut()
            .set_status(QString::from("Starting CortexIO…"));
        self.as_mut().set_busy(true);
        self.set_progress(-1.0);
    }

    fn publish_preferences(mut self: Pin<&mut Self>, save: bool) {
        let prefs = &self.preferences;
        let view = json!({
            "grid": prefs.grid,
            "iconSize": prefs.icon_size,
            "hidden": prefs.hidden,
            "sort": prefs.sort,
            "descending": prefs.descending,
            "theme": prefs.theme,
            "language": prefs.language,
            "hiddenContextActions": prefs.hidden_context_actions,
            "extensions": prefs.extensions,
            "animations": prefs.animations,
        });
        let places = Value::Array(desktop::places(prefs, &self.devices)).to_string();
        if save && let Some(queue) = &self.saves {
            queue.send(prefs.clone());
        }
        self.as_mut()
            .set_settings(QString::from(view.to_string().as_str()));
        self.as_mut().set_places(QString::from(places.as_str()));
        self.publish_plugins();
    }

    fn publish_plugins(mut self: Pin<&mut Self>) {
        let local = matches!(self.displayed, Some(Location::Local(_)));
        let enabled = self.discovered.iter().map(|plugin| {
            let count = self.selection_count as usize;
            let paths = self.selected.iter().enumerate().filter(|(_, chosen)| **chosen)
                .filter_map(|(row, _)| self.row(row as i32)).map(|entry| Path::new(&entry.name));
            json!({"id":plugin.manifest.id,"label":plugin.manifest.label,"enabled":plugin.enabled(&self.preferences),
              "available":local && plugin.matches(paths, count),"executable":plugin.manifest.executable})
        }).collect::<Vec<_>>();
        self.as_mut()
            .set_plugins(QString::from(Value::Array(enabled).to_string().as_str()));
    }

    fn publish_location(mut self: Pin<&mut Self>) {
        let address = desktop::address(self.path());
        let tabs = qlist(self.histories.iter().map(|tab| tab_name(tab.location())));
        let tab_icons = qlist(
            self.histories
                .iter()
                .map(|tab| desktop::location_icon(tab.location()).to_string()),
        );
        let local = matches!(self.path(), Location::Local(_));
        let archive = matches!(self.path(), Location::Archive { .. });
        let remote = matches!(self.path(), Location::Remote { .. });
        let trash = matches!(self.path(), Location::Trash);
        let network = matches!(self.path(), Location::Network);
        let caps = match self.path() {
            Location::Local(_) => local::Local.capabilities(),
            Location::Remote { connection, .. } => self
                .sessions
                .get(connection)
                .map(|session| session.capabilities())
                .unwrap_or_default(),
            _ => Default::default(),
        };
        let tab = &self.histories[self.current_tab as usize];
        let back = tab.index != 0;
        let forward = tab.index + 1 < tab.history.len();
        let up = !matches!(self.path(), Location::Local(path) if path.parent().is_none());
        let caps = json!({"back":back,"forward":forward,"up":up,"local":local,"archive":archive,"remote":remote,"trash":trash,"network":network,
            "download":caps.download,"upload":caps.upload,"mkdir":caps.mkdir,"rename":caps.rename,"delete":caps.delete || trash});
        self.as_mut().set_address(QString::from(address.as_str()));
        self.as_mut().set_tabs(tabs);
        self.as_mut().set_tab_icons(tab_icons);
        self.set_capabilities(QString::from(caps.to_string().as_str()));
    }

    fn reset_rows(mut self: Pin<&mut Self>, listing: Option<Listing>) {
        let count = listing.as_ref().map_or(0, |list| list.order.len());
        // Keep the Qt reset pair balanced while replacing Rust-owned rows.
        unsafe {
            self.as_mut().begin_reset_model();
            {
                let mut state = self.as_mut().rust_mut();
                state.metadata_revision = state.metadata_revision.wrapping_add(1);
                state.metadata.clear();
                state.wanted_metadata.clear();
                state.listing = listing;
            }
            self.as_mut().rust_mut().selected = vec![false; count];
            self.as_mut().rust_mut().anchor = None;
            self.as_mut().end_reset_model();
        }
        self.as_mut().set_selection_count(0);
        self.publish_plugins();
    }

    fn request(mut self: Pin<&mut Self>, refresh: bool, clear: bool) {
        if let Some(flag) = &self.read_cancel {
            flag.store(true, Relaxed);
        }
        let location = self.path().clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let job = ReadJob {
            location: location.clone(),
            query: self.histories[self.current_tab as usize].query.clone(),
            settings: self.preferences.clone(),
            session: match &location {
                Location::Remote { connection, .. } => self.sessions.get(connection).cloned(),
                _ => None,
            },
            refresh,
            cancel: cancel.clone(),
        };
        self.as_mut().rust_mut().read_cancel = Some(cancel);
        if clear {
            self.as_mut().rust_mut().dirty = false;
            self.as_mut().rust_mut().displayed = None;
            self.as_mut().reset_rows(None);
        }
        self.as_mut().publish_location();
        if self.operation.is_none() {
            self.as_mut().set_status(QString::from("Loading folder…"));
            self.as_mut().set_progress(-1.0);
            self.as_mut().set_busy(true);
        }
        let queue = if matches!(location, Location::Remote { .. }) {
            &self.remote_reads
        } else {
            &self.reads
        };
        if let Some(queue) = queue {
            queue.send(job);
        }
    }

    fn read_finished(
        mut self: Pin<&mut Self>,
        location: Location,
        cancel: Arc<AtomicBool>,
        result: ReadResult,
    ) {
        if !self
            .read_cancel
            .as_ref()
            .is_some_and(|flag| Arc::ptr_eq(flag, &cancel))
            || cancel.load(Relaxed)
        {
            return;
        }
        self.as_mut().rust_mut().read_cancel = None;
        if self.operation.is_none() {
            self.as_mut().set_busy(false);
        }
        match result {
            Ok((listing, session)) => {
                let offline = listing.offline.clone();
                if let Location::Remote { connection, .. } = &location {
                    match (&offline, session) {
                        // A session that could not list is dead; reconnect on the next visit.
                        (Some(_), _) => {
                            self.as_mut().rust_mut().sessions.remove(connection);
                        }
                        (None, Some(session)) => {
                            self.as_mut()
                                .rust_mut()
                                .sessions
                                .insert(connection.clone(), session);
                        }
                        (None, None) => {}
                    }
                }
                self.as_mut().rust_mut().displayed = Some(location);
                let free = listing
                    .free
                    .map(|bytes| format!("{} free", size_text(bytes)))
                    .unwrap_or_default();
                self.as_mut().set_free_space(QString::from(free.as_str()));
                self.as_mut().reset_rows(Some(listing));
                crate::measure("listing-ready");
                self.as_mut().publish_location();
                if let Some((saved, reason)) = offline {
                    let when = date_text(saved).unwrap_or_default();
                    self.as_mut().set_error(QString::from(
                        format!("Offline ({reason}): this folder is shown as of {when} and cannot be changed.").as_str(),
                    ));
                }
                if self.operation.is_none() {
                    self.set_status(QString::default());
                }
            }
            Err(error) => {
                if !matches!(self.displayed, Some(ref shown) if shown == self.path()) {
                    self.as_mut().reset_rows(None);
                }
                self.as_mut()
                    .set_status(QString::from("Folder unavailable"));
                self.set_error(QString::from(error.to_string().as_str()));
            }
        }
    }

    fn go(mut self: Pin<&mut Self>, location: Location) {
        let index = self.current_tab as usize;
        self.as_mut().set_error(QString::default());
        let mut state = self.as_mut().rust_mut();
        let tab = &mut state.histories[index];
        if tab.location() != &location {
            tab.history.truncate(tab.index + 1);
            tab.history.push(location);
            tab.index += 1;
            tab.query.clear();
        }
        self.request(false, true);
    }

    fn selection_changed(mut self: Pin<&mut Self>, first: i32, last: i32, count: i32) {
        self.as_mut().set_selection_count(count);
        // Only sizes already known; stat calls would block the GUI thread.
        let mut total = Some(0u64);
        for (row, _) in self
            .selected
            .iter()
            .enumerate()
            .filter(|(_, chosen)| **chosen)
        {
            let row = row as i32;
            if let Some(entry) = self.row(row).filter(|entry| !entry.directory) {
                let size = entry
                    .size
                    .or_else(|| self.metadata.get(&row).and_then(|meta| meta.0));
                total = total.zip(size).map(|(sum, size)| sum + size);
            }
        }
        let size = total
            .filter(|&total| count > 0 && total > 0)
            .map(size_text)
            .unwrap_or_default();
        self.as_mut()
            .set_selection_size(QString::from(size.as_str()));
        if first <= last && last >= 0 {
            let parent = QModelIndex::default();
            let first = self.index(first.max(0), 0, &parent);
            let last = self.index(last, 0, &parent);
            let mut roles = QVector::default();
            roles.append(FIRST_ROLE + 5);
            self.as_mut().data_changed(&first, &last, &roles);
        }
        self.as_mut().publish_plugins();
        if count == 0 && self.dirty && self.operation.is_none() {
            self.as_mut().rust_mut().dirty = false;
            self.request(true, false);
        }
    }

    fn select_range(mut self: Pin<&mut Self>, first: i32, last: i32, add: bool) {
        let len = self.selected.len() as i32;
        if len == 0 {
            return;
        }
        let low = first.min(last).clamp(0, len - 1);
        let high = first.max(last).clamp(0, len - 1);
        let count = {
            let mut state = self.as_mut().rust_mut();
            if !add {
                state.selected.fill(false);
            }
            state.selected[low as usize..=high as usize].fill(true);
            state.selected.iter().filter(|&&item| item).count() as i32
        };
        self.selection_changed(
            if add { low } else { 0 },
            if add { high } else { len - 1 },
            count,
        );
    }

    fn select(mut self: Pin<&mut Self>, row: i32, modifiers: i32) {
        if row < 0 || row as usize >= self.selected.len() {
            return;
        }
        let ctrl = modifiers & 0x0400_0000 != 0;
        let shift = modifiers & 0x0200_0000 != 0;
        if shift {
            let anchor = self.anchor.unwrap_or(row);
            self.select_range(anchor, row, ctrl);
        } else {
            self.as_mut().rust_mut().anchor = Some(row);
            if ctrl {
                let selected = !self.selected[row as usize];
                let count = self.selection_count + if selected { 1 } else { -1 };
                self.as_mut().rust_mut().selected[row as usize] = selected;
                self.selection_changed(row, row, count);
            } else {
                self.select_range(row, row, false);
            }
        }
    }

    fn selected_names(&self) -> Vec<OsString> {
        self.selected
            .iter()
            .enumerate()
            .filter(|(_, chosen)| **chosen)
            .filter_map(|(row, _)| self.row(row as i32))
            .map(|entry| entry.name.clone())
            .collect()
    }

    fn drag_urls(&self) -> QStringList {
        let Ok(parent) = self.local_snapshot() else {
            return QStringList::default();
        };
        qlist(
            self.selected_names()
                .iter()
                .map(|name| desktop::file_url(&parent.path.join(name))),
        )
    }

    fn activate(mut self: Pin<&mut Self>, row: i32) {
        if let Err(error) = self.as_mut().activate_row(row) {
            self.set_error(QString::from(error.to_string().as_str()));
        }
    }

    fn activate_row(self: Pin<&mut Self>, row: i32) -> io::Result<()> {
        let Some(entry) = self.row(row) else {
            return Ok(());
        };
        let name = &entry.name;
        match self.path() {
            Location::Local(parent) => {
                let resolved = self
                    .local_snapshot()
                    .map(|snapshot| &snapshot.path)
                    .unwrap_or(parent);
                let file = resolved.join(name);
                if entry.directory {
                    self.go(Location::Local(file));
                } else if Format::detect(&file).is_some() {
                    self.go(Location::Archive {
                        file,
                        path: PathBuf::new(),
                    });
                } else {
                    self.run(
                        "Opening file",
                        Box::new(move |_| {
                            desktop::command(
                                Command::new("gio")
                                    .arg("open")
                                    .arg(desktop::file_url(&file)),
                            )?;
                            Ok(JobResult::default())
                        }),
                    )?;
                }
            }
            Location::Archive { file, path } if entry.directory => {
                let next = Location::Archive {
                    file: file.clone(),
                    path: path.join(name),
                };
                self.go(next);
            }
            Location::Remote { connection, path } if entry.directory => {
                let next = Location::Remote {
                    connection: connection.clone(),
                    path: path.join(name),
                };
                self.go(next);
            }
            Location::Network => {
                let next = Location::Remote {
                    connection: name.to_string_lossy().into_owned(),
                    path: PathBuf::from("/"),
                };
                self.go(next);
            }
            Location::Archive { .. } => return Err(invalid("Extract this file before opening it")),
            Location::Remote { connection, path } => {
                // Files made available offline open from their read-only copy.
                let file = offline::pinned(&self.connection(connection)?, &path.join(name))?;
                if !file.is_file() {
                    return Err(invalid(
                        "Download this file or make it available offline before opening it",
                    ));
                }
                self.run(
                    "Opening file",
                    Box::new(move |_| {
                        desktop::command(
                            Command::new("gio")
                                .arg("open")
                                .arg(desktop::file_url(&file)),
                        )?;
                        Ok(JobResult::default())
                    }),
                )?;
            }
            Location::Trash => return Err(invalid("Restore this item before opening it")),
        }
        Ok(())
    }

    fn run(mut self: Pin<&mut Self>, label: &'static str, job: Job) -> io::Result<()> {
        if self.operation.is_some() {
            return Err(invalid("Wait for the current operation to finish"));
        }
        let qt = self.qt_thread();
        let cancel = Arc::new(AtomicBool::new(false));
        self.as_mut().rust_mut().operation = Some(cancel.clone());
        self.as_mut().set_operation_active(true);
        self.as_mut().set_error(QString::default());
        self.as_mut().set_status(QString::from(label));
        self.as_mut().set_progress(-1.0);
        self.set_busy(true);
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut last_update = start;
            let mut progress = |done: u64, total: Option<u64>| {
                canceled(&cancel)?;
                if last_update.elapsed() > Duration::from_millis(150) {
                    last_update = Instant::now();
                    let speed = done as f64 / start.elapsed().as_secs_f64().max(0.001);
                    let fraction = total
                        .filter(|&value| value > 0)
                        .map_or(-1.0, |value| (done as f64 / value as f64).min(1.0));
                    let eta = total
                        .filter(|&value| value > done && speed >= 1.0)
                        .map_or_else(String::new, |value| {
                            format!(" · ~{} s left", ((value - done) as f64 / speed) as u64)
                        });
                    let status = if done == 0 {
                        label.into()
                    } else {
                        format!(
                            "{label} · {} · {}/s{eta}",
                            size_text(done),
                            size_text(speed as u64)
                        )
                    };
                    let _ = qt.queue(move |mut this| {
                        this.as_mut().set_status(QString::from(status.as_str()));
                        this.set_progress(fraction);
                    });
                }
                Ok(())
            };
            let result = job(&mut progress);
            let _ = qt.queue(move |this| this.operation_finished(result));
        });
        Ok(())
    }

    fn operation_finished(mut self: Pin<&mut Self>, result: io::Result<JobResult>) {
        self.as_mut().rust_mut().operation = None;
        self.as_mut().set_operation_active(false);
        let reading = self.read_cancel.is_some();
        self.as_mut().set_busy(reading);
        self.as_mut().set_progress(-1.0);
        let retry = result
            .as_ref()
            .is_err_and(|error| error.to_string().starts_with("Conflict:"));
        if !retry {
            let cut = self.as_mut().rust_mut().pending_cut.take();
            self.as_mut().rust_mut().conflict = None;
            if let Some(cut) = cut
                && ffi::read_clipboard() == cut
            {
                ffi::write_clipboard(&QStringList::default(), false);
            }
        }
        let password_retry = result
            .as_ref()
            .is_err_and(|error| error.to_string() == archive::PASSWORD_ERROR);
        if !password_retry {
            self.as_mut().rust_mut().extraction = None;
        }
        let resumable = result
            .as_ref()
            .is_err_and(|error| error.to_string().starts_with(transfer::RESUMABLE));
        if resumable {
            // The sessions of the interrupted transfer may be dead; reconnect on next use.
            let names = self
                .transfer
                .iter()
                .flat_map(PendingTransfer::connections)
                .collect::<Vec<_>>();
            for name in names {
                self.as_mut().rust_mut().sessions.remove(&name);
            }
        } else if self.transfer_finishing {
            self.as_mut().rust_mut().transfer = None;
        }
        self.as_mut().rust_mut().transfer_finishing = false;
        match result {
            Ok(result) => {
                if let Some(details) = result.details {
                    self.as_mut().set_details(QString::from(details.as_str()));
                }
                if let Some(devices) = result.devices {
                    self.as_mut().rust_mut().devices = devices;
                    self.as_mut().publish_preferences(false);
                }
                if let Some(connection) = result.connection {
                    let name = connection.name.clone();
                    self.as_mut().rust_mut().sessions.remove(&name);
                    let mut state = self.as_mut().rust_mut();
                    state
                        .preferences
                        .connections
                        .retain(|entry| entry.name != name);
                    state.preferences.connections.push(connection);
                    self.as_mut().publish_preferences(true);
                    self.go(Location::Remote {
                        connection: name,
                        path: PathBuf::from("/"),
                    });
                    return;
                }
                if result.refresh {
                    self.as_mut().request(true, false);
                }
                if !result.message.is_empty() {
                    self.set_status(QString::from(result.message.as_str()));
                } else if !reading {
                    self.set_status(QString::default());
                }
            }
            Err(error) => {
                self.as_mut()
                    .set_error(QString::from(error.to_string().as_str()));
                self.as_mut().set_status(QString::from(
                    if error.kind() == io::ErrorKind::Interrupted {
                        "Cancelled"
                    } else {
                        "Operation failed"
                    },
                ));
                // Earlier items may have completed before a later failure.
                // A refresh would replace the message that offers the retry.
                let message = error.to_string();
                if !message.starts_with("Conflict:") && !message.starts_with(transfer::RESUMABLE) {
                    self.request(true, false);
                }
            }
        }
    }
}

fn process_read(reader: &mut Reader, job: ReadJob, qt: &cxx_qt::CxxQtThread<ffi::Browser>) {
    let ReadJob {
        location,
        query,
        settings,
        mut session,
        refresh,
        cancel,
    } = job;
    let reconnecting = matches!(&location, Location::Remote { .. }) && session.is_none();
    let mut progress = |_, _| canceled(&cancel);
    let result = (|| {
        canceled(&cancel)?;
        if let Location::Remote { connection, .. } = &location
            && session.is_none()
        {
            let config = settings
                .connections
                .iter()
                .find(|item| &item.name == connection)
                .ok_or_else(|| invalid("Saved connection was not found"))?;
            match config.connect(&mut progress) {
                Ok(remote) => session = Some(Arc::new(remote)),
                // Credentials, certificates and settings must be fixed, not hidden behind
                // an offline copy.
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::PermissionDenied
                            | io::ErrorKind::Interrupted
                            | io::ErrorKind::InvalidData
                            | io::ErrorKind::InvalidInput
                    ) =>
                {
                    return Err(error);
                }
                Err(error) => {
                    let mut list = reader
                        .read(&location, None, &settings, &query, true, &mut progress)
                        .map_err(|_| io::Error::new(error.kind(), error.to_string()))?;
                    list.offline = list.offline.map(|(time, _)| (time, error.to_string()));
                    return Ok((list, None));
                }
            }
        }
        let list = reader.read(
            &location,
            session.as_deref(),
            &settings,
            &query,
            refresh || reconnecting,
            &mut progress,
        )?;
        Ok((list, session))
    })();
    if !cancel.load(Relaxed) {
        let _ = qt.queue(move |this| this.read_finished(location, cancel, result));
    }
}

fn tab_name(location: &Location) -> String {
    fn basename(path: &Path) -> String {
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
    match location {
        Location::Local(path) if path == &desktop::home() => "Home".into(),
        Location::Local(path) => basename(path),
        Location::Archive { file, path } => {
            if path.as_os_str().is_empty() {
                basename(file)
            } else {
                basename(path)
            }
        }
        Location::Remote { connection, path } => {
            if path == Path::new("/") {
                connection.clone()
            } else {
                basename(path)
            }
        }
        Location::Trash => "Trash".into(),
        Location::Network => "Network".into(),
    }
}

/// Whether Qt reads the file as an image; asked once, on the GUI thread.
fn thumbnail_format(entry: &Entry) -> bool {
    static FORMATS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let formats = FORMATS.get_or_init(|| {
        ffi::thumbnail_formats()
            .iter()
            .map(|format| format.to_string())
            .collect()
    });
    let extension = desktop::extension(entry).to_ascii_lowercase();
    formats.contains(&extension)
}

fn icon(entry: &Entry) -> String {
    if entry.directory {
        return "folder".into();
    }
    mime(entry).map_or_else(|| "text-x-generic".into(), |(icon, _)| icon)
}

use desktop::size_text;

impl ffi::Browser {
    fn action(mut self: Pin<&mut Self>, command: &QString, argument: &QString) {
        if let Err(error) = self
            .as_mut()
            .dispatch(&command.to_string(), &argument.to_string())
        {
            self.set_error(QString::from(error.to_string().as_str()));
        }
    }

    fn dispatch(mut self: Pin<&mut Self>, action: &str, arg: &str) -> io::Result<()> {
        if action == "init" {
            self.initialize();
            return Ok(());
        }
        if self.histories.is_empty() {
            return Ok(());
        }
        match action {
            "dismiss-error" => self.set_error(QString::default()),
            "cancel" => {
                if let Some(flag) = &self.operation {
                    flag.store(true, Relaxed);
                } else if let Some(flag) = self.as_mut().rust_mut().read_cancel.take() {
                    flag.store(true, Relaxed);
                    self.as_mut().set_status(QString::from("Cancelled"));
                    self.set_busy(false);
                }
            }
            "go" => {
                let location = desktop::location(arg, self.path())?;
                self.go(location);
            }
            "up" => {
                let next = match self.path() {
                    Location::Local(path) => path.parent().map(|path| Location::Local(path.into())),
                    Location::Archive { file, path } => {
                        if path.as_os_str().is_empty() {
                            file.parent().map(|parent| Location::Local(parent.into()))
                        } else {
                            path.parent().map(|parent| Location::Archive {
                                file: file.clone(),
                                path: parent.into(),
                            })
                        }
                    }
                    Location::Remote { connection, path } => Some(path.parent().map_or(
                        Location::Network,
                        |parent| Location::Remote {
                            connection: connection.clone(),
                            path: parent.into(),
                        },
                    )),
                    Location::Network | Location::Trash => Some(Location::Local(desktop::home())),
                };
                if let Some(next) = next {
                    self.go(next);
                }
            }
            "back" | "forward" => {
                let current = self.current_tab as usize;
                let mut state = self.as_mut().rust_mut();
                let tab = &mut state.histories[current];
                let destination = if action == "back" {
                    tab.index.saturating_sub(1)
                } else {
                    (tab.index + 1).min(tab.history.len() - 1)
                };
                if destination != tab.index {
                    tab.index = destination;
                    tab.query.clear();
                    self.as_mut().set_error(QString::default());
                    self.request(false, true);
                }
            }
            "new-tab" => {
                let next = if arg.is_empty() {
                    self.path().clone()
                } else {
                    desktop::location(arg, self.path())?
                };
                let index = self.histories.len() as i32;
                self.as_mut().rust_mut().histories.push(Tab::new(next));
                self.as_mut().set_current_tab(index);
                self.request(false, true);
            }
            "close-tab" | "switch-tab" => {
                let index = arg.parse::<usize>().map_err(io::Error::other)?;
                if index >= self.histories.len() {
                    return Ok(());
                }
                let current = self.current_tab as usize;
                let next = if action == "close-tab" {
                    if self.histories.len() == 1 {
                        return Ok(());
                    }
                    self.as_mut().rust_mut().histories.remove(index);
                    if index < current {
                        current - 1
                    } else {
                        current.min(self.histories.len() - 1)
                    }
                } else {
                    index
                };
                self.as_mut().set_current_tab(next as i32);
                self.as_mut().set_error(QString::default());
                self.request(false, true);
            }
            "refresh" => {
                self.as_mut().set_error(QString::default());
                if self.operation.is_none() {
                    self.run(
                        "Refreshing…",
                        Box::new(move |_| {
                            Ok(JobResult {
                                devices: Some(desktop::devices()),
                                refresh: true,
                                ..JobResult::default()
                            })
                        }),
                    )?;
                } else {
                    self.request(true, false);
                }
            }
            "search" => {
                let current = self.current_tab as usize;
                if self.histories[current].query != arg {
                    self.as_mut().rust_mut().histories[current].query = arg.into();
                    self.request(false, false);
                }
            }
            "toggle-grid" | "icon-size" | "sort" | "descending" | "hidden" | "theme"
            | "toggle-extensions" | "toggle-animations" | "language" => {
                let mut state = self.as_mut().rust_mut();
                let settings = &mut state.preferences;
                match action {
                    "toggle-grid" => settings.grid = !settings.grid,
                    "icon-size" => {
                        settings.icon_size = arg
                            .parse::<u32>()
                            .unwrap_or(settings.icon_size)
                            .clamp(24, 128)
                    }
                    "sort" if matches!(arg, "name" | "kind" | "size" | "modified") => {
                        settings.sort = arg.into()
                    }
                    "descending" => settings.descending = !settings.descending,
                    "hidden" => settings.hidden = !settings.hidden,
                    "toggle-extensions" => settings.extensions = !settings.extensions,
                    "toggle-animations" => settings.animations = !settings.animations,
                    "theme" if matches!(arg, "system" | "light" | "dark") => {
                        settings.theme = arg.into()
                    }
                    "language" if matches!(arg, "en" | "de" | "es") => {
                        settings.language = arg.into()
                    }
                    _ => return Err(invalid("Invalid view setting")),
                }
                self.as_mut().publish_preferences(true);
                if action == "toggle-grid" && !self.selected.is_empty() {
                    let parent = QModelIndex::default();
                    let from = self.index(0, 0, &parent);
                    let to = self.index(self.selected.len() as i32 - 1, 0, &parent);
                    let mut roles = QVector::default();
                    roles.append(FIRST_ROLE + 8);
                    self.as_mut().data_changed(&from, &to, &roles);
                }
                if matches!(action, "sort" | "descending" | "hidden") {
                    self.request(false, false);
                }
            }
            "toggle-context-item" => {
                let mut state = self.as_mut().rust_mut();
                let hidden = &mut state.preferences.hidden_context_actions;
                if let Some(index) = hidden.iter().position(|id| id == arg) {
                    hidden.remove(index);
                } else {
                    hidden.push(arg.into());
                }
                self.as_mut().publish_preferences(true);
            }
            "edit-settings" => {
                let path = desktop::settings_path()?;
                if !path.exists() {
                    desktop::save_settings(&self.preferences)?;
                }
                desktop::command(std::process::Command::new("xdg-open").arg(&path))?;
            }
            "copy-path" => {
                let text = if let Ok(folder) = self.local_snapshot() {
                    let items = self.selected_files(&folder.path)?;
                    if items.is_empty() {
                        folder.path.display().to_string()
                    } else {
                        items
                            .into_iter()
                            .map(|item| item.path.display().to_string())
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                } else {
                    desktop::address(self.path())
                };
                ffi::write_clipboard_text(&QString::from(text.as_str()));
            }
            "add-favorite" => {
                let urls: Vec<String> = serde_json::from_str(arg)
                    .unwrap_or_else(|_| vec![arg.to_string()]);
                let mut added = false;
                for raw in urls {
                    if let Ok(path) = desktop::local_path(&raw)
                        && path.is_dir()
                    {
                        let url = desktop::file_url(&path);
                        let mut state = self.as_mut().rust_mut();
                        let saved = &mut state.preferences.favorites;
                        if !saved.contains(&url) {
                            saved.push(url);
                            added = true;
                        }
                    }
                }
                if added {
                    self.as_mut().publish_preferences(true);
                }
            }
            "empty-trash" => {
                self.run(
                    "Emptying Trash",
                    Box::new(move |progress| {
                        progress(0, None)?;
                        let items = trash::os_limited::list().map_err(io::Error::other)?;
                        if !items.is_empty() {
                            trash::os_limited::purge_all(items).map_err(io::Error::other)?;
                        }
                        Ok(JobResult::changed())
                    }),
                )?;
            }
            "toggle-bookmark" => {
                let url = desktop::file_url(&self.local_snapshot()?.path);
                let mut state = self.as_mut().rust_mut();
                let saved = &mut state.preferences.favorites;
                if let Some(index) = saved.iter().position(|bookmark| bookmark == &url) {
                    saved.remove(index);
                } else {
                    saved.push(url);
                }
                self.publish_preferences(true);
            }
            "clear-selection" | "select-all" => {
                let select = action == "select-all";
                let end = self.selected.len() as i32;
                self.as_mut().rust_mut().selected.fill(select);
                self.selection_changed(0, end - 1, if select { end } else { 0 });
            }
            "copy" | "cut" if matches!(self.displayed, Some(Location::Remote { .. })) => {
                if action == "cut" {
                    return Err(invalid(
                        "Moving from network locations is not supported; copy instead",
                    ));
                }
                let Some(Location::Remote { connection, path }) = self.displayed.clone() else {
                    unreachable!()
                };
                let paths = self
                    .selected_names()
                    .iter()
                    .map(|name| path.join(name))
                    .collect::<Vec<_>>();
                if paths.is_empty() {
                    return Ok(());
                }
                let addresses = qlist(paths.iter().map(|path| {
                    desktop::address(&Location::Remote {
                        connection: connection.clone(),
                        path: path.clone(),
                    })
                }));
                ffi::write_clipboard(&addresses, false);
                self.as_mut().rust_mut().remote_clipboard =
                    Some((ffi::read_clipboard(), connection, paths));
                self.set_status(QString::from("Copied to clipboard"));
            }
            "paste"
                if !matches!(self.path(), Location::Local(_))
                    || self.clipboard_remote().is_some() =>
            {
                self.paste_between_locations()?;
            }
            "copy" | "cut" => {
                if self.selection_count > 0 && matches!(self.displayed, Some(Location::Local(_))) {
                    let urls = self.drag_urls();
                    let moving = action == "cut";
                    ffi::write_clipboard(&urls, moving);
                    self.as_mut().rust_mut().cut = if moving {
                        let parent = self.local_snapshot()?.clone();
                        Some((
                            ffi::read_clipboard(),
                            parent.clone(),
                            self.selected_files(&parent.path)?,
                        ))
                    } else {
                        None
                    };
                    let text = if action == "cut" {
                        "Cut to clipboard"
                    } else {
                        "Copied to clipboard"
                    };
                    self.set_status(QString::from(text));
                }
            }
            "drop" if matches!(self.path(), Location::Remote { .. }) => {
                let drop: DropPayload = decode(arg)?;
                if drop.moving {
                    return Err(invalid(
                        "Moving into network locations is not supported; copy instead",
                    ));
                }
                let sources = drop
                    .urls
                    .iter()
                    .map(|url| local_url(url))
                    .collect::<io::Result<Vec<_>>>()?;
                let Location::Remote { connection, path } = self.path().clone() else {
                    unreachable!()
                };
                let destination = self
                    .row(drop.target)
                    .filter(|entry| entry.directory)
                    .map_or_else(|| path.clone(), |entry| path.join(&entry.name));
                let to = Endpoint::Remote(self.connection(&connection)?);
                self.as_mut().start_transfer(PendingTransfer {
                    from: Endpoint::Local,
                    to,
                    sources,
                    destination,
                    state: Arc::default(),
                })?;
            }
            "paste" | "paste-skip" | "paste-keep" | "drop" => {
                let snapshot = self.local_snapshot()?.clone();
                let parent = &snapshot.path;
                let (transfer, policy, clipboard) = match action {
                    "paste" => {
                        let clipboard = ffi::read_clipboard();
                        let moving = clipboard
                            .iter()
                            .next()
                            .is_some_and(|text| text.to_string() == "cut");
                        let files = clipboard
                            .iter()
                            .skip(1)
                            .map(|url| local_url(&url.to_string()))
                            .collect::<io::Result<Vec<_>>>()?;
                        let origin = self
                            .cut
                            .as_ref()
                            .filter(|(expected, _, _)| moving && expected == &clipboard)
                            .map(|(_, parent, selected)| (parent.clone(), selected.clone()));
                        (
                            Transfer {
                                files,
                                destination: parent.clone(),
                                moving,
                                destination_snapshot: Some(snapshot.clone()),
                                origin,
                            },
                            Conflict::Stop,
                            moving.then_some(clipboard),
                        )
                    }
                    "drop" => {
                        let drop: DropPayload = decode(arg)?;
                        let files = drop
                            .urls
                            .iter()
                            .map(|url| local_url(url))
                            .collect::<io::Result<Vec<_>>>()?;
                        let destination = self
                            .row(drop.target)
                            .filter(|entry| entry.directory)
                            .map_or_else(|| parent.clone(), |entry| parent.join(&entry.name));
                        let origin = if drop.moving
                            && self
                                .selected_names()
                                .iter()
                                .map(|name| parent.join(name))
                                .eq(files.iter().cloned())
                        {
                            Some((snapshot.clone(), self.selected_files(parent)?))
                        } else {
                            None
                        };
                        (
                            Transfer {
                                files,
                                destination,
                                moving: drop.moving,
                                destination_snapshot: Some(snapshot.clone()),
                                origin,
                            },
                            Conflict::Stop,
                            None,
                        )
                    }
                    _ => {
                        let transfer = self
                            .conflict
                            .clone()
                            .ok_or_else(|| invalid("No transfer to retry"))?;
                        (
                            transfer,
                            if action == "paste-keep" {
                                Conflict::KeepBoth
                            } else {
                                Conflict::Skip
                            },
                            None,
                        )
                    }
                };
                if transfer.files.is_empty() {
                    return Err(invalid("The clipboard has no local files"));
                }
                if self.operation.is_some() {
                    return Err(invalid("Wait for the current operation to finish"));
                }
                {
                    let mut state = self.as_mut().rust_mut();
                    state.conflict = Some(transfer.clone());
                    if matches!(action, "paste" | "drop") {
                        state.pending_cut = clipboard;
                    }
                }
                self.run(
                    if transfer.moving {
                        "Moving files"
                    } else {
                        "Copying files"
                    },
                    Box::new(move |progress| {
                        if let Some(folder) = &transfer.destination_snapshot {
                            folder.validate()?;
                        }
                        if let Some((folder, items)) = &transfer.origin {
                            folder.validate()?;
                            for item in items {
                                item.validate()?;
                            }
                        }
                        local::transfer(
                            &transfer.files,
                            &transfer.destination,
                            transfer.moving,
                            policy,
                            progress,
                        )?;
                        Ok(JobResult::changed())
                    }),
                )?;
            }
            "save-connection" => {
                #[derive(Deserialize)]
                struct Form {
                    #[serde(flatten)]
                    connection: Connection,
                    #[serde(default)]
                    password: String,
                }
                let Form {
                    connection,
                    password,
                } = decode(arg)?;
                let connection = connection.normalize()?;
                if connection.name.trim().is_empty()
                    || connection.name.contains('/')
                    || connection.name.chars().any(char::is_control)
                {
                    return Err(invalid(
                        "Choose a connection name without slashes or control characters",
                    ));
                }
                connection.validate()?;
                self.run(
                    "Saving connection",
                    Box::new(move |progress| {
                        progress(0, None)?;
                        if !password.is_empty() {
                            connection.set_password(&password)?;
                        }
                        Ok(JobResult {
                            connection: Some(connection),
                            ..JobResult::default()
                        })
                    }),
                )?;
            }
            "disconnect" | "forget-connection" => {
                let location = if arg.is_empty() {
                    self.path().clone()
                } else {
                    desktop::location(arg, self.path())?
                };
                if let Location::Remote { connection, .. } = location {
                    self.as_mut().rust_mut().sessions.remove(&connection);
                    if action == "forget-connection" {
                        if let Ok(config) = self.connection(&connection) {
                            // The keyring entry is keyed by endpoint and username.
                            let shared = self.preferences.connections.iter().any(|entry| {
                                entry.name != config.name
                                    && entry.endpoint == config.endpoint
                                    && entry.username == config.username
                            });
                            // Saved listings and offline copies belong to the connection; they
                            // can be large, so they are removed off the GUI thread.
                            self.as_mut().run(
                                "Removing offline copies",
                                Box::new(move |_| {
                                    if !shared {
                                        config.clear_password()?;
                                    }
                                    offline::forget(&config)?;
                                    Ok(JobResult::default())
                                }),
                            )?;
                        }
                        self.as_mut()
                            .rust_mut()
                            .preferences
                            .connections
                            .retain(|entry| entry.name != connection);
                        self.as_mut().publish_preferences(true);
                    }
                    if matches!(self.path(), Location::Remote { connection: active, .. } if active == &connection)
                    {
                        self.go(Location::Network);
                    } else if matches!(self.path(), Location::Network) {
                        self.request(true, false);
                    }
                }
            }
            "plugin-enable" | "plugin-disable" => {
                let plugin = self
                    .discovered
                    .iter()
                    .find(|plugin| plugin.manifest.id == arg)
                    .ok_or_else(|| invalid("Plugin is unavailable"))?;
                let fingerprint = plugin.fingerprint.clone();
                let mut state = self.as_mut().rust_mut();
                if action == "plugin-enable" {
                    state.preferences.approved.insert(arg.into(), fingerprint);
                } else {
                    state.preferences.approved.remove(arg);
                }
                self.publish_preferences(true);
            }
            "mount" | "unmount" => {
                if !self.devices.iter().any(|device| {
                    device["device"].as_str() == Some(arg.strip_prefix("mount:").unwrap_or(arg))
                }) {
                    return Err(invalid("Choose a detected storage device"));
                }
                let device = arg.to_owned();
                let operation = if action == "mount" {
                    "mount"
                } else {
                    "unmount"
                };
                self.run(
                    "Updating storage device",
                    Box::new(move |progress| {
                        progress(0, None)?;
                        desktop::volume(operation, &device)?;
                        Ok(JobResult {
                            devices: Some(desktop::devices()),
                            ..JobResult::changed()
                        })
                    }),
                )?;
            }
            "transfer-resume" => {
                let pending = self
                    .transfer
                    .clone()
                    .ok_or_else(|| invalid("No transfer to resume"))?;
                self.start_transfer(pending)?;
            }
            "transfer-discard" => {
                let pending = self
                    .transfer
                    .clone()
                    .ok_or_else(|| invalid("No transfer to discard"))?;
                if self.operation.is_some() {
                    return Err(invalid("Wait for the current operation to finish"));
                }
                // The record stays until the cleanup succeeds, so it can be retried.
                self.as_mut().rust_mut().transfer_finishing = true;
                self.run(
                    "Removing partial files",
                    Box::new(move |progress| {
                        let to = pending.to.connect(progress).map_err(|error| {
                            io::Error::new(error.kind(), format!("{} {error}", transfer::RESUMABLE))
                        })?;
                        let mut state = pending
                            .state
                            .lock()
                            .map_err(|_| invalid("Transfer state is unavailable"))?;
                        transfer::discard(side(&to), &mut state);
                        Ok(JobResult::changed())
                    }),
                )?;
            }
            "extract-password" => {
                let extraction = self
                    .extraction
                    .clone()
                    .ok_or_else(|| invalid("No extraction to retry"))?;
                self.extract(extraction, arg.into())?;
            }
            _ => self.dispatch_files(action, arg)?,
        }
        Ok(())
    }

    fn start_transfer(mut self: Pin<&mut Self>, pending: PendingTransfer) -> io::Result<()> {
        if self.operation.is_some() {
            return Err(invalid("Wait for the current operation to finish"));
        }
        self.as_mut().rust_mut().transfer = Some(pending.clone());
        self.as_mut().rust_mut().transfer_finishing = true;
        self.run(
            "Transferring files",
            Box::new(move |progress| {
                let connected: io::Result<_> = (|| {
                    Ok((
                        pending.from.connect(progress)?,
                        pending.to.connect(progress)?,
                    ))
                })();
                let (from, to) = connected.map_err(|error| {
                    if error.kind() == io::ErrorKind::Interrupted {
                        return error;
                    }
                    // Keep the parts of an earlier attempt until the server is reachable.
                    io::Error::new(error.kind(), format!("{} {error}", transfer::RESUMABLE))
                })?;
                let mut state = pending
                    .state
                    .lock()
                    .map_err(|_| invalid("Transfer state is unavailable"))?;
                transfer::copy(
                    side(&from),
                    side(&to),
                    &pending.sources,
                    &pending.destination,
                    &mut state,
                    progress,
                )?;
                Ok(JobResult {
                    message: "Transfer complete".into(),
                    ..JobResult::changed()
                })
            }),
        )
    }

    /// The remote items on the clipboard, if it still holds what CortexIO wrote for them.
    fn clipboard_remote(&self) -> Option<(String, Vec<PathBuf>)> {
        let (written, connection, paths) = self.remote_clipboard.as_ref()?;
        (written == &ffi::read_clipboard()).then(|| (connection.clone(), paths.clone()))
    }

    /// Paste where a remote location is the source or the destination.
    fn paste_between_locations(self: Pin<&mut Self>) -> io::Result<()> {
        let (from, sources) = match self.clipboard_remote() {
            Some((connection, paths)) => (Endpoint::Remote(self.connection(&connection)?), paths),
            None => {
                let clipboard = ffi::read_clipboard();
                if clipboard
                    .iter()
                    .next()
                    .is_some_and(|text| text.to_string() == "cut")
                {
                    return Err(invalid(
                        "Moving into network locations is not supported; copy instead",
                    ));
                }
                let files = clipboard
                    .iter()
                    .skip(1)
                    .map(|url| local_url(&url.to_string()))
                    .collect::<io::Result<Vec<_>>>()?;
                (Endpoint::Local, files)
            }
        };
        if sources.is_empty() {
            return Err(invalid("The clipboard has no files"));
        }
        let (to, destination) = match self.path().clone() {
            Location::Local(_) => (Endpoint::Local, self.local_snapshot()?.path.clone()),
            Location::Remote { connection, path } => {
                (Endpoint::Remote(self.connection(&connection)?), path)
            }
            _ => return Err(invalid("Paste into a local folder or a network location")),
        };
        self.start_transfer(PendingTransfer {
            from,
            to,
            sources,
            destination,
            state: Arc::default(),
        })
    }

    fn connection(&self, name: &str) -> io::Result<Connection> {
        self.preferences
            .connections
            .iter()
            .find(|item| item.name == name)
            .cloned()
            .ok_or_else(|| invalid("Saved connection was not found"))
    }

    fn extract(
        mut self: Pin<&mut Self>,
        extraction: Extraction,
        password: String,
    ) -> io::Result<()> {
        if self.operation.is_some() {
            return Err(invalid("Wait for the current operation to finish"));
        }
        self.as_mut().rust_mut().extraction = Some(extraction.clone());
        self.run(
            "Extracting archive",
            Box::new(move |progress| {
                let password = (!password.is_empty()).then_some(password.as_str());
                let mut target = PathBuf::new();
                for file in extraction.files {
                    target = match &extraction.target {
                        Some(named) => named.clone(),
                        None => {
                            let parent = file.parent().unwrap_or(Path::new("/"));
                            let stem = Format::stem(&file)
                                .ok_or_else(|| invalid("Select archive files"))?;
                            free_name(parent, stem)?
                        }
                    };
                    Archive { file }.extract(&extraction.members, &target, password, progress)?;
                }
                Ok(JobResult {
                    message: format!("Extracted to {}", target.display()),
                    ..JobResult::changed()
                })
            }),
        )
    }

    fn dispatch_files(self: Pin<&mut Self>, action: &str, arg: &str) -> io::Result<()> {
        match self.path().clone() {
            Location::Local(_) => self.local_action(action, arg),
            Location::Archive { file, path } => {
                let archive = Archive { file: file.clone() };
                let selected = if action == "extract" {
                    let names = self.selected_names();
                    if names.is_empty() {
                        return Err(invalid("Select archive entries first"));
                    }
                    names.iter().map(|name| path.join(name)).collect()
                } else {
                    vec![]
                };
                match action {
                    "extract" | "extract-all" => {
                        let ArchiveOptions {
                            path: arg,
                            password,
                        } = archive_options(arg)?;
                        if arg.is_empty() {
                            return Err(invalid("Choose a new extraction folder"));
                        }
                        let target = desktop::local_path(&arg)?;
                        let target = if target.is_absolute() {
                            target
                        } else {
                            file.parent().unwrap_or(Path::new("/")).join(target)
                        };
                        let extraction = Extraction {
                            files: vec![file.clone()],
                            members: selected,
                            target: Some(target),
                        };
                        self.extract(extraction, password)
                    }
                    "verify" => self.run(
                        "Verifying archive",
                        Box::new(move |progress| {
                            archive.verify(progress)?;
                            Ok(JobResult {
                                message: "Archive integrity check completed".into(),
                                ..JobResult::default()
                            })
                        }),
                    ),
                    "properties" => self.entry_details(),
                    _ => Err(invalid("This action is unavailable inside archives")),
                }
            }
            Location::Remote { connection, path } => {
                self.remote_action(action, arg, &connection, path)
            }
            Location::Trash => {
                let listing = self
                    .listing
                    .as_ref()
                    .ok_or_else(|| invalid("Trash is loading"))?;
                let items: Vec<_> = self
                    .selected
                    .iter()
                    .zip(&listing.order)
                    .filter(|(selected, _)| **selected)
                    .filter_map(|(_, index)| listing.trash.get(*index).cloned())
                    .collect();
                if items.is_empty() {
                    return Err(invalid("Select items in the Trash"));
                }
                if action == "properties" {
                    let paths = items
                        .iter()
                        .map(|item| item.original_path().display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.set_details(QString::from(paths.as_str()));
                    return Ok(());
                }
                let restore = match action {
                    "restore" => true,
                    "delete" => false,
                    _ => return Err(invalid("This action is unavailable in Trash")),
                };
                self.run(
                    if restore {
                        "Restoring from Trash"
                    } else {
                        "Emptying selected Trash items"
                    },
                    Box::new(move |progress| {
                        progress(0, None)?;
                        if restore {
                            trash::os_limited::restore_all(items)
                        } else {
                            trash::os_limited::purge_all(items)
                        }
                        .map_err(io::Error::other)?;
                        Ok(JobResult::changed())
                    }),
                )
            }
            Location::Network => Err(invalid("Open a saved connection first")),
        }
    }

    fn entry_details(self: Pin<&mut Self>) -> io::Result<()> {
        let detail = self
            .selected
            .iter()
            .enumerate()
            .filter(|(_, chosen)| **chosen)
            .take(100)
            .filter_map(|(row, _)| self.row(row as i32))
            .map(|entry| {
                format!(
                    "{} · {}",
                    entry.name.to_string_lossy(),
                    if entry.directory {
                        "Folder".into()
                    } else {
                        entry.size.map_or_else(|| "File".into(), size_text)
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.set_details(QString::from(detail.as_str()));
        Ok(())
    }

    fn local_snapshot(&self) -> io::Result<&LocalDirectory> {
        if self.displayed.as_ref() != Some(self.path()) {
            return Err(invalid("Wait for the local directory to load"));
        }
        self.listing
            .as_ref()
            .and_then(|list| list.local.as_ref())
            .ok_or_else(|| invalid("Choose a local directory"))
    }

    fn selected_files(&self, parent: &Path) -> io::Result<Vec<SelectedFile>> {
        self.selected
            .iter()
            .enumerate()
            .filter(|(_, chosen)| **chosen)
            .filter_map(|(row, _)| self.row(row as i32))
            .map(|entry| {
                Ok(SelectedFile {
                    path: local::child(parent, &entry.name)?,
                    inode: entry.inode,
                })
            })
            .collect()
    }

    fn local_action(mut self: Pin<&mut Self>, action: &str, arg: &str) -> io::Result<()> {
        let folder = self.local_snapshot()?.clone();
        let parent = folder.path.clone();
        let items = self.selected_files(&parent)?;
        let paths = items
            .iter()
            .map(|file| file.path.clone())
            .collect::<Vec<_>>();
        let one = || -> io::Result<PathBuf> {
            if let [path] = paths.as_slice() {
                Ok(path.clone())
            } else {
                Err(invalid("Select one item"))
            }
        };
        match action {
            "mkdir" | "touch" => {
                let path = local::child(&parent, OsStr::new(arg))?;
                let directory = action == "mkdir";
                self.run(
                    "Creating item",
                    Box::new(move |_| {
                        folder.validate()?;
                        if directory {
                            local::Local.mkdir(&path)?;
                        } else {
                            local::touch(&path)?;
                        }
                        Ok(JobResult::changed())
                    }),
                )
            }
            "rename" => {
                let from = one()?;
                let to = local::child(&parent, OsStr::new(arg))?;
                if from == to {
                    return Ok(());
                }
                self.run(
                    "Renaming item",
                    Box::new(move |_| {
                        folder.validate()?;
                        items[0].validate()?;
                        local::Local.rename(&from, &to)?;
                        Ok(JobResult::changed())
                    }),
                )
            }
            "trash" | "delete" => {
                if paths.is_empty() {
                    return Err(invalid("Select items first"));
                }
                let trash = action == "trash";
                self.run(
                    if trash {
                        "Moving to Trash"
                    } else {
                        "Deleting items"
                    },
                    Box::new(move |progress| {
                        for item in items {
                            progress(0, None)?;
                            folder.validate()?;
                            item.validate()?;
                            if trash {
                                trash::delete(&item.path).map_err(io::Error::other)?;
                            } else {
                                local::remove_checked(&item.path, item.inode, progress)?;
                            }
                        }
                        Ok(JobResult::changed())
                    }),
                )
            }
            "properties" => {
                self.as_mut()
                    .set_details(QString::from("Reading properties…"));
                self.run(
                    "Reading properties",
                    Box::new(move |progress| {
                        let perms_text = |m: u32| -> String {
                            let mut s = String::with_capacity(9);
                            for shift in [6, 3, 0] {
                                let bits = (m >> shift) & 0o7;
                                s.push(if bits & 4 != 0 { 'r' } else { '-' });
                                s.push(if bits & 2 != 0 { 'w' } else { '-' });
                                s.push(if bits & 1 != 0 { 'x' } else { '-' });
                            }
                            format!("{s} ({:04o})", m & 0o7777)
                        };
                        if let [path] = paths.as_slice() {
                            let meta = fs::symlink_metadata(path)?;
                            let mut total_bytes = meta.len();
                            let mut item_count: Option<usize> = None;
                            if meta.is_dir() {
                                let mut stack = vec![path.clone()];
                                let mut count = 0usize;
                                let mut bytes = 0u64;
                                while let Some(dir) = stack.pop() {
                                    progress(0, None)?;
                                    if let Ok(entries) = fs::read_dir(&dir) {
                                        for entry in entries.flatten() {
                                            count += 1;
                                            if let Ok(m) = fs::symlink_metadata(entry.path()) {
                                                if m.is_dir() && !m.is_symlink() {
                                                    stack.push(entry.path());
                                                } else {
                                                    bytes = bytes.saturating_add(m.len());
                                                }
                                            }
                                            if count >= 20_000 {
                                                break;
                                            }
                                        }
                                    }
                                    if count >= 20_000 {
                                        break;
                                    }
                                }
                                total_bytes = bytes;
                                item_count = Some(count);
                            }
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            let location = path
                                .parent()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default();
                            let kind = if meta.is_symlink() {
                                "Symbolic link"
                            } else if meta.is_dir() {
                                "Folder"
                            } else {
                                "File"
                            };
                            let target = if meta.is_symlink() {
                                fs::read_link(path).ok().map(|p| p.display().to_string())
                            } else {
                                None
                            };
                            let mode = meta.mode() & 0o7777;
                            let info = json!({
                                "single": true,
                                "name": name,
                                "kind": kind,
                                "path": path.display().to_string(),
                                "location": location,
                                "size": size_text(total_bytes),
                                "bytes": total_bytes,
                                "items": item_count,
                                "mode": mode,
                                "permissions": perms_text(mode),
                                "owner": format!("UID {} · GID {}", meta.uid(), meta.gid()),
                                "modified": meta.modified().ok().and_then(date_text),
                                "accessed": meta.accessed().ok().and_then(date_text),
                                "created": meta.created().ok().and_then(date_text),
                                "target": target,
                            });
                            return Ok(JobResult {
                                details: Some(info.to_string()),
                                ..JobResult::default()
                            });
                        }
                        let mut total_bytes = 0u64;
                        let mut details = Vec::new();
                        for path in paths.iter().take(100) {
                            progress(0, None)?;
                            let meta = fs::symlink_metadata(path)?;
                            total_bytes = total_bytes.saturating_add(meta.len());
                            details.push(format!(
                                "{}  ({})",
                                path.file_name().unwrap_or(path.as_os_str()).to_string_lossy(),
                                size_text(meta.len()),
                            ));
                        }
                        if paths.len() > 100 {
                            details.push(format!("{} additional items", paths.len() - 100));
                        }
                        let summary = format!(
                            "{} items selected · {}\n\n{}",
                            paths.len(),
                            size_text(total_bytes),
                            details.join("\n")
                        );
                        Ok(JobResult {
                            details: Some(summary),
                            ..JobResult::default()
                        })
                    }),
                )
            }
            "chmod" => {
                let path = one()?;
                let mode = u32::from_str_radix(arg.trim(), 8)
                    .map_err(|_| invalid("Enter an octal mode such as 0755"))?;
                if mode > 0o7777 {
                    return Err(invalid("Permission mode must be between 0000 and 7777"));
                }
                self.run(
                    "Changing permissions",
                    Box::new(move |_| {
                        folder.validate()?;
                        items[0].validate()?;
                        local::chmod(&path, mode)?;
                        Ok(JobResult::changed())
                    }),
                )
            }
            "open-with" => {
                let executable = arg.to_owned();
                if executable.is_empty() || paths.is_empty() {
                    return Err(invalid("Choose an executable and at least one file"));
                }
                self.run(
                    "Launching application",
                    Box::new(move |_| {
                        let mut child = Command::new(executable).args(paths).spawn()?;
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                        Ok(JobResult::default())
                    }),
                )
            }
            "terminal" => self.run(
                "Opening terminal",
                Box::new(move |_| {
                    desktop::terminal(&parent)?;
                    Ok(JobResult::default())
                }),
            ),
            "create-archive" => {
                if paths.is_empty() {
                    return Err(invalid("Select source files or folders"));
                }
                #[derive(Deserialize)]
                struct Options {
                    path: String,
                    level: u32,
                    #[serde(default)]
                    password: String,
                }
                let Options {
                    path,
                    level,
                    password,
                } = if arg.starts_with('{') {
                    serde_json::from_str(arg).map_err(|_| invalid("Invalid archive options"))?
                } else {
                    Options {
                        path: arg.into(),
                        level: 6,
                        password: String::new(),
                    }
                };
                let path = desktop::local_path(&path)?;
                let target = if path.is_absolute() {
                    path
                } else {
                    parent.join(path)
                };
                self.run(
                    "Creating archive",
                    Box::new(move |progress| {
                        let password = (!password.is_empty()).then_some(password.as_str());
                        archive::create(&target, &paths, level, password, progress)?;
                        Ok(JobResult::changed())
                    }),
                )
            }
            "extract-archive" => {
                let ArchiveOptions { path, password } = archive_options(arg)?;
                if paths.is_empty() || paths.iter().any(|path| Format::detect(path).is_none()) {
                    return Err(invalid("Select archive files"));
                }
                if !path.is_empty() && paths.len() > 1 {
                    return Err(invalid("Extract one archive at a time into a named folder"));
                }
                let target = if path.is_empty() {
                    None
                } else {
                    let path = desktop::local_path(&path)?;
                    Some(if path.is_absolute() {
                        path
                    } else {
                        parent.join(path)
                    })
                };
                let extraction = Extraction {
                    files: paths,
                    members: vec![],
                    target,
                };
                self.extract(extraction, password)
            }
            "plugin-run" => {
                let plugin = self
                    .discovered
                    .iter()
                    .find(|plugin| plugin.manifest.id == arg && plugin.enabled(&self.preferences))
                    .ok_or_else(|| invalid("Approve the plugin before running it"))?;
                if !plugin.matches(paths.iter().map(PathBuf::as_path), paths.len()) {
                    return Err(invalid("The selection does not match the plugin"));
                }
                let plugin = Plugin {
                    manifest: plugin.manifest.clone(),
                    fingerprint: plugin.fingerprint.clone(),
                };
                self.run(
                    "Running plugin",
                    Box::new(move |progress| {
                        let message = plugin.run(&paths, progress)?;
                        Ok(JobResult {
                            message,
                            ..JobResult::default()
                        })
                    }),
                )
            }
            _ => Err(invalid("This action is unavailable in local folders")),
        }
    }

    fn remote_action(
        self: Pin<&mut Self>,
        action: &str,
        arg: &str,
        connection: &str,
        parent: PathBuf,
    ) -> io::Result<()> {
        let session = self.sessions.get(connection).cloned();
        let connected = || {
            session
                .clone()
                .ok_or_else(|| invalid("Connect before modifying remote files"))
        };
        let paths = self
            .selected_names()
            .iter()
            .map(|name| local::child(&parent, name))
            .collect::<io::Result<Vec<_>>>()?;
        match action {
            "properties" => self.entry_details(),
            "mkdir" => {
                let remote = connected()?;
                let target = local::child(&parent, OsStr::new(arg))?;
                self.run(
                    "Creating remote folder",
                    Box::new(move |_| {
                        Backend::mkdir(remote.as_ref(), &target)?;
                        Ok(JobResult::changed())
                    }),
                )
            }
            "rename" => {
                let remote = connected()?;
                let [source] = paths.as_slice() else {
                    return Err(invalid("Select one remote item"));
                };
                let source = source.clone();
                let target = local::child(&parent, OsStr::new(arg))?;
                if source == target {
                    return Ok(());
                }
                self.run(
                    "Renaming remote item",
                    Box::new(move |_| {
                        Backend::rename(remote.as_ref(), &source, &target)?;
                        Ok(JobResult::changed())
                    }),
                )
            }
            "delete" => {
                let remote = connected()?;
                if paths.is_empty() {
                    return Err(invalid("Select remote items first"));
                }
                self.run(
                    "Deleting remote items",
                    Box::new(move |progress| {
                        for path in paths {
                            progress(0, None)?;
                            Backend::delete(remote.as_ref(), &path, progress)?;
                        }
                        Ok(JobResult::changed())
                    }),
                )
            }
            "upload" => {
                let urls: Vec<String> = decode(arg)?;
                let sources = urls
                    .iter()
                    .map(|url| local_url(url))
                    .collect::<io::Result<Vec<_>>>()?;
                let pending = PendingTransfer {
                    from: Endpoint::Local,
                    to: Endpoint::Remote(self.connection(connection)?),
                    sources,
                    destination: parent,
                    state: Arc::default(),
                };
                self.start_transfer(pending)
            }
            "download" => {
                if paths.is_empty() {
                    return Err(invalid("Select remote files first"));
                }
                let pending = PendingTransfer {
                    from: Endpoint::Remote(self.connection(connection)?),
                    to: Endpoint::Local,
                    sources: paths,
                    destination: desktop::local_path(arg)?,
                    state: Arc::default(),
                };
                self.start_transfer(pending)
            }
            "pin-offline" => {
                if paths.is_empty() {
                    return Err(invalid("Select remote items first"));
                }
                let config = self.connection(connection)?;
                self.run(
                    "Making available offline",
                    Box::new(move |progress| {
                        let remote = config.connect(progress)?;
                        let mut made = Vec::new();
                        let result = (|| {
                            let mut used = offline::pinned_size(&config)?;
                            for path in &paths {
                                let target = offline::pinned(&config, path)?;
                                // Making an item available again replaces its earlier copy.
                                used -= offline::remove(&target)?;
                                let folder = target.parent().expect("offline folder");
                                fs::create_dir_all(folder)?;
                                made.push(target.clone());
                                let mut state = transfer::State::default();
                                let copied = transfer::copy(
                                    transfer::Side::Remote(&remote),
                                    transfer::Side::Local,
                                    std::slice::from_ref(path),
                                    folder,
                                    &mut state,
                                    &mut |done, total| {
                                        if used + done > offline::PINNED_LIMIT {
                                            return Err(io::Error::other(
                                                "Offline copies of this connection would exceed 10 GiB",
                                            ));
                                        }
                                        progress(done, total)
                                    },
                                );
                                if let Err(error) = copied {
                                    // A pin is not resumable; drop what it wrote.
                                    transfer::discard(transfer::Side::Local, &mut state);
                                    let message = error.to_string();
                                    let message = message
                                        .strip_prefix(transfer::RESUMABLE)
                                        .unwrap_or(&message)
                                        .trim_start();
                                    return Err(io::Error::new(error.kind(), message));
                                }
                                used += offline::seal(&target)?;
                            }
                            Ok(())
                        })();
                        if let Err(error) = result {
                            for target in made {
                                let _ = offline::remove(&target);
                            }
                            return Err(error);
                        }
                        Ok(JobResult {
                            message: "Available offline".into(),
                            ..JobResult::default()
                        })
                    }),
                )
            }
            "unpin-offline" => {
                if paths.is_empty() {
                    return Err(invalid("Select remote items first"));
                }
                let config = self.connection(connection)?;
                self.run(
                    "Removing offline copies",
                    Box::new(move |_| {
                        for path in paths {
                            offline::remove(&offline::pinned(&config, &path)?)?;
                        }
                        Ok(JobResult {
                            message: "Offline copies removed".into(),
                            ..JobResult::default()
                        })
                    }),
                )
            }
            _ => Err(invalid("This action is unavailable on remote connections")),
        }
    }
}

/// One end of a transfer; remote ends connect anew for each attempt.
#[derive(Clone)]
enum Endpoint {
    Local,
    Remote(Connection),
}

impl Endpoint {
    fn connect(&self, progress: &mut Progress<'_>) -> io::Result<Option<Remote>> {
        match self {
            Endpoint::Local => Ok(None),
            Endpoint::Remote(connection) => connection.connect(progress).map(Some),
        }
    }
}

fn side(remote: &Option<Remote>) -> transfer::Side<'_> {
    remote
        .as_ref()
        .map_or(transfer::Side::Local, transfer::Side::Remote)
}

#[derive(Deserialize)]
struct DropPayload {
    urls: Vec<String>,
    target: i32,
    #[serde(rename = "move")]
    moving: bool,
}

#[derive(Clone)]
struct PendingTransfer {
    from: Endpoint,
    to: Endpoint,
    sources: Vec<PathBuf>,
    destination: PathBuf,
    state: Arc<Mutex<transfer::State>>,
}

impl PendingTransfer {
    fn connections(&self) -> impl Iterator<Item = String> + '_ {
        [&self.from, &self.to]
            .into_iter()
            .filter_map(|end| match end {
                Endpoint::Remote(connection) => Some(connection.name.clone()),
                Endpoint::Local => None,
            })
    }
}

#[derive(Clone)]
struct Extraction {
    files: Vec<PathBuf>,
    /// Members to extract; empty extracts everything.
    members: Vec<PathBuf>,
    /// The new destination; by default each archive gets a free folder next to it.
    target: Option<PathBuf>,
}

#[derive(Deserialize)]
struct ArchiveOptions {
    #[serde(default)]
    path: String,
    #[serde(default)]
    password: String,
}

/// Accepts a plain destination or JSON with an optional password. Parse errors never echo
/// the input, which may contain the password.
fn archive_options(arg: &str) -> io::Result<ArchiveOptions> {
    if !arg.starts_with('{') {
        return Ok(ArchiveOptions {
            path: arg.into(),
            password: String::new(),
        });
    }
    serde_json::from_str(arg).map_err(|_| invalid("Invalid archive options"))
}

/// The first of `stem`, `stem (2)`, … that does not exist yet in `parent`.
fn free_name(parent: &Path, stem: &OsStr) -> io::Result<PathBuf> {
    (1..100)
        .map(|number| {
            let mut name = stem.to_os_string();
            if number > 1 {
                name.push(format!(" ({number})"));
            }
            parent.join(name)
        })
        .find(|path| {
            fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Archive destination already exists",
            )
        })
}

fn decode<T: serde::de::DeserializeOwned>(data: &str) -> io::Result<T> {
    serde_json::from_str(data).map_err(|error| invalid(error.to_string()))
}

fn local_url(input: &str) -> io::Result<PathBuf> {
    if !input.starts_with("file:") {
        return Err(invalid("Only local file URLs are supported"));
    }
    desktop::local_path(input)
}
