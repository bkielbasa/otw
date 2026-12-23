//! Downloading OTW's own updates: what `otw-update.exe` does for OTW's
//! shell, which has no HTTPS of its own. It only brings files: OTW checks
//! the release's signature and each file's SHA-256 itself before anything
//! is installed.
//!
//! `otw-update <status file> <url> <file> [<url> <file> ...]` downloads
//! each URL (following redirects, as GitHub's release assets need) to
//! `<file>.part`, then renames it `<file>`. `http://` addresses are
//! fetched as `https://` ones are (an update repository on the local
//! network, #1769). The status file says how it
//! goes, for the shell to show:
//!
//! ```text
//! state=running|done|failed
//! done=<bytes so far, all files>
//! error=<why, when failed>
//! ```

use crate::error::{Error, Result};
use crate::source::Fetch;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The largest file brought (OTW's manifest allows no bigger).
pub const MAX_FILE: u64 = 64 << 20;
/// How often the status file is written while downloading.
const STATUS_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub url: String,
    pub file: PathBuf,
}

/// The command line: the status file and the jobs.
pub fn parse_args(args: &[String]) -> Result<(PathBuf, Vec<Job>)> {
    let (status, rest) = args
        .split_first()
        .ok_or_else(|| Error::Usage(String::from("otw-update <status file> <url> <file> [<url> <file> ...]")))?;
    if rest.is_empty() || rest.len() % 2 != 0 {
        return Err(Error::Usage(String::from("each URL needs a file to go to")));
    }
    let jobs = rest
        .chunks_exact(2)
        .map(|pair| Job { url: pair[0].clone(), file: PathBuf::from(&pair[1]) })
        .collect();
    Ok((PathBuf::from(status), jobs))
}

/// The status file's text.
pub fn status_text(state: &str, done: u64, error: Option<&str>) -> String {
    let mut text = format!("state={state}\ndone={done}\n");
    if let Some(error) = error {
        // One line.
        text.push_str(&format!("error={}\n", error.replace(['\r', '\n'], " ")));
    }
    text
}

fn write_status(path: &Path, state: &str, done: u64, error: Option<&str>) {
    let _ = std::fs::write(path, status_text(state, done, error));
}

fn part_path(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    file.with_file_name(name)
}

/// Download one file, `report` called with its bytes so far.
fn fetch_one(fetch: &dyn Fetch, job: &Job, report: &mut dyn FnMut(u64)) -> Result<u64> {
    let response = fetch.open(&job.url)?;
    if response.length.is_some_and(|n| n > MAX_FILE) {
        return Err(Error::format(format!("{} is too big", job.url)));
    }
    if let Some(dir) = job.file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = part_path(&job.file);
    let result = (|| {
        let mut out = File::create(&part)?;
        let mut body = response.body.take(MAX_FILE + 1);
        let mut buffer = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = body.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > MAX_FILE {
                return Err(Error::format(format!("{} is too big", job.url)));
            }
            out.write_all(&buffer[..n])?;
            report(done);
        }
        if response.length.is_some_and(|n| n != done) {
            return Err(Error::Http(format!("{}: the download stopped early", job.url)));
        }
        out.flush()?;
        drop(out);
        let _ = std::fs::remove_file(&job.file);
        std::fs::rename(&part, &job.file)?;
        Ok(done)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Download every job in turn, keeping `status` up to date. Stops at the
/// first failure.
pub fn run(fetch: &dyn Fetch, status: &Path, jobs: &[Job]) -> Result<u64> {
    let mut before = 0u64;
    let mut last = Instant::now();
    write_status(status, "running", 0, None);
    for job in jobs {
        let result = fetch_one(fetch, job, &mut |done| {
            if last.elapsed() >= STATUS_EVERY {
                last = Instant::now();
                write_status(status, "running", before + done, None);
            }
        });
        match result {
            Ok(size) => before += size,
            Err(error) => {
                write_status(status, "failed", before, Some(&error.to_string()));
                return Err(error);
            }
        }
    }
    write_status(status, "done", before, None);
    Ok(before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Response;
    use std::collections::HashMap;

    struct Fake(HashMap<String, Vec<u8>>);

    impl Fetch for Fake {
        fn open(&self, url: &str) -> Result<Response> {
            let body = self.0.get(url).cloned().ok_or_else(|| Error::NotFound(url.into()))?;
            Ok(Response { length: Some(body.len() as u64), body: Box::new(std::io::Cursor::new(body)) })
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("otw-fetch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn arguments_pair_urls_with_files() {
        let args: Vec<String> = ["s.txt", "http://a/1", "C:\\x\\1", "http://a/2", "C:\\x\\2"].map(String::from).to_vec();
        let (status, jobs) = parse_args(&args).unwrap();
        assert_eq!(status, PathBuf::from("s.txt"));
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[1], Job { url: "http://a/2".into(), file: PathBuf::from("C:\\x\\2") });
        assert!(parse_args(&[]).is_err());
        assert!(parse_args(&args[..2]).is_err());
        assert!(parse_args(&args[..1]).is_err());
    }

    #[test]
    fn files_are_downloaded_and_the_status_says_done() {
        let dir = temp("ok");
        let fake = Fake(HashMap::from([("u/1".to_string(), b"hello".to_vec()), ("u/2".to_string(), vec![7u8; 100_000])]));
        let jobs = vec![Job { url: "u/1".into(), file: dir.join("one") }, Job { url: "u/2".into(), file: dir.join("sub/two") }];
        let status = dir.join("status.txt");
        assert_eq!(run(&fake, &status, &jobs).unwrap(), 100_005);
        assert_eq!(std::fs::read(dir.join("one")).unwrap(), b"hello");
        assert_eq!(std::fs::read(dir.join("sub/two")).unwrap().len(), 100_000);
        assert!(!dir.join("one.part").exists());
        assert_eq!(std::fs::read_to_string(&status).unwrap(), "state=done\ndone=100005\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failure_is_in_the_status_and_leaves_no_part_file() {
        let dir = temp("fail");
        let fake = Fake(HashMap::from([("u/1".to_string(), b"hello".to_vec())]));
        let jobs = vec![Job { url: "u/1".into(), file: dir.join("one") }, Job { url: "u/missing".into(), file: dir.join("two") }];
        let status = dir.join("status.txt");
        assert!(run(&fake, &status, &jobs).is_err());
        let text = std::fs::read_to_string(&status).unwrap();
        assert!(text.starts_with("state=failed\ndone=5\nerror="), "{text}");
        assert!(text.contains("u/missing"));
        assert!(!dir.join("two").exists() && !dir.join("two.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1769: a repository on the local network serves plain http (the
    /// signature, checked in OTW, is what makes it safe), with GitHub's
    /// redirect from `latest`; the helper follows it.
    #[test]
    fn plain_http_with_a_redirect_is_downloaded() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let mut stream = stream;
                let reply = if request.starts_with("GET /releases/latest/download/otw-update.json ") {
                    String::from("HTTP/1.1 302 Found\r\nLocation: /releases/download/v1/otw-update.json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else if request.starts_with("GET /releases/download/v1/otw-update.json ") {
                    String::from("HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nmanifest")
                } else {
                    String::from("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                };
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        let dir = temp("http");
        let http = crate::source::Http::with_timeouts(Duration::from_secs(5), Duration::from_secs(5));
        let jobs = vec![Job { url: format!("http://127.0.0.1:{port}/releases/latest/download/otw-update.json"), file: dir.join("otw-update.json") }];
        assert_eq!(run(&http, &dir.join("status.txt"), &jobs).unwrap(), 8);
        assert_eq!(std::fs::read(dir.join("otw-update.json")).unwrap(), b"manifest");
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_status_is_one_line_per_field() {
        assert_eq!(status_text("failed", 3, Some("a\nb")), "state=failed\ndone=3\nerror=a b\n");
    }
}
