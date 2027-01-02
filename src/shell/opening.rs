//! What the desktop and folder windows show, and opening files, folders,
//! programs and URLs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::shellexec::is_file_url;

impl Shell {
    // ── File system views ────────────────────────────────────────────────

    pub(super) fn desktop_dir(&self) -> Option<VolPath> {
        let volume = self.volume.as_ref()?;
        let dir = self.places.desktop.clone();
        (volume.writable() && volume.is_dir(&dir)).then_some(dir)
    }

    /// Reload the desktop and the folder window from the volume.
    pub fn refresh(&mut self) {
        self.icon_cache.borrow_mut().clear();
        self.search_index.borrow_mut().take();
        let mut icons = Vec::new();
        if self.volume.is_some() {
            icons.push(DesktopIcon {
                label: "My Computer".into(),
                target: Target::Computer,
                is_dir: true,
            });
        }
        let common = self.places.common_desktop.clone().filter(|_| self.volume.as_ref().is_some_and(Volume::writable));
        let dirs: Vec<VolPath> = self.desktop_dir().into_iter().chain(common).collect();
        // A name on both the user's and the public desktop shows once, the
        // user's, as Explorer merges the two.
        let mut shown: Vec<String> = Vec::new();
        for (volume, dir) in dirs.iter().filter_map(|d| Some((self.volume.as_ref()?, d.clone()))) {
            for entry in volume.list(&dir).unwrap_or_default() {
                if shown.iter().any(|n| n.eq_ignore_ascii_case(&entry.name)) {
                    continue;
                }
                shown.push(entry.name.clone());
                let label = if extension(&entry.name) == "LNK" {
                    stem(&entry.name).to_string()
                } else {
                    entry.name.clone()
                };
                icons.push(DesktopIcon {
                    label,
                    target: Target::Path(join(&dir, &entry.name)),
                    is_dir: entry.is_dir,
                });
            }
        }
        for (name, path) in &self.programs {
            icons.push(DesktopIcon {
                label: name.clone(),
                target: Target::Path(path.clone()),
                is_dir: false,
            });
        }
        let selected = self
            .desktop_selected
            .and_then(|i| self.icons.get(i))
            .map(|icon| icon.target.clone());
        let marked: Vec<Target> = self.desktop_marked.iter().filter_map(|&i| self.icons.get(i)).map(|icon| icon.target.clone()).collect();
        self.icons = icons;
        self.desktop_selected =
            selected.and_then(|target| self.icons.iter().position(|icon| icon.target == target));
        self.desktop_marked = marked.iter().filter_map(|target| self.icons.iter().position(|icon| icon.target == *target)).collect();
        if let (Some(volume), Some(explorer)) = (&self.volume, &mut self.explorer) {
            let selected = explorer
                .selected
                .and_then(|i| explorer.entries.get(i))
                .map(|e| e.name.clone());
            let marked: Vec<String> = explorer.marked.iter().filter_map(|&i| explorer.entries.get(i)).map(|e| e.name.clone()).collect();
            explorer.entries = match &explorer.zip {
                Some(zip) => zip_entries(&zip.listing, &explorer.path[zip.depth..]),
                None => recycle::shown(&explorer.path, volume.list(&explorer.path).unwrap_or_default()),
            };
            explorer.selected =
                selected.and_then(|name| explorer.entries.iter().position(|e| e.name == name));
            explorer.marked = marked.iter().filter_map(|name| explorer.entries.iter().position(|e| e.name == *name)).collect();
            explorer.scroll = explorer
                .scroll
                .min(explorer.entries.len().saturating_sub(1));
        }
    }

    /// The icon of a file or folder at `path`, `size` pixels: a program's
    /// own (from its file, a shortcut's icon location), else OTW's for its
    /// kind (#1822); and whether a shortcut's arrow goes over it.
    pub(super) fn icon_for(&self, path: &[String], is_dir: bool, size: i32, depth: usize) -> (Picture, bool) {
        if is_dir {
            return (Picture::Art(Art::Folder), false);
        }
        let name = path.last().map(String::as_str).unwrap_or("");
        let builtin = |icon| (Picture::Art(icon), false);
        match extension(name).as_str() {
            "EXE" => {
                let key = format!("{}:{size}", path_text(path).to_ascii_lowercase());
                let cached = self.icon_cache.borrow().get(&key).cloned();
                let icon = cached.unwrap_or_else(|| {
                    let icon = self
                        .volume
                        .as_ref()
                        .and_then(|v| v.read_resources(path))
                        .and_then(|b| icons::from_pe(&b, size));
                    self.icon_cache.borrow_mut().insert(key, icon.clone());
                    icon
                });
                // (OTW's own Notepad and Calculator carry none: theirs.)
                (icon.map_or(Picture::Art(icons::own_program(name).unwrap_or(Art::Program)), Picture::Bitmap), false)
            }
            "LNK" if depth < 4 => match self.link_icon(path, size) {
                Some(icon) => (Picture::Bitmap(icon), true),
                None => match self.resolve_link(path) {
                    Some((target, _)) => {
                        let dir = self.volume.as_ref().is_some_and(|v| v.is_dir(&target));
                        (self.icon_for(&target, dir, size, depth + 1).0, true)
                    }
                    None => builtin(Art::File),
                },
            },
            "TXT" | "INI" | "INF" | "LOG" | "BAT" => builtin(Art::Document),
            "BMP" | "PNG" | "JPG" | "JPEG" | "GIF" | "ICO" => builtin(Art::Picture),
            "ZIP" | "CAB" | "7Z" => builtin(Art::Archive),
            "COM" | "PIF" => builtin(Art::Program),
            _ => builtin(Art::File),
        }
    }

    /// Target and arguments of a shortcut file.
    pub(super) fn resolve_link(&self, path: &[String]) -> Option<(VolPath, String)> {
        let link = lnk::read(&self.volume.as_ref()?.read(path).ok()?)?;
        let target = if link.target.contains(':') || link.target.starts_with('\\') {
            parse_path(&link.target)
        } else {
            let mut base = path[..path.len().saturating_sub(1)].to_vec();
            base.extend(parse_path(&format!("\\{}", link.target)));
            parse_path(&path_text(&base))
        };
        Some((target, link.arguments))
    }

    /// How the program shortcut `path` names is started: its show command
    /// and the shortcut's path on the drive (#1845).
    pub(super) fn link_start(&self, path: &[String]) -> StartInfo {
        let Some(volume) = self.volume.as_ref() else {
            return StartInfo::default();
        };
        match volume.read(path).ok().and_then(|bytes| lnk::read(&bytes)) {
            Some(link) => StartInfo::from_link(&link, volume.guest_path(path)),
            None => StartInfo::default(),
        }
    }

    /// The icon a shortcut names (its `IconLocation`: a program or DLL and
    /// an index), when it names one that is there.
    pub(super) fn link_icon(&self, path: &[String], size: i32) -> Option<Bitmap> {
        let volume = self.volume.as_ref()?;
        let link = lnk::read(&volume.read(path).ok()?)?;
        if link.icon_location.is_empty() {
            return None;
        }
        let file = parse_path(&link.icon_location);
        let key = format!("{}:{size}:{}", path_text(&file).to_ascii_lowercase(), link.icon_index);
        let cached = self.icon_cache.borrow().get(&key).cloned();
        cached.unwrap_or_else(|| {
            let icon = volume.read_resources(&file).and_then(|bytes| icons::from_pe_at(&bytes, size, link.icon_index));
            self.icon_cache.borrow_mut().insert(key, icon.clone());
            icon
        })
    }

    // ── Opening things ───────────────────────────────────────────────────

    pub(super) fn message(&mut self, title: &str, text: &str) {
        self.dialog = Some(self.make_dialog(title, text, DialogKind::Message));
    }

    pub(super) fn make_dialog(&self, title: &str, text: &str, kind: DialogKind) -> Dialog {
        let width = if let DialogKind::Conflict(ask) = &kind {
            ask.width()
        } else if matches!(kind, DialogKind::Prompt(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::Overwrite | DialogKind::Hung(_) | DialogKind::Stopped | DialogKind::OpenWith(_)) {
            440
        } else if glyphs::width(text) > 600 {
            420
        } else {
            340
        };
        let lines = wrap(text, width - 40);
        let extra = match &kind {
            DialogKind::Run(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } => 34,
            DialogKind::OpenWith(picker) => picker.extra_height(),
            DialogKind::Conflict(ask) => ask.extra_height(),
            _ => 0,
        };
        let height = 3 + CAPTION + 16 + lines.len() as i32 * 15 + extra + 14 + 23 + 12 + 3;
        // Laid out at 100 %, on the screen at the shell's scale (#1802).
        let scale = panel::Scale::shell();
        let (width, height) = (scale.px(width), scale.px(height));
        let x = (self.screen.0 - width) / 2;
        let y = ((self.screen.1 - taskbar_height() - height) / 2).max(0);
        let edit_focused = kind.has_edit();
        Dialog {
            title: title.into(),
            lines,
            chosen: kind.first_choice(),
            edit_focused,
            kind,
            rect: Rect::sized(x, y, width, height),
            scale,
            drag: None,
            guard: question::Guard::new(),
        }
    }

    pub(super) fn explore(&mut self, path: VolPath) {
        let path = Volume::normalize(path);
        if self.denied(&path, FileOp::List) {
            return;
        }
        let Some(volume) = &self.volume else {
            return;
        };
        let entries = match volume.list(&path) {
            Ok(entries) => recycle::shown(&path, entries),
            Err(error) => return self.message("Explorer", &error),
        };
        let restore = self.explorer.as_ref().and_then(|e| e.restore);
        let rect = self.explorer.as_ref().map(|e| e.rect).unwrap_or_else(|| {
            // (At the shell's scale, #1802.)
            let s = panel::Scale::shell();
            let (w, h) = (
                s.px(560).min(self.screen.0),
                s.px(380).min(self.screen.1 - taskbar_height()),
            );
            Rect::sized(
                ((self.screen.0 - w) / 2).min(s.px(140)).max(0),
                s.px(40).min((self.screen.1 - taskbar_height() - h).max(0)),
                w,
                h,
            )
        });
        self.explorer = Some(Explorer {
            rect,
            path,
            entries,
            selected: None,
            marked: Vec::new(),
            scroll: 0,
            minimized: false,
            restore,
            zip: None,
        });
        self.focus_explorer();
    }

    /// What a program asked the shell to show (`win32::explorer`): a
    /// folder in the folder window, its items selected (`ShellExecute` of
    /// a folder, `SHOpenFolderAndSelectItems`), a Settings page
    /// (`ms-settings:`) or a picture in the viewer. Returns whether the
    /// screen changed.
    pub fn show_requested(&mut self, request: crate::win32::explorer::Request) -> bool {
        use crate::win32::explorer::Request;
        match request {
            Request::Folder { path, select } => {
                let Some(volume) = &self.volume else { return false };
                let path = volume.canonical(&volume::from_guest(&path));
                if !path.is_empty() && !volume.is_dir(&path) {
                    return false;
                }
                self.explore(path.clone());
                let Some(explorer) = self.explorer.as_mut().filter(|e| e.path == path) else { return true };
                let marked: Vec<usize> = select.iter().filter_map(|name| explorer.entries.iter().position(|e| e.name.eq_ignore_ascii_case(name))).collect();
                explorer.selected = marked.first().copied();
                explorer.marked = if marked.len() > 1 { marked } else { Vec::new() };
                self.ensure_visible();
                true
            }
            // A program's ShellExecute of a link no program is chosen
            // for: which registered one opens it (#593).
            Request::OpenUrl(url) => {
                self.open_url(&url, false);
                true
            }
            // What no class knows, `OpenAs_RunDLL`, `SHOpenWithDialog`:
            // the Open with picker (#2441).
            Request::OpenWith { file, exec } => {
                self.ask_open_with(&file, false, exec);
                true
            }
            // `OpenWith.exe FILE`, which waits for the answer (#2463).
            Request::OpenWithFor { file, asker } => {
                self.ask_open_with_for(&file, asker);
                true
            }
            // A program's ShellExecute of a picture no program that is
            // there opens: the viewer (#1031), as a double click on it.
            Request::Picture(path) => {
                let Some(volume) = &self.volume else { return false };
                let path = volume.canonical(&volume::from_guest(&path));
                if !volume.exists(&path) || volume.is_dir(&path) || !self.viewer_opens(&path) {
                    return false;
                }
                self.open_picture(path);
                true
            }
            // A program's ShellExecute of `explorer`, `taskmgr`, `control`
            // (#2400).
            Request::Program { name, arguments } => {
                self.open_shell_program(name, &arguments);
                true
            }
            Request::Settings(page) => {
                let (section, defaults) = settings::section_of_page(&page);
                match section {
                    Some(section) => self.open_settings(section),
                    None => self.open_settings_home(),
                }
                if page.eq_ignore_ascii_case("startupapps") {
                    if let Some(page) = self.apps_page() {
                        page.tab = apps::Tab::Startup;
                    }
                }
                if defaults {
                    // On the web browser: what a browser sends the user
                    // there for.
                    if let Some(page) = self.apps_page() {
                        page.show_kind(apps::WEB_BROWSER);
                    }
                }
                true
            }
        }
    }

    /// Show a folder inside a ZIP file (`inner`: its path in the archive)
    /// in the folder window.
    pub(super) fn explore_zip(&mut self, zip: VolPath, inner: VolPath) {
        if self.denied(&zip, FileOp::Read) {
            return;
        }
        let Some(volume) = self.volume.clone() else {
            return;
        };
        // The same archive as shown: its listing is kept.
        let kept = self.explorer.as_ref().and_then(|e| {
            let view = e.zip.as_ref()?;
            (e.path.len() >= view.depth && e.path[..view.depth] == zip[..]).then(|| view.listing.clone())
        });
        let listing = match kept {
            Some(listing) => listing,
            None => match archive::open(&volume, &zip) {
                Ok(opened) => std::rc::Rc::new(opened.listing),
                Err(why) => {
                    let name = zip.last().cloned().unwrap_or_default();
                    return self.message("Compressed (zipped) Folders", &format!("Windows cannot open the folder.\n\nThe Compressed (zipped) Folder '{name}' is invalid.\n\n{why}"));
                }
            },
        };
        if !listing.is_dir(&inner) {
            return;
        }
        let depth = zip.len();
        let mut path = zip;
        path.extend(inner.iter().cloned());
        self.explore(Vec::new());
        if let Some(explorer) = self.explorer.as_mut() {
            explorer.entries = zip_entries(&listing, &inner);
            explorer.path = path;
            explorer.zip = Some(ZipView { depth, listing });
        }
    }

    /// The ZIP file the folder window is inside (its path, and the path
    /// inside it).
    pub(super) fn zip_view(&self) -> Option<(VolPath, VolPath)> {
        let e = self.explorer.as_ref()?;
        let view = e.zip.as_ref()?;
        Some((e.path[..view.depth].to_vec(), e.path[view.depth..].to_vec()))
    }

    /// Whether files can be made or changed in a place (not inside a ZIP
    /// file, which is shown read-only).
    pub(super) fn place_writable(&self, place: Place) -> bool {
        self.writable() && !(place == Place::Explorer && self.zip_view().is_some())
    }

    pub(super) fn open_path(&mut self, path: VolPath, depth: usize) {
        let path = Volume::normalize(path);
        if self.denied(&path, FileOp::Read) {
            return;
        }
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let name = path.last().cloned().unwrap_or_default();
        let Some(entry) = volume.entry(&path) else {
            return self.message(
                &name,
                &format!("Cannot find the file '{}' (or one of its components). Make sure the path and filename are correct.", volume.guest_path(&path)),
            );
        };
        if entry.is_dir {
            return self.explore(path);
        }
        match extension(&name).as_str() {
            "LNK" if depth < 4 => match self.resolve_link(&path) {
                Some((target, arguments)) if extension(target.last().map(String::as_str).unwrap_or("")) == "EXE" => {
                    let start = self.link_start(&path);
                    self.start_program_as(target, arguments, start)
                }
                Some((target, _)) => self.open_path(target, depth + 1),
                None => self.message("Problem with Shortcut", &format!("The shortcut '{}' is damaged.", stem(&name))),
            },
            "EXE" => self.start_program(path, String::new()),
            // A batch file runs in the command prompt.
            "BAT" | "CMD" => {
                let arguments = format!("/c \"{}\"", volume.guest_path(&path));
                self.start_program(terminal_path(), arguments)
            }
            // A ZIP file opens as a folder.
            "ZIP" => self.explore_zip(path, Vec::new()),
            // A Windows Installer package: msiexec installs it.
            "MSI" => {
                let document = volume.guest_path(&path);
                self.start_program(parse_path("\\WINDOWS\\SYSTEM\\msiexec.exe"), format!("/i \"{document}\""));
            }
            "COM" | "PIF" => self.message(&name, &format!("{name} is an MS-DOS program; this VM runs 32-bit Windows programs.")),
            // A picture nothing else opens: the shell's viewer (#616).
            _ if self.viewer_opens(&path) => self.open_picture(path),
            // A font file nothing else opens: its preview (#2445).
            _ if self.font_preview_opens(&path) => self.preview_font(path),
            // The user's associations (the registry, WIN.INI).
            _ if self.association(&path).is_some() => {
                let (program, arguments) = self.association(&path).expect("there");
                self.start_program(program, arguments);
            }
            ext => match setup::association(&volume, ext) {
                Some(program) => {
                    let document = volume.guest_path(&path);
                    self.start_program(program, document);
                }
                // Nothing opens it: which program does? (#2441)
                None => self.ask_open_with_path(&path),
            },
        }
    }

    pub(super) fn start_program(&mut self, program: VolPath, arguments: String) {
        self.start_program_as(program, arguments, StartInfo::default());
    }

    /// Start `program` with `arguments`, its STARTUPINFO saying `start`
    /// (started from a shortcut: its show command and path, #1845).
    pub(super) fn start_program_as(&mut self, program: VolPath, arguments: String, start: StartInfo) {
        let name = program.last().cloned().unwrap_or_default();
        if !self.volume.as_ref().is_some_and(|v| v.exists(&program)) {
            return self.message(
                &name,
                &format!("Cannot find the program '{}'.", path_text(&program)),
            );
        }
        let request = LaunchRequest {
            name: name.clone(),
            path: path_text(&program),
            arguments,
            token: None,
            start,
        };
        // A program that needs an administrator's rights (its manifest, or
        // it looks like an installer) is asked about first.
        if let Some(info) = self.program_needs_elevation(&program) {
            let guest = self.volume.as_ref().map(|v| v.guest_path(&program)).unwrap_or_default();
            return self.elevate_then_from(Pending::Launch(request), &info.display_name(), &guest, &info.publisher());
        }
        self.launch = Some(request);
        self.focus = Focus::Program;
    }

    /// "Run as administrator": the program (or the one a shortcut starts)
    /// with an administrator's full rights, the user asked first.
    pub(super) fn run_as_admin(&mut self, path: VolPath) {
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let name = path.last().cloned().unwrap_or_default();
        let (program, arguments) = if extension(&name) == "LNK" {
            match self.resolve_link(&path) {
                Some(target) => target,
                None => return self.message("Problem with Shortcut", &format!("The shortcut '{}' is damaged.", stem(&name))),
            }
        } else {
            (path, String::new())
        };
        let file = program.last().cloned().unwrap_or_default();
        if extension(&file) != "EXE" || !volume.exists(&program) {
            return self.message(&file, &format!("Cannot find the program '{}'.", path_text(&program)));
        }
        self.start_program_maybe_elevated(program, arguments, true);
    }

    /// The Run dialog: a program, folder, document or URL, with arguments,
    /// as Windows' Run finds it (#581, #2400): `%NAME%`s expanded from the
    /// user's environment; a bare name under `App Paths` (`firefox`,
    /// `vlc`), then in drive C:'s root, the Windows folders and PATH, then
    /// among the shell's own (`explorer`, `taskmgr`, `control`); a URL in
    /// the program of its scheme. What opened is remembered (RunMRU). `admin`
    /// (Ctrl+Shift+Enter): a program starts as administrator.
    pub(super) fn run_command(&mut self, typed: &str, admin: bool) {
        let typed = typed.trim();
        if typed.is_empty() || self.volume.is_none() {
            return;
        }
        let hkcu = self.user_hkcu();
        let text = self.expand_user_vars(typed);
        let (first, _) = run::split(&text);
        if first.is_empty() {
            return;
        }
        // A URL opens in the program its scheme is associated with (the
        // default browser for http and https), as ShellExecute opens it; a
        // `file:` URL is the path it names (`locate_run`).
        if crate::win32::assoc::url_scheme(first).is_some() && !is_file_url(first) {
            if self.url_handler(first).is_some() || self.link_asks(first) || crate::win32::explorer::settings_page(first.as_bytes()).is_some() {
                run::remember(&hkcu, typed);
            }
            return self.open_url(first, admin);
        }
        let Some((path, arguments)) = self.locate_run(&text) else {
            // Explorer, Task Manager, the Control Panel: the shell's own.
            if let Some(program) = crate::win32::explorer::shell_program(first) {
                run::remember(&hkcu, typed);
                return self.open_shell_program(program, run::split(&text).1);
            }
            return self.message(first, &format!("Cannot find the file '{first}' (or one of its components). Make sure the path and filename are correct."));
        };
        run::remember(&hkcu, typed);
        let is_dir = self.volume.as_ref().is_some_and(|v| v.entry(&path).is_some_and(|e| e.is_dir));
        if extension(path.last().map(String::as_str).unwrap_or("")) == "EXE" {
            self.start_program_maybe_elevated(path, arguments, admin);
        } else if admin && !is_dir && self.association(&path).is_some() {
            let (program, arguments) = self.association(&path).expect("there");
            self.start_program_maybe_elevated(program, arguments, true);
        } else {
            self.open_path(path, 0);
        }
    }

    /// Open URL `url` in the program its protocol is associated with; an
    /// `ms-settings:` link in Settings; with no program chosen, ask which
    /// in the Open with picker ("How do you want to open this?", #593,
    /// #2441). `admin`: started as administrator.
    pub(super) fn open_url(&mut self, url: &str, admin: bool) {
        if let Some(page) = crate::win32::explorer::settings_page(url.as_bytes()) {
            self.show_requested(crate::win32::explorer::Request::Settings(page));
            return;
        }
        if let Some((program, arguments)) = self.url_handler(url) {
            return self.start_program_maybe_elevated(program, arguments, admin);
        }
        self.ask_open_with(url, admin, true);
    }

    /// Whether a link that nothing opens has programs to ask about.
    pub(super) fn link_asks(&self, url: &str) -> bool {
        open_with::Picker::asks_for_link(&self.user_hkcu(), url, &|program| self.program_on_drive(program).is_some())
    }

    /// `%NAME%`s in `text` replaced from the environment the user's
    /// programs get (`%USERPROFILE%`, `%windir%`, `%ProgramFiles%`).
    pub(super) fn expand_user_vars(&self, text: &str) -> String {
        let vars = crate::win32::env::for_user(&self.user.clone().unwrap_or_else(Token::legacy));
        crate::win32::env::expand_with(text, |name| vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()))
    }

    /// What a command typed in Run (its variables expanded) opens, and its
    /// arguments: an unquoted path with spaces that exists in full; a
    /// path; a bare name found as `assoc::find_program` finds it (App
    /// Paths, drive C:'s root, the Windows folders, then PATH; on any
    /// drive); else a folder of that name. None: nothing is there.
    pub(super) fn locate_run(&self, text: &str) -> Option<(VolPath, String)> {
        let volume = self.volume.as_ref()?;
        let whole = text.trim();
        let (first, rest) = run::split(whole);
        // A `file:` URL: what it names, its spaces its own when that is
        // there, else up to the first (#2457).
        if is_file_url(first) {
            let at = if whole.starts_with('"') { None } else { self.named_by_url(whole) };
            return at.map(|path| (path, String::new())).or_else(|| Some((self.named_by_url(first)?, rest.to_string())));
        }
        if !whole.starts_with('"') && whole.contains(' ') && volume.exists(&volume::from_guest(whole)) {
            return Some((volume.canonical(&volume::from_guest(whole)), String::new()));
        }
        if first.contains(['\\', ':', '/']) || first == "." || first == ".." {
            let path = volume::from_guest(first);
            return volume.exists(&path).then(|| (volume.canonical(&path), rest.to_string()));
        }
        let user = self.user.clone().unwrap_or_else(Token::legacy);
        let hkcu = self.user_hkcu();
        let path = crate::win32::env::for_user(&user).into_iter().find(|(name, _)| name.eq_ignore_ascii_case("PATH")).map(|(_, value)| value);
        let dirs = run::search_dirs(&path.unwrap_or_default(), &hkcu);
        let is_file = |guest: &str| volume.entry(&volume::from_guest(guest)).is_some_and(|e| !e.is_dir);
        let own = crate::win32::assoc::follows_user_app_paths(&user).then_some(hkcu.as_str());
        if let Some(program) = crate::win32::assoc::find_program(first, &dirs, own, &is_file) {
            return Some((volume.canonical(&volume::from_guest(&program.program)), rest.to_string()));
        }
        // A folder by its name (drive C:'s, the shell's current folder).
        let path = parse_path(first);
        volume.entry(&path).is_some_and(|e| e.is_dir).then(|| (volume.canonical(&path), rest.to_string()))
    }

    /// What a `file:` URL names, when it is there: a path on a drive, as
    /// ShellExecute takes it (`shellexec::path_for_shell`); drive C:'s
    /// root for a URL without a path (This PC: OTW's folder window shows
    /// the drives there).
    pub(super) fn named_by_url(&self, url: &str) -> Option<VolPath> {
        let volume = self.volume.as_ref()?;
        let path = crate::win32::shellexec::path_for_shell(url).filter(|path| !path.starts_with('\\'))?;
        let path = volume::from_guest(&path);
        volume.exists(&path).then(|| volume.canonical(&path))
    }

    /// Whether Run would open `typed`: for the Menu button's search,
    /// which offers to run what it does.
    pub(super) fn runnable(&self, typed: &str) -> bool {
        let text = self.expand_user_vars(typed.trim());
        let (first, _) = run::split(&text);
        if first.is_empty() {
            return false;
        }
        if crate::win32::assoc::url_scheme(first).is_some() && !is_file_url(first) {
            return self.url_handler(first).is_some() || self.link_asks(first) || crate::win32::explorer::settings_page(first.as_bytes()).is_some();
        }
        self.locate_run(&text).is_some()
    }

    /// Start `program` with `arguments`; with `admin`, as administrator
    /// (the user asked first), as Ctrl+Shift+Enter does.
    pub(super) fn start_program_maybe_elevated(&mut self, program: VolPath, arguments: String, admin: bool) {
        if !admin {
            return self.start_program(program, arguments);
        }
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let name = program.last().cloned().unwrap_or_default();
        if !volume.exists(&program) {
            return self.message(&name, &format!("Cannot find the program '{}'.", path_text(&program)));
        }
        let guest = volume.guest_path(&program);
        let shown = volume
            .read(&program)
            .ok()
            .and_then(|bytes| crate::kernel::pe::PeImage::parse(bytes).ok())
            .map(|image| elevation::Program::of(&guest, &image).display_name())
            .unwrap_or_else(|| name.clone());
        let request = LaunchRequest { name, path: path_text(&program), arguments, token: None, start: Default::default() };
        self.elevate_then(Pending::Launch(request), &shown, &guest);
    }
}
