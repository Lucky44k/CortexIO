use crate::{
    remote::Connection,
    vfs::{Location, invalid},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use url::Url;

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub grid: bool,
    #[serde(rename = "iconSize")]
    pub icon_size: u32,
    pub hidden: bool,
    pub sort: String,
    pub descending: bool,
    pub theme: String,
    pub language: String,
    pub favorites: Vec<String>,
    pub connections: Vec<Connection>,
    pub approved: BTreeMap<String, String>,
    #[serde(rename = "hiddenContextActions")]
    pub hidden_context_actions: Vec<String>,
    pub extensions: bool,
    pub animations: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            grid: false,
            icon_size: 64,
            hidden: false,
            sort: "name".into(),
            descending: false,
            theme: "system".into(),
            language: "en".into(),
            favorites: vec![],
            connections: vec![],
            approved: BTreeMap::new(),
            hidden_context_actions: vec![],
            extensions: true,
            animations: true,
        }
    }
}

pub fn settings_path() -> io::Result<PathBuf> {
    Ok(dirs::config_dir()
        .ok_or_else(|| io::Error::other("XDG configuration directory is unavailable"))?
        .join("cortexio/settings.json"))
}

pub fn load_settings() -> io::Result<Settings> {
    match fs::read(settings_path()?) {
        Ok(data) => serde_json::from_slice(&data).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(error),
    }
}

pub fn save_settings(settings: &Settings) -> io::Result<()> {
    let path = settings_path()?;
    let parent = path.parent().expect("settings parent");
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut temporary, settings)?;
    temporary.flush()?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

pub fn file_url(path: &Path) -> String {
    Url::from_file_path(path)
        .map(String::from)
        .unwrap_or_default()
}

pub fn local_path(input: &str) -> io::Result<PathBuf> {
    if input.starts_with("file:") {
        return Url::parse(input)
            .ok()
            .and_then(|url| url.to_file_path().ok())
            .ok_or_else(|| invalid("Invalid local file URL"));
    }
    if let Some(subpath) = input.strip_prefix("~/") {
        Ok(home().join(subpath))
    } else {
        Ok(PathBuf::from(input))
    }
}

fn place(label: &str, path: &Path, icon: &str, group: &str) -> Value {
    json!({ "label": label, "address": display_path(path), "icon": icon, "group": group })
}

fn special_folders() -> Vec<(&'static str, PathBuf, &'static str)> {
    let mut folders = vec![("Home", home(), "user-home")];
    for (name, path, icon) in [
        ("Desktop", dirs::desktop_dir(), "user-desktop"),
        ("Documents", dirs::document_dir(), "folder-documents"),
        ("Downloads", dirs::download_dir(), "folder-download"),
        ("Pictures", dirs::picture_dir(), "folder-pictures"),
        ("Music", dirs::audio_dir(), "folder-music"),
        ("Videos", dirs::video_dir(), "folder-videos"),
    ] {
        if let Some(path) = path {
            folders.push((name, path, icon));
        }
    }
    folders
}

pub fn location_icon(location: &Location) -> &'static str {
    match location {
        Location::Local(path) => special_folders()
            .into_iter()
            .find(|(_, folder, _)| folder == path)
            .map_or("folder", |(_, _, icon)| icon),
        Location::Archive { .. } => "package-x-generic",
        Location::Remote { .. } => "network-server",
        Location::Trash => "user-trash",
        Location::Network => "network-workgroup",
    }
}

pub fn places(settings: &Settings, devices: &[Value]) -> Vec<Value> {
    let mut places = special_folders()
        .into_iter()
        .map(|(name, path, icon)| place(name, &path, icon, "Places"))
        .collect::<Vec<_>>();
    for url in &settings.favorites {
        if let Ok(path) = local_path(url) {
            let title = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            places.push(place(&title, &path, "folder-bookmark", "Favorites"));
        }
    }
    places.extend(devices.iter().cloned());
    places.push(json!({"label":"Trash","address":"trash:/","icon":"user-trash","group":"Places"}));
    places.push(json!({"label":"Network","address":"network:/","icon":"network-workgroup","group":"Network"}));
    places.extend(settings.connections.iter().map(|connection| {
        json!({"label":connection.name,"address":format!("network:/{}/", connection.name),"icon":"network-server","group":"Network"})
    }));
    places
}

pub fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let exponent = ((bytes.ilog2() / 10) as usize).min(4);
    format!(
        "{:.1} {}",
        bytes as f64 / (1024_f64.powi(exponent as i32)),
        ["B", "KiB", "MiB", "GiB", "TiB"][exponent]
    )
}

pub fn devices() -> Vec<Value> {
    let Ok(data) = Command::new("lsblk")
        .args([
            "--json",
            "--list",
            "--bytes",
            "--output",
            "PATH,TYPE,FSTYPE,LABEL,MOUNTPOINTS,SIZE,FSSIZE,FSUSED",
        ])
        .output()
    else {
        return vec![];
    };
    let Ok(devices) = serde_json::from_slice::<Value>(&data.stdout) else {
        return vec![];
    };
    devices["blockdevices"].as_array().into_iter().flatten().filter_map(|device| {
        let path = device["path"].as_str()?;
        let fs = device["fstype"].as_str()?;
        let mountpoints = device["mountpoints"].as_array();
            let mount = mountpoints.and_then(|mountpoints| {
                mountpoints.iter().filter_map(Value::as_str)
                    .min_by_key(|path| path.len())
            });
        if matches!(fs, "swap" | "crypto_LUKS" | "LVM2_member") || device["type"] == "loop" {
            return None;
        }
        let size = device["fssize"].as_u64().or_else(|| device["size"].as_u64());
        // Named like Dolphin and Explorer rather than by mount point.
        let label = match (device["label"].as_str().filter(|label| !label.is_empty()), mount) {
            (Some(label), _) => label.to_owned(),
            (None, Some("/")) => "System".into(),
            (None, Some("/boot" | "/efi" | "/boot/efi")) => "Boot".into(),
            (None, _) => size.map_or_else(|| path.to_owned(), |size| format!("{} Drive", size_text(size))),
        };
        let used = device["fsused"].as_u64().zip(device["fssize"].as_u64()).filter(|(_, total)| *total > 0);
        let detail = match (used, mount) {
            (Some((used, total)), Some(mount)) => format!("{} of {} used · {path} at {mount}", size_text(used), size_text(total)),
            (_, Some(mount)) => format!("{path} at {mount}"),
            _ => path.to_owned(),
        };
        let address = mount.map(|dir| display_path(Path::new(dir))).unwrap_or_else(|| format!("mount:{path}"));
        let mut place = json!({"label": label,"address":address,"device":path,"mounted":mount.is_some(),"icon":"drive-harddisk","group":"Devices","detail":detail});
        if let Some((used, total)) = used {
            place["usage"] = json!(used as f64 / total as f64);
        }
        Some(place)
    }).collect()
}

pub fn host_command(program: &str) -> Command {
    if Path::new("/.flatpak-info").exists() {
        let mut command = Command::new("flatpak-spawn");
        command.args(["--host", program]);
        command
    } else {
        Command::new(program)
    }
}

pub fn volume(action: &str, device: &str) -> io::Result<()> {
    let path = device.strip_prefix("mount:").unwrap_or(device);
    if !path.starts_with("/dev/") {
        return Err(invalid("Choose a device from the sidebar"));
    }
    let mut cmd = host_command("udisksctl");
    cmd.args([action, "--block-device", path]);
    command(&mut cmd)
}

pub fn command(command: &mut Command) -> io::Result<()> {
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let summary: String = stderr.trim().chars().take(2048).collect();
    if summary.is_empty() {
        Err(io::Error::other(format!(
            "{:?} exited with {}",
            command.get_program(),
            output.status
        )))
    } else {
        Err(io::Error::other(summary))
    }
}

pub fn terminal(path: &Path) -> io::Result<()> {
    // Resolve programs on the host. A successful flatpak-spawn process start says
    // nothing about whether the requested executable exists outside the sandbox.
    let output = host_command("sh")
        .args([
            "-c",
            r#"
            case ":$XDG_CURRENT_DESKTOP:" in
                *:KDE:*)
                    if command -v kreadconfig6 >/dev/null; then
                        kreadconfig6 --file kdeglobals --group General --key TerminalApplication
                    elif command -v kreadconfig5 >/dev/null; then
                        kreadconfig5 --file kdeglobals --group General --key TerminalApplication
                    fi ;;
            esac
        "#,
        ])
        .output()?;
    let configured = if output.status.success() {
        crate::browser::split_command(&String::from_utf8_lossy(&output.stdout))
    } else {
        Vec::new()
    };

    let program = configured.first().map_or("", String::as_str);
    let output = host_command("sh")
        .args(["-c", r#"
            if [ -n "$1" ] && command -v -- "$1" >/dev/null; then
                printf '%s\n' "$1"
                exit 0
            fi
            if command -v xdg-terminal-exec >/dev/null &&
                xdg-terminal-exec --print-id >/dev/null 2>&1; then
                printf '%s\n' xdg-terminal-exec
                exit 0
            fi
            for terminal in x-terminal-emulator konsole kgx gnome-terminal xfce4-terminal kitty foot alacritty xterm; do
                if command -v "$terminal" >/dev/null; then
                    printf '%s\n' "$terminal"
                    exit 0
                fi
            done
            exit 1
        "#, "cortexio-terminal", program])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No supported terminal application is installed",
        ));
    }
    let name = String::from_utf8_lossy(&output.stdout);
    let name = name.trim();
    let mut cmd = if Path::new("/.flatpak-info").exists() {
        let mut command = Command::new("flatpak-spawn");
        let mut directory = OsString::from("--directory=");
        directory.push(path);
        command.arg("--host").arg(directory).arg(name);
        command
    } else {
        let mut command = Command::new(name);
        command.current_dir(path);
        command
    };
    if name == program {
        cmd.args(&configured[1..]);
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[derive(Clone, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub label: String,
    pub executable: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default = "one")]
    pub min_selection: usize,
    pub max_selection: Option<usize>,
}

fn one() -> usize {
    1
}

pub struct Plugin {
    pub manifest: Manifest,
    pub fingerprint: String,
}

pub fn plugins() -> Vec<Plugin> {
    let mut roots = vec![PathBuf::from("/usr/share/cortexio/plugins")];
    if let Some(config) = dirs::config_dir() {
        roots.push(config.join("cortexio/plugins"));
    }
    let mut found = BTreeMap::new();
    for root in roots {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension() != Some(OsStr::new("json"))
                || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            let mut data = Vec::new();
            if fs::File::open(&path)
                .and_then(|file| file.take(65_537).read_to_end(&mut data))
                .is_err()
                || data.len() > 65_536
            {
                continue;
            }
            if let Ok(manifest) = serde_json::from_slice::<Manifest>(&data)
                && !manifest.id.is_empty()
                && manifest.min_selection > 0
                && Path::new(&manifest.executable).is_absolute()
            {
                found.insert(
                    manifest.id.clone(),
                    Plugin {
                        manifest,
                        fingerprint: format!("{:x}", Sha256::digest(&data)),
                    },
                );
            }
        }
    }
    found.into_values().collect()
}

impl Plugin {
    pub fn enabled(&self, settings: &Settings) -> bool {
        settings.approved.get(&self.manifest.id) == Some(&self.fingerprint)
    }

    pub fn matches<'a>(&self, paths: impl IntoIterator<Item = &'a Path>, count: usize) -> bool {
        let m = &self.manifest;
        count >= m.min_selection
            && m.max_selection.is_none_or(|max| count <= max)
            && (m.extensions.is_empty()
                || paths.into_iter().all(|path| {
                    path.extension().and_then(OsStr::to_str).is_some_and(|ext| {
                        m.extensions
                            .iter()
                            .any(|filter| filter.eq_ignore_ascii_case(ext))
                    })
                }))
    }

    pub fn run(
        &self,
        selection: &[PathBuf],
        progress: &mut crate::vfs::Progress<'_>,
    ) -> io::Result<String> {
        let mut output = tempfile::tempfile()?;
        let mut child = Command::new(&self.manifest.executable)
            .args(self.manifest.arguments.iter().map(OsString::from))
            .args(selection)
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output.try_clone()?)
            .spawn()?;
        let status = loop {
            if let Err(error) = progress(0, None) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            if output.metadata()?.len() > 1024 * 1024 {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other("Plugin output exceeded 1 MiB"));
            }
            if let Some(status) = child.try_wait()? {
                break status;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        use std::io::Seek;
        output.rewind()?;
        let mut data = Vec::new();
        output.take(8192).read_to_end(&mut data)?;
        let summary = format!(
            "{} · {status}\n{}",
            self.manifest.label,
            String::from_utf8_lossy(&data)
        );
        if status.success() {
            Ok(summary)
        } else {
            Err(io::Error::other(summary))
        }
    }
}

use crate::{
    cache::Cache,
    local,
    remote::Remote,
    vfs::{Backend, Entry, Progress},
};
use std::{
    cmp::Ordering,
    os::unix::fs::MetadataExt,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime},
};

pub struct Latest<T> {
    slot: Mutex<(Option<T>, bool)>,
    changed: Condvar,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self {
            slot: Mutex::default(),
            changed: Condvar::new(),
        }
    }
}

impl<T> Latest<T> {
    pub fn send(&self, value: T) {
        self.slot.lock().unwrap().0 = Some(value);
        self.changed.notify_one();
    }

    pub fn receive(&self) -> Option<T> {
        let state = self.slot.lock().unwrap();
        let mut state = self
            .changed
            .wait_while(state, |(item, closed)| item.is_none() && !*closed)
            .unwrap();
        state.0.take()
    }

    pub fn close(&self) {
        self.slot.lock().unwrap().1 = true;
        self.changed.notify_one();
    }
}

pub struct Listing {
    pub local: Option<LocalDirectory>,
    pub entries: Arc<Vec<Entry>>,
    pub order: Vec<usize>,
    pub trash: Vec<trash::TrashItem>,
    /// When the remote server was unreachable: the time the shown listing was saved and why
    /// the server could not be used.
    pub offline: Option<(SystemTime, String)>,
    /// Bytes available to the user on the filesystem of a local folder.
    pub free: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LocalDirectory {
    pub path: PathBuf,
    device: u64,
    inode: u64,
}

impl LocalDirectory {
    fn open(path: &Path) -> io::Result<Self> {
        let path = path.canonicalize()?;
        let attributes = fs::metadata(&path)?;
        if !attributes.is_dir() {
            return Err(invalid("The address is not a directory"));
        }
        Ok(Self {
            path,
            device: attributes.dev(),
            inode: attributes.ino(),
        })
    }

    pub fn validate(&self) -> io::Result<()> {
        let actual = Self::open(&self.path)?;
        if actual == *self {
            Ok(())
        } else {
            Err(io::Error::other("Directory changed, refresh and retry"))
        }
    }
}

/// The folder modification time changes with its names, so a name listing stays valid.
type ListingKey = (Location, bool, Option<LocalDirectory>, Option<SystemTime>);

#[derive(Clone, PartialEq, Eq, Hash)]
struct ArchiveKey {
    path: PathBuf,
    device: u64,
    inode: u64,
    length: u64,
    modified: Option<SystemTime>,
}

impl ArchiveKey {
    fn read(path: &Path) -> io::Result<Self> {
        let m = fs::metadata(path)?;
        Ok(Self {
            path: path.into(),
            device: m.dev(),
            inode: m.ino(),
            length: m.len(),
            modified: m.modified().ok(),
        })
    }
}

impl ArchiveKey {
    /// Everything that must match for a saved index to describe this archive.
    fn identity(&self) -> Vec<u8> {
        let path = self.path.as_os_str().as_encoded_bytes();
        let modified = self
            .modified
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(u128::MAX, |time| time.as_nanos());
        let mut identity = b"cortexio archive index 1\n".to_vec();
        for number in [self.device, self.inode, self.length] {
            identity.extend_from_slice(&number.to_le_bytes());
        }
        identity.extend_from_slice(&modified.to_le_bytes());
        identity.extend_from_slice(&(path.len() as u32).to_le_bytes());
        identity.extend_from_slice(path);
        identity
    }

    fn saved(&self) -> Option<PathBuf> {
        let name = format!(
            "{:x}.index",
            Sha256::digest(self.path.as_os_str().as_encoded_bytes())
        );
        Some(dirs::cache_dir()?.join("cortexio/archives").join(name))
    }

    /// A saved index, or `None` when it is missing, stale or unreadable.
    fn load(&self) -> Option<crate::archive::Index> {
        let file = self.saved()?;
        let data = fs::read(&file).ok()?;
        let index =
            crate::archive::Index::decode(data.strip_prefix(self.identity().as_slice())?).ok()?;
        // The modification time orders the store for pruning.
        let _ = fs::File::options()
            .write(true)
            .open(&file)
            .and_then(|file| file.set_modified(SystemTime::now()));
        Some(index)
    }

    fn save(&self, index: &crate::archive::Index) -> io::Result<()> {
        use std::os::unix::fs::DirBuilderExt;
        let file = self
            .saved()
            .ok_or_else(|| io::Error::other("XDG cache directory is unavailable"))?;
        let folder = file.parent().expect("index folder");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let mut stage = tempfile::NamedTempFile::new_in(folder)?;
        stage.write_all(&self.identity())?;
        stage.write_all(&index.encode())?;
        stage.persist(&file).map_err(|error| error.error)?;
        prune(folder, INDEX_STORE_BYTES)
    }
}

/// Remove the least recently used saved indexes beyond `limit` bytes.
fn prune(folder: &Path, limit: u64) -> io::Result<()> {
    let mut saved = Vec::new();
    for item in fs::read_dir(folder)? {
        let item = item?;
        let metadata = item.metadata()?;
        if item.path().extension() == Some(OsStr::new("index")) && metadata.is_file() {
            saved.push((metadata.modified()?, metadata.len(), item.path()));
        }
    }
    let mut total: u64 = saved.iter().map(|(_, size, _)| size).sum();
    saved.sort();
    for (_, size, path) in saved {
        if total <= limit {
            break;
        }
        fs::remove_file(path)?;
        total -= size;
    }
    Ok(())
}

const INDEX_STORE_BYTES: u64 = 64 * 1024 * 1024;
const MIB: usize = 1024 * 1024;
/// Listings whose sizes or dates may change without touching the folder, and remote ones.
const SHORT_LIFETIME: Duration = Duration::from_secs(6);
/// Name listings keyed by folder modification time, and archives keyed by file identity.
const LONG_LIFETIME: Duration = Duration::from_secs(600);

pub struct Reader {
    cache: Cache<ListingKey, Vec<Entry>>,
    archives: Cache<ArchiveKey, crate::archive::Index>,
    archive_budget: usize,
    adapted: Option<Instant>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            cache: Cache::new(16 * MIB),
            archives: Cache::new(12 * MIB),
            archive_budget: 12 * MIB,
            adapted: None,
        }
    }
}

/// Total and available memory in bytes.
fn memory() -> Option<(u64, u64)> {
    let info = fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| {
        info.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| {
                rest.trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .map(|kib| kib * 1024)
    };
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

/// A cache budget of 1/256 of the available memory within `low..=high`, and `low` while less
/// than a tenth of the memory is available.
fn budget(memory: (u64, u64), low: usize, high: usize) -> usize {
    let (total, available) = memory;
    if available < total / 10 {
        return low;
    }
    usize::try_from(available / 256)
        .unwrap_or(high)
        .clamp(low, high)
}

impl Reader {
    #[allow(clippy::too_many_arguments)]
    pub fn read(
        &mut self,
        location: &Location,
        remote: Option<&Remote>,
        settings: &Settings,
        query: &str,
        refresh: bool,
        progress: &mut Progress<'_>,
    ) -> io::Result<Listing> {
        // Other folders stay valid through their modification time or short lifetime, and
        // archives through their identity.
        if refresh {
            self.cache.retain(|key| &key.0 != location);
        }
        if self
            .adapted
            .is_none_or(|time| time.elapsed() > Duration::from_secs(5))
            && let Some(memory) = memory()
        {
            self.adapted = Some(Instant::now());
            self.cache.set_limit(budget(memory, 4 * MIB, 64 * MIB));
            self.archive_budget = budget(memory, 4 * MIB, 32 * MIB);
            self.archives.set_limit(self.archive_budget);
        }
        let metadata = matches!(settings.sort.as_str(), "size" | "modified");
        let local = match location {
            Location::Local(path) => Some(LocalDirectory::open(path)?),
            _ => None,
        };
        let modified = local
            .as_ref()
            .and_then(|folder| fs::metadata(&folder.path).ok()?.modified().ok());
        let lifetime = if modified.is_some() && !metadata {
            LONG_LIFETIME
        } else {
            SHORT_LIFETIME
        };
        let key = (location.clone(), metadata, local.clone(), modified);
        let mut trashed = Vec::new();
        let mut offline = None;
        let entries = if let Some(entries) = self
            .cache
            .get(&key)
            .filter(|_| remote.is_some() || !matches!(location, Location::Remote { .. }))
        {
            entries
        } else {
            let entries = match location {
                Location::Local(_) => local::list(
                    &local.as_ref().expect("local folder").path,
                    metadata,
                    progress,
                )?,
                Location::Archive { file, path } => {
                    let key = ArchiveKey::read(file)?;
                    if let Some(index) = self.archives.get(&key) {
                        index.list(path)?
                    } else if let Some(index) = key.load() {
                        let listing = index.list(path)?;
                        let weight = index.weight();
                        self.archives
                            .insert(key, Arc::new(index), weight, LONG_LIFETIME);
                        listing
                    } else {
                        let archive = crate::archive::Archive { file: file.clone() };
                        let (listing, index) =
                            archive.list_indexed(path, self.archive_budget, progress)?;
                        if let Some(index) = index
                            && ArchiveKey::read(file)? == key
                        {
                            // The saved copy is a convenience; a failed save is no error.
                            let _ = key.save(&index);
                            let weight = index.weight();
                            self.archives
                                .insert(key, Arc::new(index), weight, LONG_LIFETIME);
                        }
                        listing
                    }
                }
                Location::Remote { connection, path } => {
                    let saved = settings
                        .connections
                        .iter()
                        .find(|item| &item.name == connection);
                    match (remote, saved) {
                        (Some(remote), saved) => match (remote.list(path, progress), saved) {
                            (Ok(entries), saved) => {
                                if let Some(saved) = saved {
                                    // Offline copies are a convenience; a failed save is no error.
                                    let _ = crate::offline::save_listing(saved, path, &entries);
                                }
                                entries
                            }
                            // The connection dropped after it was made; show the saved copy.
                            (Err(error), Some(saved))
                                if crate::transfer::is_network(&error)
                                    || error.kind() == io::ErrorKind::ConnectionRefused =>
                            {
                                let reason = error.to_string();
                                let (time, entries) =
                                    crate::offline::saved_listing(saved, path)?.ok_or(error)?;
                                offline = Some((time, reason));
                                entries
                            }
                            (Err(error), _) => return Err(error),
                        },
                        (None, Some(saved)) => {
                            let (time, entries) = crate::offline::saved_listing(saved, path)?
                                .ok_or_else(|| invalid("This folder was not visited online yet"))?;
                            offline = Some((time, String::new()));
                            entries
                        }
                        (None, None) => return Err(invalid("Connect before browsing")),
                    }
                }
                Location::Network => settings
                    .connections
                    .iter()
                    .map(|connection| Entry {
                        inode: None,
                        name: OsString::from(&connection.name),
                        directory: true,
                        symlink: false,
                        size: None,
                        modified: None,
                    })
                    .collect(),
                Location::Trash => {
                    trashed = trash::os_limited::list().map_err(io::Error::other)?;
                    trashed
                        .iter()
                        .map(|item| Entry {
                            inode: None,
                            name: item.name.clone(),
                            directory: false,
                            symlink: false,
                            size: None,
                            modified: u64::try_from(item.time_deleted).ok().and_then(|secs| {
                                SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(secs))
                            }),
                        })
                        .collect()
                }
            };
            let entries = Arc::new(entries);
            if offline.is_none()
                && !matches!(
                    location,
                    Location::Network | Location::Trash | Location::Archive { .. }
                )
            {
                let weight = entries.capacity() * std::mem::size_of::<Entry>()
                    + entries
                        .iter()
                        .map(|entry| entry.name.capacity())
                        .sum::<usize>();
                self.cache.insert(key, entries.clone(), weight, lifetime);
            }
            entries
        };
        let query = query.to_lowercase();
        let mut order = Vec::with_capacity(entries.len());
        let mut sort_keys = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if index % 256 == 0 {
                progress(index as u64, None)?;
            }
            if !settings.hidden
                && !matches!(location, Location::Trash)
                && entry.name.as_encoded_bytes().starts_with(b".")
            {
                sort_keys.push(String::new());
                continue;
            }
            let name = entry.name.to_string_lossy().to_lowercase();
            if query.is_empty() || name.contains(&query) {
                order.push(index);
            }
            sort_keys.push(name);
        }
        order.sort_unstable_by(|&a, &b| {
            let x = &entries[a];
            let y = &entries[b];
            y.directory.cmp(&x.directory).then_with(|| {
                let order = match settings.sort.as_str() {
                    "size" => x.size.cmp(&y.size),
                    "modified" => x.modified.cmp(&y.modified),
                    "kind" => extension(x).cmp(extension(y)),
                    _ => Ordering::Equal,
                }
                .then_with(|| sort_keys[a].cmp(&sort_keys[b]))
                .then_with(|| x.name.cmp(&y.name));
                if settings.descending {
                    order.reverse()
                } else {
                    order
                }
            })
        });
        progress(0, None)?;
        let free = local.as_ref().and_then(|folder| {
            let stats = rustix::fs::statvfs(&folder.path).ok()?;
            Some(stats.f_bavail.saturating_mul(stats.f_frsize))
        });
        Ok(Listing {
            local,
            entries,
            order,
            trash: trashed,
            offline,
            free,
        })
    }
}

pub fn extension(entry: &Entry) -> &str {
    Path::new(&entry.name)
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or("")
}

fn display_path(path: &Path) -> String {
    path.to_str().map_or_else(|| file_url(path), str::to_owned)
}

pub fn address(location: &Location) -> String {
    match location {
        Location::Local(path) => display_path(path),
        Location::Archive { file, path } => {
            let file = file_url(file);
            let path = file_url(&Path::new("/").join(path));
            format!(
                "archive:{}!{}",
                file.trim_start_matches("file://").replace('!', "%21"),
                path.trim_start_matches("file://").replace('!', "%21")
            )
        }
        Location::Remote { connection, path } => format!("network:/{connection}{}", path.display()),
        Location::Trash => "trash:/".into(),
        Location::Network => "network:/".into(),
    }
}

pub fn location(input: &str, current: &Location) -> io::Result<Location> {
    if input == "trash:/" || input == "trash:" {
        return Ok(Location::Trash);
    }
    if let Some(input) = input.strip_prefix("network:/") {
        let (connection, path) = input.split_once('/').unwrap_or((input, ""));
        if connection.is_empty() {
            return Ok(Location::Network);
        }
        return Ok(Location::Remote {
            connection: connection.into(),
            path: Path::new("/").join(path.trim_start_matches('/')),
        });
    }
    if let Some(input) = input.strip_prefix("archive:")
        && let Some((file, path)) = input.rsplit_once("!/")
    {
        return Ok(Location::Archive {
            file: local_path(&format!("file://{file}"))?,
            path: local_path(&format!("file:///{path}"))?
                .strip_prefix("/")
                .unwrap_or(Path::new(""))
                .into(),
        });
    }
    let path = local_path(input)?;
    if path.is_absolute() {
        Ok(Location::Local(path))
    } else if let Location::Local(parent) = current {
        Ok(Location::Local(parent.join(path)))
    } else {
        Err(invalid("Enter a filesystem address"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn address_round_trips_native_archive_components() {
        let path = PathBuf::from("folder!/child");
        let archive = Location::Archive {
            file: PathBuf::from("/tmp/file!").join(OsString::from_vec(b"archive\xff.zip".to_vec())),
            path,
        };
        let address = address(&archive);
        assert_eq!(location(&address, &Location::Network).unwrap(), archive);
    }

    #[test]
    fn cached_name_listings_follow_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let location = Location::Local(folder.path().into());
        let mut reader = Reader::default();
        let mut read = || {
            reader
                .read(
                    &location,
                    None,
                    &Settings::default(),
                    "",
                    false,
                    &mut |_, _| Ok(()),
                )
                .unwrap()
                .entries
                .len()
        };
        assert_eq!(read(), 0);
        fs::write(folder.path().join("new"), "").unwrap();
        assert_eq!(read(), 1);
    }

    #[test]
    fn external_action_failure_is_returned_to_caller() {
        let plugin = Plugin {
            manifest: serde_json::from_value(json!({
                "id":"test", "label":"test", "executable":"/usr/bin/false"
            }))
            .unwrap(),
            fingerprint: "test".into(),
        };
        let result = plugin.run(&[PathBuf::from("/tmp/current file")], &mut |_, _| Ok(()));
        assert!(result.unwrap_err().to_string().contains("exit status"));
    }
}
