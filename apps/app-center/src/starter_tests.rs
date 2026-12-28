use super::*;
use crate::otw_repo::tests::{index_json, program_json, publish, repo};
use crate::repos::Repository;
use crate::source::tests::{fake_source, temp_dir};
use crate::upgrade::tests::{app, FakeSystem};
use crate::upgrade::MatchedBy;

const A: &str = "http://192.168.1.3:8766";

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

/// OTW's catalogue not published, and one added repository at [`A`].
fn repos() -> Repositories {
    let mut repos = Repositories::new();
    repos.list[0] = Repository::otw_at(None, None, true);
    repos.list.push(repo("Dev PC", A, 1));
    repos
}

fn system(apps: Vec<crate::upgrade::InstalledApp>) -> FakeSystem {
    FakeSystem { apps, ran: Vec::new(), code: 0, becomes: None }
}

#[test]
fn the_command_line_is_the_helper_s_only_after_its_argument() {
    assert!(parse_args(&strings(&[])).is_none());
    assert!(parse_args(&strings(&["--page", "updates"])).is_none());
    assert_eq!(
        parse_args(&strings(&["--starter", "C:\\Users\\A B\\s.txt", "7", "offer", "Mozilla.Firefox", "VideoLAN.VLC"])).unwrap().unwrap(),
        Args { status: PathBuf::from("C:\\Users\\A B\\s.txt"), run: "7".into(), job: Job::Offer(strings(&["Mozilla.Firefox", "VideoLAN.VLC"])) }
    );
    assert_eq!(
        parse_args(&strings(&["--starter", "s.txt", "8", "install", "7zip.7zip"])).unwrap().unwrap().job,
        Job::Install("7zip.7zip".into())
    );
    // Not whole: refused, and still the helper's (no window opens).
    for bad in [&["--starter"][..], &["--starter", "s.txt", "1"], &["--starter", "s.txt", "1", "offer"], &["--starter", "s.txt", "1", "install"], &["--starter", "s.txt", "1", "install", "a", "b"], &["--starter", "s.txt", "1", "remove", "a"]] {
        assert!(parse_args(&strings(bad)).unwrap().is_err(), "{bad:?}");
    }
}

#[test]
fn the_status_file_is_whole_lines_ended_by_end() {
    let mut status = Status { run: "7".into(), state: "running", ..Status::default() };
    assert_eq!(status_text(&status), "run=7\nstate=running\nend\n");
    status.programs = vec![
        Offer { id: "Mozilla.Firefox".into(), name: "Firefox".into(), version: "162.0.2".into(), installed: true },
        Offer { id: "A.B".into(), name: "Tab\there".into(), version: "1".into(), installed: false },
    ];
    status.state = "done";
    assert_eq!(status_text(&status), "run=7\nstate=done\nprogram=Mozilla.Firefox\tFirefox\t162.0.2\t1\nprogram=A.B\tTab here\t1\t0\nend\n");
    let installing = Status { run: "8".into(), state: "running", step: Some("downloading"), done: 10, total: Some(40), ..Status::default() };
    assert_eq!(status_text(&installing), "run=8\nstate=running\nstep=downloading\ndone=10\ntotal=40\nbeat=0\nend\n");
    let failed = Status { run: "8".into(), state: "failed", step: Some("installing"), done: 40, total: None, beat: 3, error: Some("the installer\nended with 5".into()), ..Status::default() };
    assert_eq!(status_text(&failed), "run=8\nstate=failed\nstep=installing\ndone=40\nbeat=3\nerror=the installer ended with 5\nend\n");
}

#[test]
fn an_offer_lists_what_the_repositories_have_and_marks_what_is_installed() {
    let cache = temp_dir("starter-offer");
    let mut src = fake_source(&cache);
    publish(&mut src.fetch, A, 1, &index_json(1, &[program_json("Mozilla.Firefox", "162.0", b"f"), program_json("VideoLAN.VLC", "3.0", b"v")]));
    let index = crate::catalog::load(&src, &repos(), false, 10, &mut |_| {}).unwrap().index;
    let listed = vec![
        Listed { app: app("VLC media player", "VLC media player", "VideoLAN", "3.0"), package: Some(("videolan.vlc".into(), MatchedBy::ProductCode)), available: None },
        Listed { app: app("Other", "Other", "Someone", "1"), package: None, available: None },
    ];
    // In the order asked; one the repositories do not list is left out.
    let found = offers(&index, &listed, &strings(&["VideoLAN.VLC", "Mozilla.Thunderbird", "mozilla.firefox"]));
    assert_eq!(
        found,
        [
            Offer { id: "VideoLAN.VLC".into(), name: "VideoLAN.VLC app".into(), version: "3.0".into(), installed: true },
            Offer { id: "Mozilla.Firefox".into(), name: "Mozilla.Firefox app".into(), version: "162.0".into(), installed: false },
        ]
    );
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn the_helper_writes_what_it_found_or_why_it_could_not() {
    let cache = temp_dir("starter-run");
    let mut src = fake_source(&cache);
    let status = cache.join("status").join("get-started.txt");
    let args = Args { status: status.clone(), run: "3".into(), job: Job::Offer(strings(&["Mozilla.Firefox", "Nobody.Nothing"])) };
    // Nothing answers at the repository's address, and nothing was kept
    // from before: failed, with the repository's words.
    assert_eq!(run(&src, &repos(), &mut system(Vec::new()), &args), 1);
    let text = std::fs::read_to_string(&status).unwrap();
    assert!(text.starts_with("run=3\nstate=failed\nerror=Dev PC: ") && text.ends_with("\nend\n"), "{text}");
    // Published: the one it lists, not installed.
    publish(&mut src.fetch, A, 1, &index_json(1, &[program_json("Mozilla.Firefox", "162.0", b"f")]));
    assert_eq!(run(&src, &repos(), &mut system(Vec::new()), &args), 0);
    assert_eq!(std::fs::read_to_string(&status).unwrap(), "run=3\nstate=done\nprogram=Mozilla.Firefox\tMozilla.Firefox app\t162.0\t0\nend\n");
    // An id the repositories do not list cannot be installed.
    let args = Args { status: status.clone(), run: "4".into(), job: Job::Install("Nobody.Nothing".into()) };
    assert_eq!(run(&src, &repos(), &mut system(Vec::new()), &args), 1);
    assert_eq!(std::fs::read_to_string(&status).unwrap(), "run=4\nstate=failed\nerror=Nobody.Nothing is not in the catalogue\nend\n");
    std::fs::remove_dir_all(cache).unwrap();
}
