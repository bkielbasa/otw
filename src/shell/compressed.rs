//! Compressed (zipped) folders in the shell: the commands behind "Compress
//! to ZIP file", "Extract all..." and "Extract here", opening files from
//! inside a ZIP file, and the progress window of the jobs (`archive`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use std::time::Duration;

use super::archive::{self, Answer, Job, Status};
use super::volume::{join, parse_path, Entry, VolPath, Volume};
use super::*;

/// The progress window's size.
const WIDTH: i32 = 380;
const HEIGHT: i32 = 136;

/// A folder of an archive as the folder window lists it.
pub(super) fn zip_entries(listing: &crate::archive::zip::Listing, inner: &[String]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = listing.list(inner).into_iter().map(|item| Entry { name: item.name, is_dir: item.is_dir, size: item.size }).collect();
    // As the folder window sorts a folder (#697).
    entries.sort_by_cached_key(|e| (!e.is_dir, crate::win32::collate::sort_key(&e.name)));
    entries
}

/// A folder's path as typed: `C:\A\B`, or on another drive `D:\A`.
pub(super) fn parse_location(text: &str) -> VolPath {
    let text = text.trim().trim_matches('"');
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() && !bytes[0].eq_ignore_ascii_case(&b'C') {
        let mut path = vec![format!("{}:", bytes[0].to_ascii_uppercase() as char)];
        path.extend(parse_path(&text[2..]));
        return path;
    }
    parse_path(text)
}

/// The name a ZIP file of `items` gets (without `.zip`): a folder's name,
/// a file's without its extension, or `Archive` for several.
pub(super) fn zip_stem(volume: &Volume, items: &[VolPath]) -> String {
    match items {
        [one] => {
            let name = one.last().cloned().unwrap_or_default();
            if volume.is_dir(one) {
                name
            } else {
                stem(&name).to_string()
            }
        }
        _ => "Archive".into(),
    }
}

impl Shell {
    /// "Compress to ZIP file": `<name>.zip` (or `Archive.zip`) beside the
    /// items, `<name> (2).zip` if that is taken.
    pub(super) fn compress(&mut self, items: Vec<VolPath>) {
        let Some(volume) = self.volume.clone().filter(Volume::writable) else {
            return;
        };
        let Some(first) = items.first() else {
            return;
        };
        let dir = first[..first.len().saturating_sub(1)].to_vec();
        let name = volume.unique_name(&dir, &zip_stem(&volume, &items), "zip");
        let output = join(&dir, &name);
        if self.denied_elevating(&output, FileOp::Write, Elevated::Compress(items.clone())) {
            return;
        }
        match Job::compress(&volume, &self.acting_token(), &items, output) {
            Ok(job) => self.start_job(job, After::Select),
            Err(why) => self.message("Compressed (zipped) Folders", &why),
        }
    }

    /// "Extract all...": ask where to, a folder named after the ZIP file
    /// beside it.
    pub(super) fn extract_dialog(&mut self, zip: VolPath) {
        let Some(volume) = self.volume.clone() else {
            return;
        };
        let name = zip.last().cloned().unwrap_or_default();
        let dest = join(&zip[..zip.len().saturating_sub(1)], stem(&name));
        let text = "Select a destination and extract files.\n\nFiles will be extracted to this folder:";
        let edit = Edit::new(&volume.guest_path(&dest), false);
        self.dialog = Some(self.make_dialog("Extract Compressed (Zipped) Folders", text, DialogKind::Extract { zip, edit }));
    }

    /// Extract (all of a ZIP file, or items picked inside it) into a
    /// folder, after the access checks.
    pub(super) fn extract(&mut self, request: ExtractRequest) {
        let Some(volume) = self.volume.clone() else {
            return;
        };
        if !volume.writable() {
            return self.message("Compressed (zipped) Folders", "The disk is write-protected.");
        }
        if self.denied(&request.zip, FileOp::Read) {
            return;
        }
        // The first thing made where the user may not: a folder, or a file
        // in the destination.
        let probe = if volume.is_dir(&request.dest) {
            let first = match &request.pick {
                Some((_, items)) => items.first().and_then(|p| p.last().cloned()),
                None => archive::open(&volume, &request.zip).ok().and_then(|o| o.listing.list(&[]).first().map(|i| i.name.clone())),
            };
            (join(&request.dest, &first.unwrap_or_else(|| "New".into())), FileOp::Write)
        } else {
            (request.dest.clone(), FileOp::CreateFolder)
        };
        if self.denied_elevating(&probe.0, probe.1, Elevated::Extract(request.clone())) {
            return;
        }
        let pick = request.pick.as_ref().map(|(base, items)| (base.as_slice(), items.as_slice()));
        match Job::extract(&volume, &self.acting_token(), &request.zip, pick, request.dest.clone()) {
            Ok(mut job) => {
                // A file opened from an archive is put in the temporary
                // folder again each time.
                if matches!(request.after, After::Open(_)) {
                    job.replace_all();
                }
                self.start_job(job, request.after)
            }
            Err(why) => self.message("Compressed (zipped) Folders", &format!("Windows cannot complete the extraction.\n\n{why}")),
        }
    }

    /// Extract items from inside a ZIP file (their paths in the folder
    /// window, the ZIP file's path first) into `dest`, each by its name.
    pub(super) fn extract_items(&mut self, zip: VolPath, paths: &[VolPath], dest: VolPath) {
        let depth = zip.len();
        let items: Vec<VolPath> = paths.iter().filter(|p| p.len() > depth).map(|p| p[depth..].to_vec()).collect();
        let Some(first) = items.first() else {
            return;
        };
        let base = first[..first.len() - 1].to_vec();
        self.extract(ExtractRequest { zip, pick: Some((base, items)), dest, after: After::Refresh });
    }

    /// Files dragged out of a ZIP file, dropped at (x, y) on the desktop:
    /// into the folder icon there, or the desktop.
    pub(super) fn drop_from_zip(&mut self, x: i32, y: i32) {
        let Some((zip, _)) = self.zip_view() else {
            return;
        };
        let paths = self.selected_paths(Place::Explorer);
        let onto = (0..self.icons.len()).find(|&i| self.icon_hit(i).contains(x, y)).and_then(|i| match &self.icons[i].target {
            Target::Path(path) if self.icons[i].is_dir => Some(path.clone()),
            _ => None,
        });
        let Some(dest) = onto.or_else(|| self.desktop_dir()) else {
            return;
        };
        self.extract_items(zip, &paths, dest);
    }

    /// Open what is selected inside a ZIP file: a folder of it, or a file
    /// (extracted to the temporary folder first, as Windows does).
    pub(super) fn open_in_zip(&mut self) {
        let Some((zip, inner)) = self.zip_view() else {
            return;
        };
        let Some(entry) = self.explorer.as_ref().and_then(|e| e.entries.get(e.selected?)).cloned() else {
            return;
        };
        let item = join(&inner, &entry.name);
        if entry.is_dir {
            return self.explore_zip(zip, item);
        }
        let temp = crate::win32::security::profile::Folders::of(&self.acting_token()).temp;
        let name = zip.last().cloned().unwrap_or_default();
        let dest = join(&join(&parse_path(&temp), "Compressed"), stem(&name));
        let opened = join(&dest, &entry.name);
        self.extract(ExtractRequest { zip, pick: Some((inner, vec![item])), dest, after: After::Open(opened) });
    }

    /// Run a job: a first slice at once (small jobs end there), then a
    /// slice each `tick` with its progress window shown.
    pub(super) fn start_job(&mut self, mut job: Job, after: After) {
        self.menu = None;
        let status = job.step(self.job_first_slice);
        self.job = Some(JobWindow { job, shown: false, waiting: false, after, painted: (crate::shell::now(), 0) });
        self.job_status(status);
    }

    /// Go on with the job in progress; whether the screen changed.
    pub fn tick(&mut self) -> bool {
        // Task Manager's figures, and the programs it asked to close.
        let tasks = self.tick_task_manager();
        let tasks = self.forget_waits() || tasks;
        // The master volume, kept across restarts once it stays still.
        self.keep_volume(crate::shell::now());
        // The microphone's icon: shows while a program records (#501).
        let tasks = self.tick_microphone() || tasks;
        // The launcher's file index, a few folders at a time.
        let tasks = self.tick_launcher() || tasks;
        // A screenshot's countdown.
        let tasks = self.capture_tick(crate::shell::now()) || tasks;
        // Clipboard history: a copy kept as soon as it is whole.
        let tasks = self.tick_clipboard() || tasks;
        // Alt+Tab's switcher, drawn a moment after it was asked for.
        let tasks = self.switcher_due() || tasks;
        let slice = self.job_slice;
        let Some(window) = self.job.as_mut().filter(|w| !w.waiting) else {
            return tasks;
        };
        let status = window.job.step(slice);
        self.job_status(status) || tasks
    }

    /// Whether the progress window is shown.
    pub fn job_shown(&self) -> bool {
        self.job.as_ref().is_some_and(|w| w.shown)
    }

    /// Whether the progress window is in front, its keys and presses its
    /// own: the Menu opened over it has them instead (#2331).
    pub(super) fn job_in_front(&self) -> bool {
        self.job_shown() && !self.grid_open()
    }

    /// What the progress window says: its title and the file in hand.
    pub fn job_text(&self) -> Option<(String, String)> {
        self.job.as_ref().filter(|w| w.shown).map(|w| (w.job.title.clone(), w.job.current.clone()))
    }

    fn job_status(&mut self, status: Status) -> bool {
        let Some(window) = self.job.as_mut() else {
            return false;
        };
        match status {
            Status::Working => {
                if !window.shown {
                    window.shown = true;
                    return true;
                }
                // Not every slice: a few times a second.
                let permille = window.job.permille();
                let (at, shown) = window.painted;
                if crate::shell::now().saturating_duration_since(at) >= Duration::from_millis(200) || permille >= shown + 20 {
                    window.painted = (crate::shell::now(), permille);
                    return true;
                }
                false
            }
            Status::Ask(name) => {
                window.waiting = true;
                let text = format!("This folder already contains a file named '{name}'.\n\nWould you like to replace the existing file with the one from the compressed folder?");
                self.dialog = Some(self.make_dialog("Confirm File Replace", &text, DialogKind::Overwrite));
                true
            }
            Status::Done(note) => {
                let window = self.job.take().expect("a job");
                self.job_done(window);
                if let Some(note) = note {
                    self.message("Compressed (zipped) Folders", &note);
                }
                true
            }
            Status::Failed(why) => {
                self.job = None;
                self.refresh();
                self.message("Compressed (zipped) Folders", &why);
                true
            }
            Status::Cancelled => {
                self.job = None;
                self.refresh();
                true
            }
        }
    }

    fn job_done(&mut self, window: JobWindow) {
        let result = window.job.result.clone();
        self.refresh();
        match (window.after, result) {
            (After::Select, Some(result)) => {
                let name = result.last().cloned().unwrap_or_default();
                let dir = result[..result.len().saturating_sub(1)].to_vec();
                let place = if self.explorer.as_ref().is_some_and(|e| e.zip.is_none() && e.path == dir) { Place::Explorer } else { Place::Desktop };
                if self.select_name(place, &name).is_some() {
                    self.ensure_visible();
                }
            }
            (After::Explore, Some(result)) => self.explore(result),
            (After::Open(file), _) => self.open_path(file, 0),
            _ => {}
        }
    }

    /// Cancel the job in progress.
    pub(super) fn cancel_job(&mut self) {
        if let Some(mut window) = self.job.take() {
            window.job.cancel();
            let had_dialog = self.dialog.take().is_some();
            self.drop_job_question_under();
            self.refresh();
            if had_dialog {
                self.dialog_closed();
            }
        }
    }

    /// The answer to "Confirm File Replace".
    pub(super) fn answer_job(&mut self, answer: Answer) {
        let Some(window) = self.job.as_mut() else {
            return;
        };
        window.waiting = false;
        if answer == Answer::Cancel {
            return self.cancel_job();
        }
        window.job.answer(answer);
        let status = window.job.step(self.job_slice);
        self.job_status(status);
    }

    /// The progress window on the screen: laid out at 100 % and drawn at
    /// the shell's scale (#1802).
    pub(super) fn job_rect(&self) -> Rect {
        let s = super::panel::Scale::shell();
        let (w, h) = (s.px(WIDTH), s.px(HEIGHT));
        Rect::sized((self.screen.0 - w) / 2, ((self.screen.1 - taskbar_height() - h) / 2).max(0), w, h)
    }

    fn job_zoom(&self) -> crate::win32::user::Zoom {
        super::panel::Scale::shell().zoom(self.job_rect())
    }

    /// Its Cancel button, laid out at 100 %.
    fn job_cancel_area(&self) -> Option<Rect> {
        self.job_shown().then(|| {
            let r = super::panel::Scale::shell().logical(self.job_rect());
            Rect::sized(r.right - 12 - 75, r.bottom - 12 - 23, 75, 23)
        })
    }

    /// The progress window's Cancel button, on the screen.
    pub fn job_cancel_rect(&self) -> Option<Rect> {
        self.job_cancel_area().map(|r| self.job_zoom().rect(r))
    }

    /// A press while the progress window shows (it is modal).
    pub(super) fn job_down(&mut self, x: i32, y: i32, button: Button) {
        if button == Button::Left && self.job_cancel_rect().is_some_and(|r| r.contains(x, y)) {
            self.cancel_job();
        }
    }

    pub(super) fn paint_job(&self, p: &mut Painter<'_>) {
        p.zoomed(self.job_zoom(), |p| self.paint_job_zoomed(p));
    }

    /// As laid out, at 100 % (#1802).
    fn paint_job_zoomed(&self, p: &mut Painter<'_>) {
        let Some(window) = self.job.as_ref().filter(|w| w.shown) else {
            return;
        };
        let job = &window.job;
        let r = super::panel::Scale::shell().logical(self.job_rect());
        let caption = Rect::new(r.left + 3, r.top + 3, r.right - 3, r.top + 3 + CAPTION);
        Self::paint_frame(p, r, caption, &job.title, Some(Art::Archive), true, &[]);
        let verb = if job.title.starts_with("Compressing") { "Compressing" } else { "Extracting" };
        let line = fit(&format!("{verb} {}", job.current), WIDTH - 32);
        p.utext(r.left + 16, r.top + 3 + CAPTION + 12, &line, theme::text(), false);
        let bar = Rect::new(r.left + 16, r.top + 3 + CAPTION + 34, r.right - 16, r.top + 3 + CAPTION + 48);
        theme::rounded_box(p, bar, 3, theme::well(), theme::border());
        let filled = (bar.width() - 4) * job.permille() as i32 / 1000;
        if filled > 0 {
            p.fill(Rect::new(bar.left + 2, bar.top + 2, bar.left + 2 + filled, bar.bottom - 2), theme::accent());
        }
        let amount = format!("{} of {}", super::about::size_text(job.done.min(job.total)), super::about::size_text(job.total));
        p.utext(r.left + 16, bar.bottom + 8, &amount, theme::text_dim(), false);
        if let Some(button) = self.job_cancel_area() {
            theme::rounded_box(p, button, 4, theme::raised(), theme::border());
            let label = "Cancel";
            p.utext(button.left + (button.width() - glyphs::width(label)) / 2, button.top + 5, label, theme::text(), false);
        }
    }
}
