//! The `app-center` command-line front end.

use app_center::cli::{self, human_size, Command, Options};
use app_center::index::Index;
use app_center::manifest::{Manifest, VersionEntry};
use app_center::select::{self, Preferences};
use app_center::source::{default_cache_dir, Http, IndexOrigin, Source, DEFAULT_SOURCE};
use app_center::updater::Progress;
use app_center::upgrade::{self, Hold, State, Step, System};
use app_center::{download, resolve, search, Error, Result};
use std::io::Write;
use std::time::Instant;

/// Allocations from big blocks of the program's own (see Cargo.toml), not
/// a system heap call each.
#[cfg(windows)]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

fn main() {
    // Started elevated by itself to run installers that need an
    // administrator's rights (app_center::batch).
    #[cfg(windows)]
    if let Some(code) = app_center::winsys::helper_main() {
        std::process::exit(code);
    }
    let opts = match cli::parse(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("app-center: {e}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    if let Err(e) = run(opts) {
        eprintln!("app-center: {e}");
        std::process::exit(match e {
            Error::Usage(_) => 2,
            _ => 1,
        });
    }
}

fn load_index(src: &Source<Http>, refresh: bool) -> Result<Index> {
    let started = Instant::now();
    let (index, origin) = src.index(refresh)?;
    if origin == IndexOrigin::Downloaded {
        eprintln!(
            "Downloaded the package index ({} packages) in {:.1}s.",
            index.packages.len(),
            started.elapsed().as_secs_f32()
        );
    }
    Ok(index)
}

fn run(opts: Options) -> Result<()> {
    let src = Source::new(
        opts.source.as_deref().unwrap_or(DEFAULT_SOURCE),
        Http::new(),
        opts.cache.clone().unwrap_or_else(default_cache_dir),
    );
    match opts.command {
        Command::Help => {
            print!("{}", cli::USAGE);
            Ok(())
        }
        Command::Update => {
            let index = load_index(&src, true)?;
            println!(
                "Index updated: {} packages, cached in {}.",
                index.packages.len(),
                src.cache_dir.display()
            );
            Ok(())
        }
        Command::Search { query, limit } => {
            let index = load_index(&src, opts.refresh)?;
            let hits = search::search(&index, &query);
            if hits.is_empty() {
                println!("No package matches {query:?}.");
                return Ok(());
            }
            let shown = &hits[..hits.len().min(limit)];
            let w_name = shown
                .iter()
                .map(|h| h.package.name.chars().count().min(40))
                .max()
                .unwrap_or(4)
                .max(4);
            let w_id = shown
                .iter()
                .map(|h| h.package.id.len())
                .max()
                .unwrap_or(2)
                .max(2);
            let w_ver = shown
                .iter()
                .map(|h| h.package.latest_version.len())
                .max()
                .unwrap_or(7)
                .max(7);
            println!(
                "{:<w_name$}  {:<w_id$}  {:<w_ver$}  Match",
                "Name", "Id", "Version"
            );
            println!("{}", "-".repeat(w_name + w_id + w_ver + 13));
            for h in shown {
                let name: String = h.package.name.chars().take(40).collect();
                println!(
                    "{:<w_name$}  {:<w_id$}  {:<w_ver$}  {}",
                    name,
                    h.package.id,
                    h.package.latest_version,
                    h.kind.label()
                );
            }
            if hits.len() > shown.len() {
                println!("... and {} more (use --limit).", hits.len() - shown.len());
            }
            Ok(())
        }
        Command::Show {
            id,
            version,
            arch,
            all_versions,
        } => {
            let index = load_index(&src, opts.refresh)?;
            let package = resolve(&index, &id)?;
            let versions = src.versions(package)?;
            let entry = Source::<Http>::pick_version(&versions, version.as_deref())?;
            let manifest = src.manifest(entry)?;
            print_manifest(&manifest);
            print_installers(
                &manifest,
                &Preferences {
                    arch,
                    ..Default::default()
                },
            );
            print_versions(&versions, all_versions);
            Ok(())
        }
        Command::List => {
            let index = load_index(&src, opts.refresh)?;
            let sys = system()?;
            let (state, _) = load_state()?;
            let mut apps = sys.installed_apps();
            apps.sort_by_key(|a| a.name.to_lowercase());
            let listed = upgrade::list(&index, &apps, &state);
            let w = listed
                .iter()
                .map(|l| l.app.name.chars().count().min(40))
                .max()
                .unwrap_or(4)
                .max(4);
            let wid = listed
                .iter()
                .filter_map(|l| l.package.as_ref())
                .map(|p| p.0.len())
                .max()
                .unwrap_or(2)
                .max(2);
            let wv = listed
                .iter()
                .map(|l| l.app.version.len())
                .max()
                .unwrap_or(7)
                .max(7);
            println!(
                "{:<w$}  {:<wid$}  {:<wv$}  Available",
                "Name", "Id", "Version"
            );
            println!("{}", "-".repeat(w + wid + wv + 15));
            for l in &listed {
                let name: String = l.app.name.chars().take(40).collect();
                let id = l.package.as_ref().map(|p| p.0.as_str()).unwrap_or("");
                println!(
                    "{:<w$}  {:<wid$}  {:<wv$}  {}",
                    name,
                    id,
                    l.app.version,
                    l.available.as_deref().unwrap_or("")
                );
            }
            Ok(())
        }
        Command::Install { id, version, arch } => {
            let index = load_index(&src, opts.refresh)?;
            let package = resolve(&index, &id)?;
            let mut sys = system()?;
            let (mut state, path) = load_state()?;
            let prefs = Preferences {
                arch,
                ..Default::default()
            };
            let result = run_install(
                &src,
                sys.as_mut(),
                &mut state,
                package,
                version.as_deref(),
                None,
                &prefs,
            );
            state.save(&path)?;
            result
        }
        Command::Upgrade { id, all } => {
            let index = load_index(&src, opts.refresh)?;
            let mut sys = system()?;
            let (mut state, path) = load_state()?;
            let updates =
                upgrade::available_updates_mapped(&index, &sys.installed_apps(), &state, &mut |p| {
                    app_center::arp_version::version_list(&src, p).unwrap_or_default()
                });
            let chosen: Vec<&upgrade::Available> = match (&id, all) {
                (Some(id), _) => {
                    let package = resolve(&index, id)?;
                    let found: Vec<_> = updates.iter().filter(|u| u.id == package.id).collect();
                    if found.is_empty() {
                        println!(
                            "No update for {}: it is not installed, or it is up to date.",
                            package.id
                        );
                        return Ok(());
                    }
                    found
                }
                (None, true) => updates.iter().filter(|u| u.hold.is_none()).collect(),
                (None, false) => {
                    if updates.is_empty() {
                        println!("Every program the App Center knows is up to date.");
                        return Ok(());
                    }
                    let w = updates
                        .iter()
                        .map(|u| u.app.name.chars().count().min(40))
                        .max()
                        .unwrap_or(4)
                        .max(4);
                    let wid = updates.iter().map(|u| u.id.len()).max().unwrap_or(2).max(2);
                    let wv = updates
                        .iter()
                        .map(|u| u.app.version.len())
                        .max()
                        .unwrap_or(7)
                        .max(7);
                    println!(
                        "{:<w$}  {:<wid$}  {:<wv$}  Available",
                        "Name", "Id", "Version"
                    );
                    println!("{}", "-".repeat(w + wid + wv + 15));
                    for u in &updates {
                        let name: String = u.app.name.chars().take(40).collect();
                        let note = match u.hold {
                            Some(Hold::Pinned) => "  (pinned)",
                            Some(Hold::Skipped) => "  (skipped)",
                            None => "",
                        };
                        println!(
                            "{:<w$}  {:<wid$}  {:<wv$}  {}{note}",
                            name, u.id, u.app.version, u.available
                        );
                    }
                    println!(
                        "{} can be updated: app-center upgrade --all, or app-center upgrade <id>.",
                        updates.iter().filter(|u| u.hold.is_none()).count()
                    );
                    return Ok(());
                }
            };
            let jobs: Vec<app_center::updater::Job> = chosen
                .iter()
                .filter_map(|u| {
                    Some(app_center::updater::Job {
                        key: u.id.clone(),
                        package: index.get(&u.id)?.clone(),
                        previous: u.app.clone(),
                    })
                })
                .collect();
            for u in &chosen {
                println!(
                    "Updating {} from {} to {} ({}).",
                    u.app.name, u.app.version, u.available, u.id
                );
            }
            let dir = src.cache_dir.join("installers");
            let mut failed = 0;
            let mut last = Instant::now();
            app_center::updater::update_all(
                &src,
                sys.as_mut(),
                &jobs,
                &Preferences::default(),
                &dir,
                None,
                &mut |p| match p {
                    Progress::Downloading { key, done, total } => {
                        if last.elapsed().as_millis() >= 250 || Some(done) == total {
                            last = Instant::now();
                            eprint!("\r  {key}: {}   ", progress_text(done, total));
                            let _ = std::io::stderr().flush();
                        }
                    }
                    Progress::Downloaded { key } => {
                        eprintln!("\r  {key}: downloaded, SHA-256 verified")
                    }
                    Progress::WaitingForPermission { key } => {
                        println!("  {key}: asking for an administrator's rights")
                    }
                    Progress::Installing { key } => println!("  {key}: installing silently"),
                    Progress::Finished { key, result } => match result {
                        Ok(done) => {
                            if let Some(app) = &done.app {
                                state.record(&done.id, &done.version, &app.key);
                            }
                            println!("Updated {key} to {}.", done.version);
                        }
                        Err(e) => {
                            eprintln!("app-center: {key}: {e}");
                            failed += 1;
                        }
                    },
                    _ => {}
                },
            );
            state.save(&path)?;
            if failed > 0 {
                return Err(Error::Http(format!("{failed} update(s) failed")));
            }
            Ok(())
        }
        Command::Pin { id, pinned } => {
            let index = load_index(&src, opts.refresh)?;
            let package = resolve(&index, &id)?;
            let (mut state, path) = load_state()?;
            state.pin(&package.id, pinned);
            state.save(&path)?;
            println!(
                "{} is {}.",
                package.id,
                if pinned {
                    "pinned: upgrade --all leaves it as it is"
                } else {
                    "no longer pinned"
                }
            );
            Ok(())
        }
        Command::Skip { id, version } => {
            let index = load_index(&src, opts.refresh)?;
            let package = resolve(&index, &id)?;
            let (mut state, path) = load_state()?;
            let version = version.unwrap_or_else(|| package.latest_version.clone());
            state.skip(&package.id, &version);
            state.save(&path)?;
            println!(
                "{} {} is skipped; a newer version will be offered.",
                package.id, version
            );
            Ok(())
        }
        Command::Download {
            id,
            version,
            arch,
            dir,
            any_type,
        } => {
            let index = load_index(&src, opts.refresh)?;
            let package = resolve(&index, &id)?;
            let versions = src.versions(package)?;
            let entry = Source::<Http>::pick_version(&versions, version.as_deref())?;
            let manifest = src.manifest(entry)?;
            let prefs = Preferences {
                arch,
                allow_packaged: any_type,
                ..Default::default()
            };
            let choice = select::choose(&manifest.installers, &prefs).map_err(|e| {
                Error::NotFound(format!("{} {}: {e}", manifest.id, manifest.version))
            })?;
            let inst = choice.installer;
            println!("{} {} ({})", manifest.name, manifest.version, manifest.id);
            println!(
                "Installer: {} {}  {}",
                inst.arch_label(),
                inst.type_label(),
                inst.url
            );
            println!("Chosen because: {}", choice.reason);
            let fallback = format!("{}-{}.bin", manifest.id, manifest.version);
            let started = Instant::now();
            let mut last = Instant::now();
            let done = download::download(&src.fetch, inst, &dir, &fallback, &mut |n, total| {
                if last.elapsed().as_millis() >= 250 || Some(n) == total {
                    last = Instant::now();
                    match total {
                        Some(t) if t > 0 => eprint!(
                            "\r  {} / {} ({}%)   ",
                            human_size(n),
                            human_size(t),
                            n * 100 / t
                        ),
                        _ => eprint!("\r  {}   ", human_size(n)),
                    }
                    let _ = std::io::stderr().flush();
                }
            })?;
            eprintln!();
            println!(
                "Saved {} ({} in {:.1}s)",
                done.path.display(),
                human_size(done.size),
                started.elapsed().as_secs_f32()
            );
            println!("SHA-256 verified: {}", done.sha256);
            if let Some(sw) = &inst.silent_switch {
                println!("Silent install switch: {sw}");
            }
            // An installer whose own program OTW here cannot run (an x86
            // stub in an "arm64" entry, #1314).
            if let Err(e) = select::check_program(&done.path, &select::native_arch()) {
                println!("Note: {e}");
            }
            Ok(())
        }
    }
}

/// This machine's uninstall registry and installers.
#[cfg(windows)]
fn system() -> Result<Box<dyn System>> {
    Ok(Box::new(app_center::winsys::Windows))
}

#[cfg(not(windows))]
fn system() -> Result<Box<dyn System>> {
    Err(Error::Usage(
        "looking at installed programs needs Windows (or OTW)".into(),
    ))
}

/// "1.2 MiB / 4.0 MiB (30%)", or the bytes so far.
fn progress_text(done: u64, total: Option<u64>) -> String {
    match total {
        Some(t) if t > 0 => format!(
            "{} / {} ({}%)",
            human_size(done),
            human_size(t),
            done * 100 / t
        ),
        _ => human_size(done),
    }
}

fn load_state() -> Result<(State, std::path::PathBuf)> {
    let path = upgrade::default_state_file();
    Ok((State::load(&path)?, path))
}

/// Installs or updates one package, printing what happens.
fn run_install(
    src: &Source<Http>,
    sys: &mut dyn System,
    state: &mut State,
    package: &app_center::index::Package,
    version: Option<&str>,
    previous: Option<&upgrade::InstalledApp>,
    prefs: &Preferences,
) -> Result<()> {
    let dir = src.cache_dir.join("installers");
    let mut last = Instant::now();
    let done = upgrade::install(
        src,
        sys,
        state,
        package,
        version,
        previous,
        prefs,
        &dir,
        &mut |step| match step {
            Step::Downloading { url } => println!("Downloading {url}"),
            Step::Downloaded { done, total } => {
                if last.elapsed().as_millis() >= 250 || Some(done) == total {
                    last = Instant::now();
                    match total {
                        Some(t) if t > 0 => eprint!(
                            "\r  {} / {} ({}%)   ",
                            human_size(done),
                            human_size(t),
                            done * 100 / t
                        ),
                        _ => eprint!("\r  {}   ", human_size(done)),
                    }
                    let _ = std::io::stderr().flush();
                }
            }
            Step::Running { launch } => {
                eprintln!();
                println!(
                    "SHA-256 verified. Running {} {}",
                    launch.program, launch.args
                );
            }
            Step::Replacing { name } => {
                eprintln!();
                println!("SHA-256 verified. Replacing the files of {name}");
            }
        },
    )?;
    match &done.app {
        Some(app) => println!(
            "Installed {} {}: \"{}\" {} is in the list of installed programs.",
            done.id,
            done.version,
            app.name,
            if app.version.is_empty() {
                "(no version)"
            } else {
                &app.version
            }
        ),
        None => println!(
            "Installed {} {}, but it is not in the list of installed programs.",
            done.id, done.version
        ),
    }
    Ok(())
}

fn print_manifest(m: &Manifest) {
    println!("{} {}", m.name, m.version);
    println!("  {:<15}{}", "Id:", m.id);
    let field = |label: &str, v: Option<&str>| {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            println!("  {label:<15}{v}");
        }
    };
    field("Publisher:", Some(&m.publisher));
    field("Moniker:", m.moniker.as_deref());
    field("License:", m.license.as_deref());
    field("Homepage:", m.homepage.as_deref());
    field("Release notes:", m.release_notes_url.as_deref());
    field("Summary:", m.short_description.as_deref());
    if !m.tags.is_empty() {
        println!("  {:<15}{}", "Tags:", m.tags.join(", "));
    }
    if let Some(d) = &m.description {
        println!();
        for line in d.lines() {
            println!("  {line}");
        }
    }
}

fn print_installers(m: &Manifest, prefs: &Preferences) {
    println!("\nInstallers:");
    let chosen = select::choose(&m.installers, prefs);
    for inst in &m.installers {
        let mark = match &chosen {
            Ok(c) if std::ptr::eq(c.installer, inst) => "*",
            _ => " ",
        };
        let (support, _) = select::support(inst);
        let note = match support {
            select::Support::Runs => "",
            select::Support::NeedsMsiexec => "  (Windows Installer)",
            select::Support::Packaged => "  (packaged app: not supported)",
        };
        println!(
            " {mark} {:<8} {:<15} {}{note}",
            inst.arch_label(),
            inst.type_label(),
            inst.url
        );
    }
    match chosen {
        Ok(c) => println!("  * would be downloaded for {}: {}", prefs.arch, c.reason),
        Err(e) => println!("  Nothing to download for {}: {e}", prefs.arch),
    }
}

fn print_versions(versions: &[VersionEntry], all: bool) {
    let n = if all {
        versions.len()
    } else {
        versions.len().min(10)
    };
    let list: Vec<&str> = versions[..n].iter().map(|v| v.version.as_str()).collect();
    print!("\nVersions ({}): {}", versions.len(), list.join(", "));
    if n < versions.len() {
        print!(", ... (--versions lists all)");
    }
    println!();
}
