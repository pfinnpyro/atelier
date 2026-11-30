//! Turns Word documents into PDFs.
//!
//! Atelier has no layout engine for Word files of its own, so the work is
//! handed to LibreOffice, run headless. Each run gets a fresh LibreOffice
//! profile of its own, which:
//!
//! - keeps it apart from a LibreOffice the person has open (a shared
//!   profile makes the second instance quietly do nothing);
//! - lets several conversions run at once, as Explorer starts one per file
//!   picked;
//! - pins the security settings: macros never run, whatever the document
//!   or the person's own LibreOffice settings say, and untrusted links to
//!   other files are not followed.
//!
//! Files are converted one at a time, each into a staging folder, and only
//! then moved to where they belong, so a failed run never leaves half a
//! PDF and two inputs can never overwrite each other's output.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The extensions taken as Word documents (and the formats Word saves that
/// LibreOffice reads as well as it reads Word's own).
pub const WORD_EXTENSIONS: &[&str] = &["docx", "doc", "docm", "dotx", "dotm", "dot", "rtf", "odt"];

/// The environment variable that names LibreOffice's `soffice` directly,
/// for an install in a place Atelier does not look.
pub const SOFFICE_VARIABLE: &str = "ATELIER_SOFFICE";

/// Where to send the person when LibreOffice is missing.
pub const DOWNLOAD_URL: &str = "https://www.libreoffice.org/download/";

/// How long one file may take before LibreOffice is stopped.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);

/// Whether a path names a Word document, going by its extension. Word's
/// lock files (`~$name.docx`, left beside an open document) are not.
pub fn is_word_file(path: &Path) -> bool {
    let word = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| WORD_EXTENSIONS.iter().any(|w| e.eq_ignore_ascii_case(w)));
    let lock = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("~$"));
    word && !lock
}

/// The message for when LibreOffice cannot be found.
pub fn not_installed_message() -> String {
    format!(
        "Converting Word files needs LibreOffice, which was not found. Install it \
         from {DOWNLOAD_URL} (it is free), or set {SOFFICE_VARIABLE} to the path \
         of its soffice program."
    )
}

/// Finds LibreOffice's `soffice`: where [`SOFFICE_VARIABLE`] says, on the
/// `PATH`, or in the places its installers put it.
pub fn find_office() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(SOFFICE_VARIABLE) {
        let named = PathBuf::from(named);
        if named.is_file() {
            return Some(named);
        }
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        for name in program_names() {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    install_locations().into_iter().find(|p| p.is_file())
}

/// `soffice.com` on Windows waits for the conversion to finish and passes
/// its exit status on; `soffice.exe` may return at once.
fn program_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["soffice.com", "soffice.exe"]
    } else {
        &["soffice", "libreoffice"]
    }
}

fn install_locations() -> Vec<PathBuf> {
    let mut found = Vec::new();
    if cfg!(windows) {
        let mut roots: Vec<PathBuf> = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(local).join("Programs"));
        }
        roots.extend([r"C:\Program Files", r"C:\Program Files (x86)"].map(PathBuf::from));
        for root in roots {
            // "LibreOffice", and older side-by-side installs such as
            // "LibreOffice 7".
            for dir in matching_dirs(&root, "LibreOffice") {
                for name in program_names() {
                    found.push(dir.join("program").join(name));
                }
            }
        }
    } else if cfg!(target_os = "macos") {
        let mut apps = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            apps.push(PathBuf::from(home).join("Applications"));
        }
        for dir in apps {
            for app in matching_dirs(&dir, "LibreOffice") {
                found.push(app.join("Contents/MacOS/soffice"));
            }
        }
    } else {
        found.extend(
            [
                "/usr/bin/soffice",
                "/usr/local/bin/soffice",
                "/usr/lib/libreoffice/program/soffice",
                "/usr/lib64/libreoffice/program/soffice",
                "/snap/bin/libreoffice",
                "/var/lib/flatpak/exports/bin/org.libreoffice.LibreOffice",
            ]
            .map(PathBuf::from),
        );
        for dir in matching_dirs(Path::new("/opt"), "libreoffice") {
            found.push(dir.join("program/soffice"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            found.push(
                PathBuf::from(home)
                    .join(".local/share/flatpak/exports/bin/org.libreoffice.LibreOffice"),
            );
        }
    }
    found
}

/// The folders in `root` whose names start with `prefix`, ignoring case,
/// the plain name first.
fn matching_dirs(root: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_lowercase().starts_with(&prefix.to_lowercase()))
        })
        .collect();
    dirs.sort_by_key(|p| p.as_os_str().len());
    dirs
}

/// One file to convert, and the PDF to make of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub input: PathBuf,
    pub output: PathBuf,
}

/// Works out what to convert. Each input is a Word file or a folder of
/// them (with `recursive`, its subfolders too). The PDFs go beside their
/// originals, or into `out_dir`, keeping subfolders under the folder they
/// were found in. Files that are not Word documents are passed over when
/// they are found in a folder, and are an error when named directly.
pub fn plan(
    inputs: &[PathBuf],
    out_dir: Option<&Path>,
    recursive: bool,
) -> Result<Vec<Job>, String> {
    let mut jobs = Vec::new();
    for input in inputs {
        if input.is_dir() {
            let mut files = Vec::new();
            walk(input, recursive, &mut files)
                .map_err(|e| format!("cannot read folder {}: {e}", input.display()))?;
            files.sort();
            for file in files {
                let relative = file
                    .parent()
                    .and_then(|p| p.strip_prefix(input).ok())
                    .unwrap_or(Path::new(""));
                let folder = match out_dir {
                    Some(out) => out.join(relative),
                    None => file.parent().unwrap_or(Path::new("")).to_path_buf(),
                };
                jobs.push(Job {
                    output: folder.join(pdf_name(&file)),
                    input: file,
                });
            }
        } else if input.is_file() {
            if !is_word_file(input) {
                return Err(format!(
                    "{} is not a Word document (.{})",
                    input.display(),
                    WORD_EXTENSIONS.join(", .")
                ));
            }
            let folder = match out_dir {
                Some(out) => out.to_path_buf(),
                None => input.parent().unwrap_or(Path::new("")).to_path_buf(),
            };
            jobs.push(Job {
                output: folder.join(pdf_name(input)),
                input: input.clone(),
            });
        } else {
            return Err(format!("{} does not exist", input.display()));
        }
    }
    Ok(jobs)
}

fn walk(dir: &Path, recursive: bool, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            if recursive {
                walk(&path, recursive, out)?;
            }
        } else if is_word_file(&path) {
            out.push(path);
        }
    }
    Ok(())
}

/// `report.docx` becomes `report.pdf`.
pub fn pdf_name(input: &Path) -> OsString {
    let mut name = input.file_stem().unwrap_or_default().to_os_string();
    name.push(".pdf");
    name
}

/// How one file went.
#[derive(Debug)]
pub enum Outcome {
    Converted,
    /// The PDF was already there, and overwriting was not asked for.
    Exists,
    /// Another file in the same run makes the same PDF (`a.doc` beside
    /// `a.docx`); the first one listed wins.
    SameOutput(PathBuf),
    Failed(String),
}

/// Runs LibreOffice to convert files. Holds the private profile, which is
/// removed when the converter is dropped.
pub struct Converter {
    soffice: PathBuf,
    work: PathBuf,
    pub timeout: Duration,
}

impl Converter {
    /// A converter using the LibreOffice [`find_office`] finds.
    pub fn new() -> Result<Self, String> {
        let soffice = find_office().ok_or_else(not_installed_message)?;
        Self::with_office(soffice)
    }

    pub fn with_office(soffice: PathBuf) -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let work = std::env::temp_dir().join(format!(
            "atelier-convert-{}-{nanos:08x}",
            std::process::id()
        ));
        let user = work.join("profile").join("user");
        std::fs::create_dir_all(&user)
            .map_err(|e| format!("cannot make a working folder in {}: {e}", work.display()))?;
        std::fs::write(user.join("registrymodifications.xcu"), PROFILE_SETTINGS)
            .map_err(|e| format!("cannot set up LibreOffice's profile: {e}"))?;
        Ok(Converter {
            soffice,
            work,
            timeout: DEFAULT_TIMEOUT,
        })
    }

    /// The `soffice` this converter runs.
    pub fn office(&self) -> &Path {
        &self.soffice
    }

    /// Converts every job in turn, calling `done` after each.
    pub fn run(
        &self,
        jobs: &[Job],
        overwrite: bool,
        mut done: impl FnMut(&Job, &Outcome),
    ) -> Vec<Outcome> {
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut first: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut outcomes = Vec::with_capacity(jobs.len());
        for job in jobs {
            let key = comparable(&job.output);
            let outcome = if !claimed.insert(key.clone()) {
                let by = first
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, input)| input.clone())
                    .unwrap_or_default();
                Outcome::SameOutput(by)
            } else {
                first.push((key, job.input.clone()));
                if job.output.exists() && !overwrite {
                    Outcome::Exists
                } else {
                    match self.convert(&job.input, &job.output, overwrite) {
                        Ok(()) => Outcome::Converted,
                        Err(e) => Outcome::Failed(e),
                    }
                }
            };
            done(job, &outcome);
            outcomes.push(outcome);
        }
        outcomes
    }

    /// Converts one file to `output`. Without `overwrite`, an existing file
    /// at `output` is left alone and is an error.
    pub fn convert(&self, input: &Path, output: &Path, overwrite: bool) -> Result<(), String> {
        let input = std::fs::canonicalize(input)
            .map_err(|e| format!("cannot read {}: {e}", input.display()))?;
        let staging = self.work.join("out");
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let log = self.work.join("soffice.log");
        let log_file = std::fs::File::create(&log).map_err(|e| e.to_string())?;
        let log_err = log_file.try_clone().map_err(|e| e.to_string())?;

        let mut command = Command::new(&self.soffice);
        command
            .arg(format!(
                "-env:UserInstallation={}",
                file_url(&self.work.join("profile"))
            ))
            .args([
                "--headless",
                "--invisible",
                "--norestore",
                "--nolockcheck",
                "--nodefault",
                "--nologo",
                "--convert-to",
                "pdf",
                "--outdir",
            ])
            .arg(&staging)
            .arg(&input)
            .stdin(Stdio::null())
            .stdout(log_file)
            .stderr(log_err);
        hide_window(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| format!("cannot start LibreOffice ({}): {e}", self.soffice.display()))?;
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "LibreOffice took longer than {} seconds and was stopped",
                        self.timeout.as_secs()
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(format!("lost track of LibreOffice: {e}")),
            }
        };
        let made = staging.join(pdf_name(&input));
        if !made.is_file() {
            let mut said = String::new();
            if let Ok(mut f) = std::fs::File::open(&log) {
                let _ = f.by_ref().take(4096).read_to_string(&mut said);
            }
            let said = said
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.starts_with("convert "))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(if said.is_empty() {
                format!("LibreOffice could not convert it ({status})")
            } else {
                format!("LibreOffice could not convert it: {said}")
            });
        }
        let mut head = [0u8; 5];
        let pdf = std::fs::File::open(&made)
            .and_then(|mut f| f.read_exact(&mut head))
            .is_ok()
            && &head == b"%PDF-";
        if !pdf {
            return Err("LibreOffice did not produce a PDF".into());
        }
        if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot make folder {}: {e}", parent.display()))?;
        }
        place(&made, output, overwrite)
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

/// Moves the finished PDF into place. A new file is created only if none
/// is there (so a file that appeared meanwhile is not clobbered); an
/// overwrite goes through a temporary file beside the target and a rename.
fn place(made: &Path, output: &Path, overwrite: bool) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("cannot write {}: {e}", output.display());
    if overwrite {
        let mut temporary = output.as_os_str().to_os_string();
        temporary.push(".atelier-part");
        let temporary = PathBuf::from(temporary);
        std::fs::copy(made, &temporary).map_err(fail)?;
        std::fs::rename(&temporary, output).map_err(|e| {
            let _ = std::fs::remove_file(&temporary);
            fail(e)
        })
    } else {
        let mut target = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)
            .map_err(fail)?;
        let copied = std::fs::File::open(made)
            .and_then(|mut source| std::io::copy(&mut source, &mut target))
            .and_then(|_| target.sync_all());
        if let Err(e) = copied {
            drop(target);
            let _ = std::fs::remove_file(output);
            return Err(fail(e));
        }
        Ok(())
    }
}

/// A path as compared for "the same file": Windows and the Mac ignore
/// case in file names.
fn comparable(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if cfg!(any(windows, target_os = "macos")) {
        PathBuf::from(absolute.to_string_lossy().to_lowercase())
    } else {
        absolute
    }
}

/// A `file:` URL for a local folder, as LibreOffice's `-env:` wants it.
fn file_url(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let mut url = String::from("file://");
    if !path.starts_with('/') {
        // C:/Users/... becomes file:///C:/Users/...
        url.push('/');
    }
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                url.push(byte as char)
            }
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}

#[cfg(not(windows))]
fn hide_window(_: &mut Command) {}

/// The private profile's settings: never run macros (and refuse to lower
/// that), and do not load linked content from untrusted places.
const PROFILE_SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="FirstRun" oor:op="fuse"><value>false</value></prop></item>
</oor:items>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atelier-convert-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn knows_word_files() {
        assert!(is_word_file(Path::new("a/Report.DOCX")));
        assert!(is_word_file(Path::new("old.doc")));
        assert!(is_word_file(Path::new("notes.rtf")));
        assert!(!is_word_file(Path::new("~$Report.docx")));
        assert!(!is_word_file(Path::new("sheet.xlsx")));
        assert!(!is_word_file(Path::new("docx")));
    }

    #[test]
    fn names_the_pdf() {
        assert_eq!(
            pdf_name(Path::new("x/q3.final.docx")),
            OsString::from("q3.final.pdf")
        );
    }

    #[test]
    fn urls_for_profiles() {
        assert_eq!(file_url(Path::new("/tmp/a b/p")), "file:///tmp/a%20b/p");
        assert_eq!(
            file_url(Path::new(r"C:\Users\Pat\AppData\Local\Temp\x")),
            "file:///C:/Users/Pat/AppData/Local/Temp/x"
        );
    }

    #[test]
    fn plans_a_folder() {
        let dir = scratch("plan");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["b.docx", "a.doc", "skip.txt", "~$b.docx", "sub/c.docx"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let jobs = plan(std::slice::from_ref(&dir), None, false).unwrap();
        let names: Vec<_> = jobs.iter().map(|j| j.output.clone()).collect();
        assert_eq!(names, [dir.join("a.pdf"), dir.join("b.pdf")]);

        let out = dir.join("out");
        let jobs = plan(std::slice::from_ref(&dir), Some(&out), true).unwrap();
        let names: Vec<_> = jobs.iter().map(|j| j.output.clone()).collect();
        assert_eq!(
            names,
            [out.join("a.pdf"), out.join("b.pdf"), out.join("sub/c.pdf")]
        );

        assert!(plan(&[dir.join("skip.txt")], None, false).is_err());
        assert!(plan(&[dir.join("missing.docx")], None, false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn places_without_clobbering() {
        let dir = scratch("place");
        let made = dir.join("made.pdf");
        std::fs::write(&made, b"%PDF-new").unwrap();
        let target = dir.join("t.pdf");
        std::fs::write(&target, b"old").unwrap();
        assert!(place(&made, &target, false).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        place(&made, &target, true).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs only where LibreOffice is installed.
    #[test]
    fn converts_with_libreoffice() {
        let Some(office) = find_office() else {
            eprintln!("LibreOffice not installed; skipped");
            return;
        };
        let dir = scratch("real");
        // RTF is the simplest Word format to write by hand.
        std::fs::write(
            dir.join("hello.rtf"),
            br"{\rtf1\ansi Hello from Atelier.\par}",
        )
        .unwrap();
        std::fs::write(dir.join("hello.doc"), br"{\rtf1\ansi Same name.\par}").unwrap();
        let converter = Converter::with_office(office).unwrap();
        let jobs = plan(std::slice::from_ref(&dir), None, false).unwrap();
        let outcomes = converter.run(&jobs, false, |_, _| {});
        let converted = outcomes
            .iter()
            .filter(|o| matches!(o, Outcome::Converted))
            .count();
        let same = outcomes
            .iter()
            .filter(|o| matches!(o, Outcome::SameOutput(_)))
            .count();
        assert_eq!((converted, same), (1, 1), "{outcomes:?}");
        assert!(
            std::fs::read(dir.join("hello.pdf"))
                .unwrap()
                .starts_with(b"%PDF-")
        );
        // Run again: the PDF is there now.
        let again = converter.run(&jobs[..1], false, |_, _| {});
        assert!(matches!(again[0], Outcome::Exists));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
