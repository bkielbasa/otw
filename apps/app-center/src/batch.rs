//! Running several installers with one request for an administrator's
//! rights.
//!
//! Windows asks the user once per program started with "runas". To update
//! several programs with one question, the App Center writes the
//! installers' command lines into a plan file and starts itself elevated
//! with `--run-batch PLAN RESULTS`; that helper runs them one after the
//! other (they inherit its rights, so nobody is asked again) and appends a
//! line to the results file as each starts and ends. The window reads the
//! results file while it waits, to show which one is installing.
//!
//! Both files are plain text, one record per line, fields separated by
//! tabs (backslash, tab and newline escaped).

use crate::error::{Error, Result};
use crate::upgrade::Launch;

/// What happened to the installer at a position in the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchEvent {
    Started(usize),
    /// It ended with this exit code.
    Exited(usize, u32),
    /// It could not be started.
    Failed(usize, String),
}

impl BatchEvent {
    /// Its line in the results file, with the newline.
    pub fn to_line(&self) -> String {
        match self {
            BatchEvent::Started(i) => format!("started\t{i}\n"),
            BatchEvent::Exited(i, code) => format!("exited\t{i}\t{code}\n"),
            BatchEvent::Failed(i, why) => format!("failed\t{i}\t{}\n", escape(why)),
        }
    }

    fn parse(line: &str) -> Option<BatchEvent> {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["started", i] => Some(BatchEvent::Started(i.parse().ok()?)),
            ["exited", i, code] => Some(BatchEvent::Exited(i.parse().ok()?, code.parse().ok()?)),
            ["failed", i, why] => Some(BatchEvent::Failed(i.parse().ok()?, unescape(why))),
            _ => None,
        }
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

const PLAN_HEADER: &str = "# App Center batch: program<TAB>arguments, one installer a line";

/// The plan file for `launches`.
pub fn write_plan(launches: &[Launch]) -> String {
    let mut out = format!("{PLAN_HEADER}\n");
    for l in launches {
        out.push_str(&format!("{}\t{}\n", escape(&l.program), escape(&l.args)));
    }
    out
}

/// The installers a plan file lists. They run with the helper's rights, so
/// none asks for elevation again.
pub fn parse_plan(text: &str) -> Result<Vec<Launch>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((program, args)) = line.split_once('\t') else {
            return Err(Error::format(format!(
                "a batch line without arguments: {line}"
            )));
        };
        out.push(Launch {
            program: unescape(program),
            args: unescape(args),
            silent: true,
            elevate: false,
        });
    }
    Ok(out)
}

/// Runs the plan's installers in order, reporting each start and end.
pub fn run_plan(
    launches: &[Launch],
    run: &mut dyn FnMut(&Launch) -> Result<u32>,
    report: &mut dyn FnMut(BatchEvent),
) {
    for (i, launch) in launches.iter().enumerate() {
        report(BatchEvent::Started(i));
        match run(launch) {
            Ok(code) => report(BatchEvent::Exited(i, code)),
            Err(e) => report(BatchEvent::Failed(i, e.to_string())),
        }
    }
}

/// Reads a results file as it grows: each call gives the events of the
/// lines completed since the last one.
#[derive(Debug, Default)]
pub struct ResultsReader {
    consumed: usize,
}

impl ResultsReader {
    pub fn new() -> ResultsReader {
        ResultsReader::default()
    }

    /// The events in `text` (the whole file so far) not given before.
    /// A line still being written (no newline yet) waits for the next call.
    pub fn read(&mut self, text: &str) -> Vec<BatchEvent> {
        let Some(fresh) = text.get(self.consumed..) else {
            return Vec::new();
        };
        let Some(end) = fresh.rfind('\n') else {
            return Vec::new();
        };
        self.consumed += end + 1;
        fresh[..end]
            .lines()
            .filter_map(|l| BatchEvent::parse(l.trim_end_matches('\r')))
            .collect()
    }
}

/// The `--run-batch PLAN RESULTS` arguments, when the program was started
/// as the batch helper.
pub fn helper_args(args: &[String]) -> Option<(String, String)> {
    match args {
        [_, flag, plan, results, ..] if flag == "--run-batch" => {
            Some((plan.clone(), results.clone()))
        }
        _ => None,
    }
}

/// The helper's work: reads the plan, runs it with `run`, appending each
/// event to the results file as it happens. Returns how many installers
/// failed to start or exited with a non-zero code.
pub fn run_helper(
    plan: &std::path::Path,
    results: &std::path::Path,
    run: &mut dyn FnMut(&Launch) -> Result<u32>,
) -> Result<usize> {
    use std::io::Write;
    let launches = parse_plan(&std::fs::read_to_string(plan)?)?;
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(results)?;
    let mut failed = 0;
    let mut write_error = None;
    run_plan(&launches, run, &mut |event| {
        if matches!(event, BatchEvent::Failed(..) | BatchEvent::Exited(_, 1..)) {
            failed += 1;
        }
        if let Err(e) = out
            .write_all(event.to_line().as_bytes())
            .and_then(|_| out.flush())
        {
            write_error.get_or_insert(e);
        }
    });
    match write_error {
        Some(e) => Err(e.into()),
        None => Ok(failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(program: &str, args: &str) -> Launch {
        Launch {
            program: program.into(),
            args: args.into(),
            silent: true,
            elevate: true,
        }
    }

    #[test]
    fn plans_round_trip_without_asking_again() {
        let launches = vec![
            launch("C:\\Temp\\npp.8.9.9.1.Installer.x64.exe", "/S"),
            launch("msiexec.exe", "/i \"C:\\Temp\\7z.msi\" /quiet /norestart"),
            launch("C:\\odd\tname.exe", "a\\b\nc"),
        ];
        let text = write_plan(&launches);
        assert!(text.starts_with('#'));
        assert_eq!(text.lines().count(), 4, "one line each: {text}");
        let back = parse_plan(&text).unwrap();
        assert_eq!(back.len(), 3);
        for (a, b) in launches.iter().zip(&back) {
            assert_eq!(a.program, b.program);
            assert_eq!(a.args, b.args);
            // The helper is elevated already; its children inherit that.
            assert!(!b.elevate);
        }
        assert!(parse_plan("no tab here\n").is_err());
        assert!(parse_plan("# only a comment\n\n").unwrap().is_empty());
    }

    #[test]
    fn results_are_read_as_the_file_grows() {
        let mut r = ResultsReader::new();
        let mut file = String::new();
        assert!(r.read(&file).is_empty());
        file.push_str(&BatchEvent::Started(0).to_line());
        file.push_str("exited\t0");
        // Only the finished line.
        assert_eq!(r.read(&file), vec![BatchEvent::Started(0)]);
        file.push_str("\t0\n");
        assert_eq!(r.read(&file), vec![BatchEvent::Exited(0, 0)]);
        assert!(r.read(&file).is_empty());
        file.push_str(&BatchEvent::Failed(1, "not\tfound\n".into()).to_line());
        file.push_str("rubbish\n");
        assert_eq!(
            r.read(&file),
            vec![BatchEvent::Failed(1, "not\tfound\n".into())]
        );
    }

    #[test]
    fn the_helper_runs_each_in_order_and_writes_as_it_goes() {
        let dir = crate::source::tests::temp_dir("batch");
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("plan.tsv");
        let results = dir.join("results.tsv");
        std::fs::write(
            &plan,
            write_plan(&[
                launch("a.exe", "/S"),
                launch("b.exe", "/S"),
                launch("c.exe", ""),
            ]),
        )
        .unwrap();
        let mut ran = Vec::new();
        let failed = run_helper(&plan, &results, &mut |l| {
            // Each earlier line is in the file by the time the next runs.
            let so_far = std::fs::read_to_string(&results).unwrap_or_default();
            ran.push((l.program.clone(), so_far.lines().count()));
            match l.program.as_str() {
                "a.exe" => Ok(0),
                "b.exe" => Ok(2),
                _ => Err(Error::Launch("not there".into())),
            }
        })
        .unwrap();
        assert_eq!(failed, 2);
        assert_eq!(
            ran,
            vec![
                ("a.exe".into(), 1),
                ("b.exe".into(), 3),
                ("c.exe".into(), 5)
            ]
        );
        let events = ResultsReader::new().read(&std::fs::read_to_string(&results).unwrap());
        assert_eq!(
            events,
            vec![
                BatchEvent::Started(0),
                BatchEvent::Exited(0, 0),
                BatchEvent::Started(1),
                BatchEvent::Exited(1, 2),
                BatchEvent::Started(2),
                BatchEvent::Failed(2, "not there".into()),
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn helper_arguments() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            helper_args(&args(&["gui.exe", "--run-batch", "p", "r"])),
            Some(("p".into(), "r".into()))
        );
        assert_eq!(helper_args(&args(&["gui.exe"])), None);
        assert_eq!(helper_args(&args(&["gui.exe", "--run-batch", "p"])), None);
    }
}
