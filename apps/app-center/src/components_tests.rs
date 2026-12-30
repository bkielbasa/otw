use super::*;
use crate::source::tests::{temp_dir, FakeFetch};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

/// A machine: what its registry and folders hold, who signed each file it
/// is given (by content), and what it ran.
#[derive(Default)]
struct FakeHost {
    values: HashMap<(String, String), String>,
    folders: Vec<String>,
    free: Option<u64>,
    source: Option<String>,
    /// The signer of a file with these bytes; a file not here is unsigned.
    signers: HashMap<Vec<u8>, &'static str>,
    code: u32,
    /// What ran: the file's name and its arguments.
    ran: Vec<(String, String)>,
    /// Whether each file was there, whole, when it was checked.
    seen: Vec<bool>,
}

impl Host for FakeHost {
    fn value(&self, key: &str, value: &str, _user: bool) -> Option<String> {
        self.values.get(&(key.to_string(), value.to_string())).cloned()
    }
    fn folders(&self, _under: &str) -> Vec<String> {
        self.folders.clone()
    }
    fn free(&self) -> Option<u64> {
        self.free
    }
    fn test_source(&self) -> Option<String> {
        self.source.clone()
    }
    fn run_checked(&mut self, file: &Path, component: &Component, started: &mut dyn FnMut()) -> Result<u32> {
        let bytes = std::fs::read(file)?;
        self.seen.push(file.file_name().is_some_and(|n| n == component.file));
        accept(self.signers.get(&bytes).copied().ok_or(0x800B_0100), component)?;
        started();
        self.ran.push((component.file.to_string(), component.silent.to_string()));
        Ok(self.code)
    }
}

const VC64: &[u8] = b"MZ the x64 runtime";
const VC86: &[u8] = b"MZ the x86 runtime";
const FIREFOX: &[u8] = b"MZ a browser";

/// The publishers' addresses, each serving its file, and a machine that
/// knows who signed them.
fn world() -> (FakeFetch, FakeHost) {
    let mut fetch = FakeFetch::default();
    let mut host = FakeHost { free: Some(5 << 30), ..FakeHost::default() };
    for (id, bytes, signer) in [("vcredist-x64", VC64, "Microsoft Corporation"), ("vcredist-x86", VC86, "Microsoft Corporation"), ("firefox", FIREFOX, "Mozilla Corporation")] {
        fetch.files.insert(component(id).unwrap().url.to_string(), bytes.to_vec());
        host.signers.insert(bytes.to_vec(), signer);
    }
    (fetch, host)
}

fn planned(ids: &[&str]) -> Vec<&'static Component> {
    plan(&strings(ids)).unwrap()
}

fn run_events(fetch: &FakeFetch, host: &mut FakeHost, ids: &[&str], dir: &Path, cancel: &dyn Fn() -> bool) -> Vec<Event> {
    let mut events = Vec::new();
    run_plan(fetch, host, &planned(ids), dir, cancel, &mut |e| events.push(e));
    events
}

fn empty(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().count() == 0
}

#[test]
fn the_rows_are_the_issue_s_five_and_only_the_runtimes_are_ticked() {
    let ids: Vec<(&str, bool)> = COMPONENTS.iter().map(|c| (c.id, c.ticked)).collect();
    assert_eq!(ids, [("vcredist-x64", true), ("vcredist-x86", true), ("dotnet-desktop", false), ("webview2", false), ("firefox", false)]);
    for c in COMPONENTS {
        // The publisher's own address and terms, over HTTPS; a silent
        // option; a signer to hold the file to; room for the download.
        assert!(c.url.starts_with("https://") && c.terms.starts_with("https://"), "{}", c.id);
        assert!(!c.silent.is_empty() && !c.signers.is_empty() && !c.site.is_empty(), "{}", c.id);
        assert!(c.download > 0 && c.needs > c.download && c.download < MOST, "{}", c.id);
        assert!(!c.id.contains(|ch: char| ch.is_whitespace() || ch == '"') && !c.file.contains(['\\', '/', ' ']), "{}", c.id);
        let microsoft = c.signers == MICROSOFT;
        assert_eq!(microsoft, c.url.contains("aka.ms/") || c.url.contains("go.microsoft.com/"), "{}", c.id);
        assert_eq!(!microsoft, c.url.contains("download.mozilla.org/"), "{}", c.id);
    }
}

#[test]
fn a_component_is_installed_by_its_publisher_s_own_mark() {
    let mut host = FakeHost::default();
    let state = |host: &FakeHost| -> Vec<bool> { look(host).iter().map(|l| l.installed).collect() };
    assert_eq!(state(&host), [false; 5]);
    host.values.insert(("SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x64".into(), "Version".into()), "v14.44.35211.00".into());
    // WebView2's version of nothing, and a .NET of another version: not
    // installed.
    host.values.insert(("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}".into(), "pv".into()), "0.0.0.0".into());
    host.folders = strings(&["8.0.11"]);
    assert_eq!(state(&host), [true, false, false, false, false]);
    host.values.insert(("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}".into(), "pv".into()), "131.0.2903.86".into());
    host.folders = strings(&["8.0.11", "10.0.1"]);
    host.values.insert(("SOFTWARE\\Mozilla\\Mozilla Firefox".into(), "CurrentVersion".into()), "133.0 (x64 en-US)".into());
    assert_eq!(state(&host), [true, false, true, true, true]);
}

#[test]
fn the_signer_must_be_the_publisher_and_the_chain_good() {
    let vc = component("vcredist-x64").unwrap();
    let firefox = component("firefox").unwrap();
    assert!(accept(Ok("Microsoft Corporation"), vc).is_ok());
    assert!(accept(Ok("Mozilla Corporation"), firefox).is_ok());
    // Another publisher's good signature, a look-alike name, no signature.
    for signed in [Ok("Mozilla Corporation"), Ok("Microsoft Corporation "), Ok("microsoft corporation"), Ok(""), Err(0x800B_0100), Err(0x800B_0109)] {
        let refused = accept(signed, vc).unwrap_err();
        assert!(matches!(refused, Error::Untrusted(_)), "{signed:?}");
        assert!(refused.to_string().contains("deleted, not run"), "{refused}");
    }
    assert!(accept(Ok("Microsoft Corporation"), firefox).is_err());
}

#[test]
fn each_file_is_fetched_from_its_publisher_checked_run_silently_and_deleted() {
    let dir = temp_dir("components-ok");
    let (fetch, mut host) = world();
    let events = run_events(&fetch, &mut host, &["vcredist-x64", "firefox"], &dir, &|| false);
    assert_eq!(*fetch.requests.borrow(), ["https://aka.ms/vc14/vc_redist.x64.exe", "https://download.mozilla.org/?product=firefox-latest-ssl&os=win64&lang=en-US"]);
    assert_eq!(host.ran, [("vc_redist.x64.exe".to_string(), "/install /quiet /norestart".to_string()), ("firefox-setup.exe".to_string(), "/S".to_string())]);
    assert_eq!(host.seen, [true, true]);
    let n = VC64.len() as u64;
    assert_eq!(events[..5], [Event::Downloading(0, 0, Some(n)), Event::Downloading(0, n, Some(n)), Event::Checking(0), Event::Started(0), Event::Installed(0)]);
    assert_eq!(events.last(), Some(&Event::Installed(1)));
    assert!(empty(&dir), "nothing is kept");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_fails_the_check_is_deleted_and_never_run() {
    let dir = temp_dir("components-bad");
    let (mut fetch, mut host) = world();
    // The address gives something else: unsigned, then another
    // publisher's.
    fetch.files.insert(component("vcredist-x64").unwrap().url.to_string(), b"MZ not the runtime".to_vec());
    fetch.files.insert(component("vcredist-x86").unwrap().url.to_string(), FIREFOX.to_vec());
    let events = run_events(&fetch, &mut host, &["vcredist-x64", "vcredist-x86", "firefox"], &dir, &|| false);
    let refused: Vec<usize> = events.iter().filter_map(|e| if let Event::Refused(i, _) = e { Some(*i) } else { None }).collect();
    assert_eq!(refused, [0, 1]);
    assert!(!events.contains(&Event::Started(0)) && !events.contains(&Event::Started(1)));
    // The one after them still installs.
    assert_eq!(host.ran, [("firefox-setup.exe".to_string(), "/S".to_string())]);
    assert_eq!(events.last(), Some(&Event::Installed(2)));
    assert!(empty(&dir), "the refused files are gone");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_network_and_a_failed_installer_fail_their_row_only() {
    let dir = temp_dir("components-fail");
    let (mut fetch, mut host) = world();
    fetch.files.remove(component("vcredist-x64").unwrap().url);
    host.code = 1603;
    let events = run_events(&fetch, &mut host, &["vcredist-x64", "vcredist-x86"], &dir, &|| false);
    assert!(matches!(&events[0], Event::Failed(0, why) if why.contains("not found")), "{events:?}");
    assert!(matches!(events.last(), Some(Event::Failed(1, why)) if why.contains("1603")), "{events:?}");
    assert_eq!(host.ran.len(), 1);
    assert!(empty(&dir));
    // A restart wanted, or a newer one there already: installed.
    assert!([0, 3010, 1641, 1638].into_iter().all(succeeded) && ![1, 1602, 1603].into_iter().any(succeeded));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_is_installed_already_is_not_fetched_again() {
    let dir = temp_dir("components-there");
    let (fetch, mut host) = world();
    host.values.insert(("SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x64".into(), "Version".into()), "v14.44".into());
    let events = run_events(&fetch, &mut host, &["vcredist-x64"], &dir, &|| false);
    assert_eq!(events, [Event::Installed(0)]);
    assert!(fetch.requests.borrow().is_empty() && host.ran.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cancelling_stops_the_download_leaves_nothing_and_starts_no_more() {
    let dir = temp_dir("components-cancel");
    let (mut fetch, mut host) = world();
    fetch.files.insert(component("vcredist-x64").unwrap().url.to_string(), vec![7u8; 400_000]);
    // Asked while the first one downloads.
    let asked = Cell::new(0);
    let cancel = || {
        asked.set(asked.get() + 1);
        asked.get() > 2
    };
    let events = run_events(&fetch, &mut host, &["vcredist-x64", "vcredist-x86", "firefox"], &dir, &cancel);
    assert_eq!(events.iter().filter(|e| matches!(e, Event::Cancelled(_))).cloned().collect::<Vec<_>>(), [Event::Cancelled(0), Event::Cancelled(1), Event::Cancelled(2)]);
    assert!(host.ran.is_empty() && host.seen.is_empty());
    assert_eq!(fetch.requests.borrow().len(), 1, "the rows after it were not fetched");
    assert!(empty(&dir), "no partial file stays");
    // The next run (the page opened again, Install pressed) does it all.
    let (fetch, mut host) = world();
    let events = run_events(&fetch, &mut host, &["vcredist-x64", "vcredist-x86"], &dir, &|| false);
    assert_eq!(host.ran.len(), 2);
    assert_eq!(events.last(), Some(&Event::Installed(1)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_left_by_a_power_cut_is_not_run_but_fetched_again() {
    let dir = temp_dir("components-left");
    let (fetch, mut host) = world();
    std::fs::write(dir.join("vc_redist.x64.exe"), b"MZ half a file").unwrap();
    std::fs::write(dir.join("vc_redist.x64.exe.part"), b"MZ ha").unwrap();
    let events = run_events(&fetch, &mut host, &["vcredist-x64"], &dir, &|| false);
    assert_eq!(events.last(), Some(&Event::Installed(0)));
    assert_eq!(host.ran.len(), 1);
    assert!(empty(&dir));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_test_source_changes_the_address_not_the_check() {
    let dir = temp_dir("components-source");
    let (mut fetch, mut host) = world();
    host.source = Some("http://10.0.2.2:8000/".into());
    fetch.files.insert("http://10.0.2.2:8000/vc_redist.x64.exe".into(), VC64.to_vec());
    fetch.files.insert("http://10.0.2.2:8000/firefox-setup.exe".into(), b"MZ somebody's".to_vec());
    let events = run_events(&fetch, &mut host, &["vcredist-x64", "firefox"], &dir, &|| false);
    assert_eq!(*fetch.requests.borrow(), ["http://10.0.2.2:8000/vc_redist.x64.exe", "http://10.0.2.2:8000/firefox-setup.exe"]);
    assert_eq!(host.ran.len(), 1);
    assert!(matches!(events.last(), Some(Event::Refused(1, _))));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plan_names_components_only() {
    assert_eq!(planned(&["firefox", "vcredist-x86"]).iter().map(|c| c.id).collect::<Vec<_>>(), ["firefox", "vcredist-x86"]);
    for bad in [&[][..], &["firefox", "firefox"], &["Firefox"], &["C:\\x.exe"], &["vcredist-x64", "https://example.test/x.exe"], &["vcredist-x64 /x"]] {
        assert!(matches!(plan(&strings(bad)), Err(Error::Untrusted(_))), "{bad:?}");
    }
    // The elevated helper with such a plan runs nothing and writes nothing.
    let dir = temp_dir("components-plan");
    let (fetch, mut host) = world();
    let args = HelperArgs { results: dir.join("results.tsv"), cancel: dir.join("cancel"), ids: strings(&["vcredist-x64", "..\\x"]) };
    assert!(run_helper(&args, &fetch, &mut host, &dir).is_err());
    assert!(host.ran.is_empty() && fetch.requests.borrow().is_empty() && empty(&dir));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_elevated_helper_writes_its_events_to_a_new_file_and_stops_for_the_cancel_file() {
    let dir = temp_dir("components-helper");
    let safe = dir.join("safe");
    std::fs::create_dir_all(&safe).unwrap();
    let (fetch, mut host) = world();
    let args = helper_args(&strings(&["--run-components", dir.join("results.tsv").to_str().unwrap(), dir.join("cancel").to_str().unwrap(), "vcredist-x64", "firefox"])).unwrap();
    assert_eq!(args.ids, ["vcredist-x64", "firefox"]);
    assert!(helper_args(&strings(&["--components", "a", "1", "look"])).is_none());
    assert_eq!(run_helper(&args, &fetch, &mut host, &safe).unwrap(), 0);
    let text = std::fs::read_to_string(&args.results).unwrap();
    let mut reader = EventReader::default();
    // Read as it grows: a line not ended yet waits.
    let cut = text.find("checking").unwrap() + 4;
    let mut events = reader.read(&text[..cut]);
    events.extend(reader.read(&text));
    assert_eq!(events.iter().filter(|e| matches!(e, Event::Installed(_))).count(), 2);
    assert_eq!(events.iter().filter(|e| matches!(e, Event::Checking(_))).count(), 2);
    // A results file that is there already is not written through.
    assert!(run_helper(&args, &fetch, &mut host, &safe).is_err());
    // With the cancel file there, nothing is fetched.
    std::fs::remove_file(&args.results).unwrap();
    std::fs::write(&args.cancel, b"").unwrap();
    let (fetch, mut host) = world();
    assert_eq!(run_helper(&args, &fetch, &mut host, &safe).unwrap(), 2);
    assert!(fetch.requests.borrow().is_empty() && host.ran.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn events_keep_their_words_through_the_results_file() {
    for event in [Event::Downloading(1, 5, None), Event::Downloading(0, 5, Some(9)), Event::Checking(2), Event::Started(0), Event::Installed(4), Event::Failed(1, "a\tb\\c\nd".into()), Event::Refused(0, "not signed".into()), Event::Cancelled(3), Event::Beat] {
        let line = event.to_line();
        assert_eq!(Event::parse(line.trim_end_matches('\n')), Some(event), "{line:?}");
    }
    assert_eq!(Event::parse("ran\t0"), None);
}

#[test]
fn the_command_line_is_the_helper_s_only_after_its_argument() {
    assert!(parse_args(&strings(&[])).is_none());
    assert!(parse_args(&strings(&["--starter", "s.txt", "1", "offer", "a"])).is_none());
    assert_eq!(parse_args(&strings(&["--components", "C:\\Users\\A B\\c.txt", "7", "look"])).unwrap().unwrap(), Args { status: PathBuf::from("C:\\Users\\A B\\c.txt"), run: "7".into(), job: Job::Look });
    assert_eq!(parse_args(&strings(&["--components", "c.txt", "8", "install", "vcredist-x64", "firefox"])).unwrap().unwrap().job, Job::Install(strings(&["vcredist-x64", "firefox"])));
    for bad in [&["--components"][..], &["--components", "c.txt", "1"], &["--components", "c.txt", "1", "look", "x"], &["--components", "c.txt", "1", "install"], &["--components", "c.txt", "1", "remove", "firefox"]] {
        assert!(parse_args(&strings(bad)).unwrap().is_err(), "{bad:?}");
    }
}

/// The elevated helper run in place: what the user's side hears is what
/// [`run_plan`] reports. `declined`: the user said no.
struct InPlace<'a> {
    fetch: &'a FakeFetch,
    host: RefCell<FakeHost>,
    safe: PathBuf,
    declined: bool,
    asked: usize,
    /// Whether a cancel was seen when the helper started.
    cancelled: Option<bool>,
}

impl Elevate for InPlace<'_> {
    fn run(&mut self, ids: &[String], cancel: &dyn Fn() -> bool, report: &mut dyn FnMut(Event)) -> Result<()> {
        self.asked += 1;
        if self.declined {
            return Err(Error::Declined);
        }
        self.cancelled = Some(cancel());
        run_plan(self.fetch, &mut *self.host.borrow_mut(), &plan(ids)?, &self.safe, cancel, report);
        report(Event::Beat);
        Ok(())
    }
}

fn args(dir: &Path, run: &str, job: Job) -> Args {
    Args { status: dir.join("components.txt"), run: run.into(), job }
}

fn said(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("components.txt")).unwrap()
}

#[test]
fn look_lists_every_row_with_its_site_sizes_terms_and_the_free_room_without_the_network() {
    let dir = temp_dir("components-look");
    let (fetch, mut host) = world();
    host.values.insert(("SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x86".into(), "Version".into()), "v14.44".into());
    let mut elevate = InPlace { fetch: &fetch, host: RefCell::new(FakeHost::default()), safe: dir.clone(), declined: false, asked: 0, cancelled: None };
    assert_eq!(run(&host, &mut elevate, &args(&dir, "3", Job::Look)), 0);
    let text = said(&dir);
    assert!(text.starts_with("run=3\nstate=done\nfree=5368709120\n") && text.ends_with("end\n"), "{text}");
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("component=")).collect();
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0], "component=vcredist-x64\tMicrosoft Visual C++ Redistributable (x64)\taka.ms (Microsoft)\t26214400\t94371840\thttps://aka.ms/VCRedistLicense\t1\t0");
    assert!(lines[1].ends_with("\t1\t1") && lines[4].ends_with("https://www.mozilla.org/about/legal/terms/firefox/\t0\t0"), "{lines:?}");
    assert!(!text.contains("row=") && !text.contains("beat="));
    assert!(fetch.requests.borrow().is_empty() && elevate.asked == 0, "looking asks nobody");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn install_asks_once_for_the_whole_list_and_says_how_each_row_ended() {
    let dir = temp_dir("components-install");
    let safe = dir.join("safe");
    std::fs::create_dir_all(&safe).unwrap();
    let (mut fetch, host) = world();
    fetch.files.insert(component("vcredist-x86").unwrap().url.to_string(), b"MZ unsigned".to_vec());
    let (_, user_side) = world();
    let mut elevate = InPlace { fetch: &fetch, host: RefCell::new(host), safe: safe.clone(), declined: false, asked: 0, cancelled: None };
    let job = Job::Install(strings(&["vcredist-x64", "vcredist-x86", "firefox"]));
    assert_eq!(run(&user_side, &mut elevate, &args(&dir, "4", job)), 0);
    assert_eq!(elevate.asked, 1, "one request for the three");
    let text = said(&dir);
    assert!(text.contains("state=done\n") && text.contains("beat=1\n"), "{text}");
    let rows: Vec<&str> = text.lines().filter(|l| l.starts_with("row=")).collect();
    assert_eq!(rows[0], "row=vcredist-x64\tinstalled\t0\t\t");
    assert!(rows[1].starts_with("row=vcredist-x86\tfailed\t0\t\tthe file from aka.ms (Microsoft) has no good signature"), "{rows:?}");
    assert_eq!(rows[2], "row=firefox\tinstalled\t0\t\t");
    assert_eq!(text.lines().filter(|l| l.starts_with("component=")).count(), 5, "and what is installed now");
    assert_eq!(elevate.host.borrow().ran.len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_refused_request_installs_nothing_and_says_so() {
    let dir = temp_dir("components-declined");
    let (fetch, host) = world();
    let (_, user_side) = world();
    let mut elevate = InPlace { fetch: &fetch, host: RefCell::new(host), safe: dir.clone(), declined: true, asked: 0, cancelled: None };
    assert_eq!(run(&user_side, &mut elevate, &args(&dir, "5", Job::Install(strings(&["vcredist-x64"])))), 1);
    let text = said(&dir);
    assert!(text.contains("state=failed\n") && text.contains("error=You did not allow the changes, so nothing was installed.\n"), "{text}");
    assert!(text.contains("row=vcredist-x64\tcancelled\t"), "{text}");
    assert!(fetch.requests.borrow().is_empty() && elevate.host.borrow().ran.is_empty());
    // An id that is no component: nobody is even asked.
    let mut elevate = InPlace { fetch: &fetch, host: RefCell::new(FakeHost::default()), safe: dir.clone(), declined: false, asked: 0, cancelled: None };
    assert_eq!(run(&user_side, &mut elevate, &args(&dir, "6", Job::Install(strings(&["C:\\evil.exe"])))), 1);
    assert_eq!(elevate.asked, 0);
    assert!(said(&dir).contains("state=failed\n"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_shell_s_cancel_file_stops_its_own_run_only_and_is_cleared() {
    let dir = temp_dir("components-cancel-file");
    let (fetch, host) = world();
    let (_, user_side) = world();
    let status = dir.join("components.txt");
    assert_eq!(cancel_file(&status), dir.join("components.txt.cancel"));
    // An older run's cancel does not stop this one.
    std::fs::write(cancel_file(&status), "6\n").unwrap();
    assert!(cancel_asked(&status, "6") && !cancel_asked(&status, "7"));
    let mut elevate = InPlace { fetch: &fetch, host: RefCell::new(host), safe: dir.join("safe"), declined: false, asked: 0, cancelled: None };
    std::fs::create_dir_all(dir.join("safe")).unwrap();
    assert_eq!(run(&user_side, &mut elevate, &args(&dir, "7", Job::Install(strings(&["vcredist-x64"])))), 0);
    assert_eq!(elevate.cancelled, Some(false));
    assert!(said(&dir).contains("row=vcredist-x64\tinstalled\t"));
    assert!(!cancel_file(&status).exists(), "cleared when the run ends");
    // This run's cancel does.
    std::fs::write(cancel_file(&status), "8").unwrap();
    assert_eq!(run(&user_side, &mut elevate, &args(&dir, "8", Job::Install(strings(&["vcredist-x86", "firefox"])))), 0);
    assert_eq!(elevate.cancelled, Some(true));
    let text = said(&dir);
    assert!(text.contains("row=vcredist-x86\tcancelled\t") && text.contains("row=firefox\tcancelled\t"), "{text}");
    assert_eq!(elevate.host.borrow().ran.len(), 1, "only the first run's");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_download_loop_is_the_app_center_s_one_and_cleans_up_after_itself() {
    let dir = temp_dir("components-stream");
    let mut fetch = FakeFetch::default();
    fetch.files.insert("https://dl.test/big".into(), vec![1u8; 100_000]);
    let part = dir.join("big.part");
    // Larger than it may be: stopped, and the partial file deleted.
    let err = download::stream(&fetch, "https://dl.test/big", &part, Some((50_000, "a component may have")), &mut |_, _| {}, None).unwrap_err();
    assert!(matches!(&err, Error::Untrusted(why) if why.contains("larger than the 50000 bytes a component may have")), "{err}");
    assert!(empty(&dir));
    let streamed = download::stream(&fetch, "https://dl.test/big", &part, None, &mut |_, _| {}, None).unwrap();
    assert_eq!((streamed.size, streamed.sha256), (100_000, crate::hash::sha256_hex(&vec![1u8; 100_000])));
    assert!(part.exists());
    std::fs::remove_dir_all(dir).unwrap();
}
