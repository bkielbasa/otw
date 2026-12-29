//! A drive's registry as a whole: loaded from and saved to its file, seeded, its shared subtrees published between processes, and a new user's keys.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where Windows keeps its User Account Control settings.
const UAC_POLICIES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System";

impl Registry {
    pub(super) fn load(file: PathBuf) -> Self {
        let mut registry = Self {
            file,
            root: Key::default(),
            handles: HashMap::new(),
            next_handle: 0x0C00_0010,
            dirty: false,
            saved: Instant::now(),
            shared_dirty: false,
            synced: 0,
            transactions: Transactions::default(),
        };
        registry.synced = file_generation(&registry.file);
        match std::fs::read(&registry.file) {
            Ok(text) => registry.root = parse(&String::from_utf8_lossy(&text)),
            Err(_) => {
                registry.seed();
                registry.dirty = true;
            }
        }
        // The keys every Windows has: COM servers register under
        // HKEY_CLASSES_ROOT\CLSID, Interface and TypeLib, opening them for
        // KEY_CREATE_SUB_KEY first (VLC's axvlc.dll gives up with
        // SELFREG_E_CLASS when CLSID is not there, #591).
        for root in [
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Interface",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\TypeLib",
            "HKEY_USERS\\.DEFAULT",
        ] {
            registry.root.create(&split(root));
        }
        registry.seed_nt();
        registry.seed_watched_keys();
        registry.seed_time_zone();
        registry
    }

    /// What Windows 10 keeps about itself, for programs told they run on
    /// it (installers read the version here); hidden from Windows 95
    /// programs (see `hidden_from`).
    pub(super) fn seed_nt(&mut self) {
        let current = split(NT_CURRENT_VERSION);
        self.root.create(&current);
        let key = self.root.find_mut(&current).expect("created");
        for (name, value) in [
            ("CurrentVersion", "6.3"),
            ("CurrentBuild", "19045"),
            ("CurrentBuildNumber", "19045"),
            ("ProductName", "Windows 10 Pro"),
            ("EditionID", "Professional"),
            ("InstallationType", "Client"),
            ("DisplayVersion", "22H2"),
            ("ReleaseId", "2009"),
            ("SystemRoot", "C:\\WINDOWS"),
            ("RegisteredOwner", "OTW"),
        ] {
            key.set_value(name, REG_SZ, sz(value.as_bytes()));
        }
        for (name, value) in [("CurrentMajorVersionNumber", 10u32), ("CurrentMinorVersionNumber", 0), ("UBR", 0)] {
            key.set_value(name, REG_DWORD, value.to_le_bytes().to_vec());
        }
        // 64-bit Windows' program files folders (#483): its own, and a
        // 32-bit program's (in the 32-bit view, `wow64_view`); what a
        // drive has stays.
        for (path, values) in [
            (
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion",
                &[
                    ("ProgramFilesDir", "C:\\Program Files"),
                    ("CommonFilesDir", "C:\\Program Files\\Common Files"),
                    ("ProgramFilesDir (x86)", "C:\\Program Files (x86)"),
                    ("CommonFilesDir (x86)", "C:\\Program Files (x86)\\Common Files"),
                    ("ProgramW6432Dir", "C:\\Program Files"),
                    ("CommonW6432Dir", "C:\\Program Files\\Common Files"),
                ][..],
            ),
            (
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion",
                &[
                    ("ProgramFilesDir", "C:\\Program Files (x86)"),
                    ("CommonFilesDir", "C:\\Program Files (x86)\\Common Files"),
                    ("ProgramFilesDir (x86)", "C:\\Program Files (x86)"),
                    ("CommonFilesDir (x86)", "C:\\Program Files (x86)\\Common Files"),
                    ("ProgramW6432Dir", "C:\\Program Files"),
                    ("CommonW6432Dir", "C:\\Program Files\\Common Files"),
                ][..],
            ),
        ] {
            let path = split(path);
            self.root.create(&path);
            let key = self.root.find_mut(&path).expect("created");
            for (name, value) in values {
                if key.value(name).is_none() {
                    key.set_value(name, REG_SZ, sz(value.as_bytes()));
                }
            }
        }
        // The names OTW's fonts stand in for (Calibri: Carlito), as OTW
        // resolves them (`fonts`); what a user changed stays.
        let substitutes = split(FONT_SUBSTITUTES);
        self.root.create(&substitutes);
        let key = self.root.find_mut(&substitutes).expect("created");
        for (name, value) in crate::win32::fonts::registry_substitutes() {
            if key.value(name).is_none() {
                key.set_value(name, REG_SZ, sz(value.as_bytes()));
            }
        }
        // The fonts each face's missing characters come from (#107), as
        // OTW links them (`fontlink`); what a user changed stays.
        let links = split(SYSTEM_LINK);
        self.root.create(&links);
        let key = self.root.find_mut(&links).expect("created");
        for (name, entries) in crate::win32::fontlink::system_link() {
            if key.value(name).is_none() {
                key.set_value(name, REG_MULTI_SZ, crate::win32::fontlink::multi_sz(&entries));
            }
        }
        // The files of OTW's own fonts, by the Windows names they stand
        // for (#2803); a font installed under one of the names stays.
        let fonts = split(FONTS);
        self.root.create(&fonts);
        let key = self.root.find_mut(&fonts).expect("created");
        for (name, file) in crate::win32::fonts::own_values() {
            if key.value(&name).is_none() {
                key.set_value(&name, REG_SZ, sz(file.as_bytes()));
            }
        }
        // User Account Control is on: administrators run unelevated until
        // they agree to elevate (installers' UAC plug-ins read this).
        let policies = split(UAC_POLICIES);
        self.root.create(&policies);
        let key = self.root.find_mut(&policies).expect("created");
        for (name, value) in [("EnableLUA", 1u32), ("ConsentPromptBehaviorAdmin", 5), ("PromptOnSecureDesktop", 0)] {
            key.set_value(name, REG_DWORD, value.to_le_bytes().to_vec());
        }
        // The graphics adapter's driver and video keys, as Windows' device
        // manager keeps them (Firefox's GfxInfo reads the driver version
        // there, #192), and the monitor's driver key (#2118).
        for (path, name, value) in crate::win32::gpu::registry().into_iter().chain(crate::win32::monitor::registry()) {
            let path = split(path);
            self.root.create(&path);
            let key = self.root.find_mut(&path).expect("created");
            key.set_value(name, REG_SZ, sz(value.as_bytes()));
        }
        // The .NET Framework unpacked onto drive C: is installed: the keys
        // its installer writes (`mscoree::installed_keys`); what is there
        // stays. The 32-bit framework's keys are in the 32-bit view.
        for x64 in [true, false] {
            if !crate::win32::mscoree::framework_on_drive(x64) {
                continue;
            }
            for (path, name, value) in crate::win32::mscoree::installed_keys(x64) {
                let path = split(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{}{path}", if x64 { "" } else { "WOW6432Node\\" }));
                self.root.create(&path);
                let key = self.root.find_mut(&path).expect("created");
                match value {
                    Some(_) if key.value(name).is_some() => {}
                    Some(crate::win32::mscoree::Value::Sz(text)) => key.set_value(name, REG_SZ, sz(text.as_bytes())),
                    Some(crate::win32::mscoree::Value::Dword(number)) => key.set_value(name, REG_DWORD, number.to_le_bytes().to_vec()),
                    None => {}
                }
            }
        }
        // The DoH servers Windows knows (#526): its shipped list, unless
        // the list is there (a server deleted stays deleted).
        let doh = split(crate::win32::netcfg::doh::SERVERS);
        if self.root.find(&doh).is_none() {
            for (server, template) in crate::win32::netcfg::doh::WELL_KNOWN {
                let mut path = doh.clone();
                path.push(server.to_string());
                self.root.create(&path);
                self.root.find_mut(&path).expect("created").set_value("Template", REG_SZ, sz(template.as_bytes()));
            }
        }
        // The machine's processor, as installers look it up (Visual C++'s
        // tells x64 from ARM64 by it).
        let environment = split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
        self.root.create(&environment);
        let key = self.root.find_mut(&environment).expect("created");
        for (name, value) in [("PROCESSOR_ARCHITECTURE", "AMD64"), ("OS", "Windows_NT")] {
            if key.value(name).is_none() {
                key.set_value(name, REG_SZ, sz(value.as_bytes()));
            }
        }
        // As many as a new process is told of (#435), whatever an earlier
        // run saved.
        let processors = crate::win32::machine_processors().clamp(1, 64).to_string();
        key.set_value("NUMBER_OF_PROCESSORS", REG_SZ, sz(processors.as_bytes()));
        self.seed_processor(crate::win32::SharedState::KERNEL_ARM64 || crate::win32::arm_machine().is_some());
        self.seed_keyboard_layouts();
    }

    /// The keyboard layouts' keys (#2164), as Windows has them
    /// (`kbddll`): each layout OTW has under `Keyboard Layouts`, its
    /// values OTW's whatever an earlier run saved; and each user's
    /// `Keyboard Layout` with `Preload` (the session's layouts, unless the
    /// user has a list), `Substitutes` and `Toggle`, which Windows has
    /// even empty (GDK warns when `Substitutes` is not there).
    pub(super) fn seed_keyboard_layouts(&mut self) {
        use crate::win32::{kbddll, kbdlayout};
        for layout in kbdlayout::LAYOUTS {
            let path = split(&format!("{}\\{}", kbddll::LAYOUTS_KEY, kbdlayout::klid_text(layout.klid)));
            self.root.create(&path);
            let key = self.root.find_mut(&path).expect("created");
            for (name, value) in kbddll::registry_values(layout) {
                key.set_value(name, REG_SZ, sz(value.as_bytes()));
            }
        }
        let (preload, substitutes) = kbddll::preload(&kbdlayout::loaded());
        // (Not a user's classes, `SID_Classes`.)
        let mut users: Vec<String> = self
            .root
            .find(&split("HKEY_USERS"))
            .map(|k| k.subkeys.iter().map(|s| s.name.clone()).filter(|name| !name.to_ascii_lowercase().ends_with("_classes")).collect())
            .unwrap_or_default();
        if !users.iter().any(|u| u.eq_ignore_ascii_case(".DEFAULT")) {
            users.push(".DEFAULT".to_owned());
        }
        for user in users {
            let base = format!("HKEY_USERS\\{user}\\Keyboard Layout");
            for sub in ["Substitutes", "Toggle"] {
                self.root.create(&split(&format!("{base}\\{sub}")));
            }
            let path = split(&format!("{base}\\Preload"));
            if self.root.find(&path).is_some() {
                continue;
            }
            self.root.create(&path);
            let key = self.root.find_mut(&path).expect("created");
            for (name, value) in &preload {
                key.set_value(name, REG_SZ, sz(value.as_bytes()));
            }
            let path = split(&format!("{base}\\Substitutes"));
            let key = self.root.find_mut(&path).expect("created");
            for (name, value) in &substitutes {
                if key.value(name).is_none() {
                    key.set_value(name, REG_SZ, sz(value.as_bytes()));
                }
            }
        }
    }

    /// The machine's processor as Windows describes it, on ARM64 as Windows
    /// on ARM (#1345), on x64 as x64 Windows from its CPUID (#1346):
    /// `HARDWARE\DESCRIPTION\System` and a `CentralProcessor\N` key per
    /// processor, and the session manager's processor variables (ARM64 or
    /// AMD64). This machine's, whatever an earlier run saved.
    pub(super) fn seed_processor(&mut self, arm64: bool) {
        use crate::win32::processor::{self, Value};
        let environment = split("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment");
        self.root.create(&environment);
        let key = self.root.find_mut(&environment).expect("created");
        key.set_value("PROCESSOR_ARCHITECTURE", REG_SZ, sz(if arm64 { b"ARM64" } else { b"AMD64" }));
        for (name, value) in processor::variables(arm64) {
            key.set_value(name, REG_SZ, sz(value.as_bytes()));
        }
        let system = split(processor::SYSTEM_KEY);
        self.root.create(&system);
        let identifier = if arm64 { processor::SYSTEM_IDENTIFIER } else { processor::X64_SYSTEM_IDENTIFIER };
        self.root.find_mut(&system).expect("created").set_value("Identifier", REG_SZ, sz(identifier.as_bytes()));
        let values = processor::central_processor_values(arm64);
        for index in 0..crate::win32::machine_processors().clamp(1, 64) {
            let path = split(&format!("{}\\CentralProcessor\\{index}", processor::SYSTEM_KEY));
            self.root.create(&path);
            let key = self.root.find_mut(&path).expect("created");
            for (name, value) in &values {
                match value {
                    Value::Sz(text) => key.set_value(name, REG_SZ, sz(text.as_bytes())),
                    Value::Dword(number) => key.set_value(name, REG_DWORD, number.to_le_bytes().to_vec()),
                    Value::Qword(number) => key.set_value(name, REG_QWORD, number.to_le_bytes().to_vec()),
                    Value::Raw(kind, bytes) => key.set_value(name, *kind, bytes.clone()),
                }
            }
        }
    }

    /// What Windows 95 Setup leaves for programs to find.
    fn seed(&mut self) {
        let current = split("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion");
        self.root.create(&current);
        let key = self.root.find_mut(&current).expect("created");
        for (name, value) in [
            ("ProgramFilesDir", "C:\\Program Files"),
            ("CommonFilesDir", "C:\\Program Files\\Common Files"),
            ("SystemRoot", "C:\\WINDOWS"),
            ("MediaPath", "C:\\WINDOWS\\MEDIA"),
            ("Version", "Windows 95"),
            ("VersionNumber", "4.00.950"),
            ("SubVersionNumber", ""),
            ("ProductName", "Microsoft Windows 95"),
            ("RegisteredOwner", "OTW"),
        ] {
            key.set_value(name, REG_SZ, sz(value.as_bytes()));
        }
    }

    pub(super) fn path(&self, handle: u32) -> Option<Vec<String>> {
        root_path(handle).or_else(|| self.handles.get(&handle).cloned())
    }

    pub(super) fn open(&mut self, path: Vec<String>) -> u32 {
        let handle = self.next_handle;
        self.next_handle += 4;
        self.handles.insert(handle, path);
        handle
    }

    /// Write the tree to drive C: when it has unsaved changes, unless
    /// this host thread leaves that to others (`READ_ONLY`).
    pub(super) fn save(&mut self) {
        if READ_ONLY.with(|r| r.get()) {
            return;
        }
        self.write();
    }

    /// Write the tree to drive C: when it has unsaved changes, whatever
    /// thread asks: the tree is every process's of the drive, so what is
    /// unsaved in it may be any of theirs.
    pub(super) fn write(&mut self) {
        if !self.dirty || self.transactions.swapped {
            return;
        }
        // What other processes put in the shared subtrees stays.
        self.sync_shared();
        // Its folder (`C:\WINDOWS`) is made when missing, but not the drive
        // it is on: a drive that went away (a test's, removed as the test
        // ended) is not made again by a tree let go later (#190).
        if let Some(parent) = self.file.parent() {
            let _ = std::fs::create_dir(parent);
        }
        if std::fs::write(&self.file, format(&self.root)).is_ok() {
            self.dirty = false;
        }
        self.saved = Instant::now();
    }

    /// Note a change to the key at `path` (or to one of its values): its
    /// last write time is now (a deleted key's parent's, as on Windows).
    pub(super) fn changed(&mut self, path: &[String]) {
        let now = crate::win32::clock::now_filetime();
        let mut at = path;
        loop {
            if let Some(key) = self.root.find_mut(at) {
                if !at.is_empty() {
                    key.written = now;
                }
                break;
            }
            let Some((_, parent)) = at.split_last() else { break };
            at = parent;
        }
        self.dirty = true;
        super::notify::changed(&self.file, &self.root, path);
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.shared_dirty |= is_shared(path);
    }

    /// Take the shared subtrees from drive C: when another process
    /// changed them since this tree last did.
    pub(super) fn sync_shared(&mut self) {
        let generation = file_generation(&self.file);
        // A change of this tree's not on the drive yet stays (it is
        // published next).
        if self.synced == generation || self.shared_dirty {
            return;
        }
        self.synced = generation;
        let Ok(text) = std::fs::read(&self.file) else {
            return;
        };
        let disk = parse(&String::from_utf8_lossy(&text));
        for prefix in SHARED {
            let path = split(prefix);
            replace_subtree(&mut self.root, &path, disk.find(&path));
        }
    }

    /// Put this tree's shared subtrees on drive C: (merged into the file
    /// as it is there, so other processes' unsaved changes are not
    /// written over), for other processes to take. Whatever thread asks,
    /// a helper process's too (#123): the tree is every process's of the
    /// drive, and only the shared subtrees go to the file. What could not
    /// be written stays to be published (`shared_dirty`).
    pub(super) fn publish_shared(&mut self) {
        let _guard = PUBLISHING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(text) = std::fs::read(&self.file) else {
            // No file yet: all of this tree goes there.
            self.write();
            if !self.dirty {
                self.published();
            }
            return;
        };
        let mut disk = parse(&String::from_utf8_lossy(&text));
        for prefix in SHARED {
            let path = split(prefix);
            replace_subtree(&mut disk, &path, self.root.find(&path));
        }
        if std::fs::write(&self.file, format(&disk)).is_ok() {
            self.published();
        }
    }

    /// The shared subtrees on drive C: are this tree's now.
    pub(super) fn published(&mut self) {
        self.shared_dirty = false;
        SHARED_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut generations = FILE_GENERATIONS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = generations.entry(self.file.clone()).or_default();
        *generation += 1;
        self.synced = *generation;
    }

    /// Save now and then while keys are being written.
    pub(super) fn save_soon(&mut self) {
        if self.dirty && self.saved.elapsed() > Duration::from_secs(2) {
            self.save();
        }
    }
}

/// Whether a change at `path` changes a shared subtree: a key in one, or
/// one that holds one (deleting it deletes the subtree).
pub(super) fn is_shared(path: &[String]) -> bool {
    SHARED.iter().any(|prefix| {
        let shared = split(prefix);
        let common = path.len().min(shared.len());
        path[..common].iter().zip(&shared[..common]).all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// Make the subtree at `path` of `root` a copy of `from` (none: remove it).
pub(super) fn replace_subtree(root: &mut Key, path: &[String], from: Option<&Key>) {
    let Some((last, parent)) = path.split_last() else {
        return;
    };
    match from {
        Some(from) => {
            root.create(path);
            let key = root.find_mut(path).expect("created");
            let name = key.name.clone();
            *key = from.clone();
            key.name = name;
        }
        None => {
            if let Some(parent) = root.find_mut(parent) {
                parent.subkeys.retain(|k| !same_name(&k.name, last));
            }
        }
    }
}

pub(super) const NT_CURRENT_VERSION: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
pub(super) const FONT_SUBSTITUTES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\FontSubstitutes";
pub(super) const FONTS: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";
pub(super) const SYSTEM_LINK: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\FontLink\\SystemLink";

/// Give a user their `HKEY_CURRENT_USER` (`hkcu`, `HKEY_USERS\\<SID>`)
/// the first time: a copy of the defaults (`HKEY_USERS\\.DEFAULT`). Saved at
/// once, for the user's programs to find.
pub fn ensure_user_hive(hkcu: &str) {
    let path = canonical(hkcu);
    with(|r| {
        if r.root.find(&path).is_some() {
            return;
        }
        let defaults = r.root.find(&split("HKEY_USERS\\.DEFAULT")).cloned().unwrap_or_default();
        r.root.create(&path);
        let key = r.root.find_mut(&path).expect("created");
        let name = key.name.clone();
        *key = defaults;
        key.name = name;
        r.changed(&path);
        r.save();
    });
}

/// The per-user shell folders of the user whose `HKEY_CURRENT_USER` is
/// `hkcu`: `User Shell Folders` (`%USERPROFILE%\\...`, REG_EXPAND_SZ) and
/// `Shell Folders` (the paths), each value only if the user has none yet
/// (what they changed stays). Saved at once.
pub fn ensure_shell_folders(hkcu: &str, folders: &crate::win32::security::profile::Folders) {
    use crate::win32::security::profile;
    let explorer = format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer");
    let user = canonical(&format!("{explorer}\\User Shell Folders"));
    let plain = canonical(&format!("{explorer}\\Shell Folders"));
    with(|r| {
        let mut changed = false;
        for (name, path) in profile::shell_folder_values(folders) {
            for (key, kind, data) in [
                (&user, REG_EXPAND_SZ, profile::with_profile_variable(folders, &path)),
                (&plain, REG_SZ, path.clone()),
            ] {
                r.root.create(key);
                let key_ref = r.root.find_mut(key).expect("created");
                if key_ref.value(name).is_none() {
                    key_ref.set_value(name, kind, sz(data.as_bytes()));
                    changed = true;
                }
            }
        }
        if changed {
            r.changed(&user);
            r.changed(&plain);
            r.save();
        }
    });
}

/// Internet Explorer 3's WinInet cache settings, for a machine with user
/// accounts: the cache, cookies and history in each user's profile
/// (`%USERPROFILE%`, which WinInet expands), where Windows keeps them,
/// rather than in `C:\\WINDOWS`, where a standard user may not write.
/// (It reads only these machine-wide settings, never the user's shell
/// folders.) Settings already there stay.
pub fn ensure_internet_cache_settings() {
    use crate::win32::security::profile::Folders;
    let cache = canonical("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Cache");
    let f = Folders::of_profile("%USERPROFILE%");
    let sub = |names: &[&str]| {
        let mut path = cache.clone();
        path.extend(names.iter().map(|n| n.to_string()));
        path
    };
    let limit = 8192u32.to_le_bytes().to_vec();
    with(|r| {
        if r.root.find(&sub(&["Paths"])).is_some() || r.root.find(&sub(&["Special Paths"])).is_some() {
            return;
        }
        let mut put = |path: Vec<String>, values: Vec<(&str, u32, Vec<u8>)>| {
            r.root.create(&path);
            let key = r.root.find_mut(&path).expect("created");
            for (name, kind, data) in values {
                key.set_value(name, kind, data);
            }
        };
        put(sub(&["Paths"]), vec![("Directory", REG_EXPAND_SZ, sz(f.cache.as_bytes())), ("Paths", REG_DWORD, 4u32.to_le_bytes().to_vec())]);
        for index in 1..=4 {
            let path = format!("{}\\Cache{index}", f.cache);
            put(sub(&["Paths", &format!("path{index}")]), vec![("CachePath", REG_EXPAND_SZ, sz(path.as_bytes())), ("CacheLimit", REG_DWORD, limit.clone())]);
        }
        for (name, directory, prefix) in [("Cookies", &f.cookies, "Cookie:"), ("History", &f.history, "Visited:")] {
            put(
                sub(&["Special Paths", name]),
                vec![("Directory", REG_EXPAND_SZ, sz(directory.as_bytes())), ("CacheLimit", REG_DWORD, limit.clone()), ("CachePrefix", REG_SZ, sz(prefix.as_bytes()))],
            );
        }
        r.changed(&cache);
        r.save();
    });
}
