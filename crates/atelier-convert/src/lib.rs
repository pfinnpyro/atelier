//! Turns Word documents into PDFs.
//!
//! All of it is Atelier's own: a reader for each format makes the same
//! document [`model`], the layout sets it in pages, and the writer makes the
//! PDF. No other program is run, macros are never looked at, and nothing a
//! document links to is opened.

mod canvas;
mod chart;
mod composition;
mod doc;
mod docx;
mod drawing;
mod fonts;
mod image;
mod layout;
mod metafile;
mod model;
mod odt;
mod pdf;
mod report;
mod rtf;
mod xml;
mod zip;

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use drawing::{Drawing, ReviewPage, drawing_pdf, review_drawings};

pub use composition::{
    Composition, Watermark, WatermarkBounds, compose_pdf, watermark_content_size, watermark_tile,
};

pub use report::{
    Report, measure_text, measure_text_styled, png_pdf, png_pdf_on_page, png_pdf_with_title,
    report_pdf,
};

/// The extensions taken as Word documents.
pub const WORD_EXTENSIONS: &[&str] = &["docx", "doc", "docm", "dotx", "dotm", "dot", "rtf", "odt"];

/// Files larger than this are refused.
const MAX_FILE: u64 = 512 << 20;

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
    /// Converted, with what could not be carried over in full.
    Converted(Vec<String>),
    /// The PDF was already there, and overwriting was not asked for.
    Exists,
    /// Another file in the same run makes the same PDF (`a.doc` beside
    /// `a.docx`); the first one listed wins.
    SameOutput(PathBuf),
    Failed(String),
}

/// A PDF made from a document.
pub struct Pdf {
    pub bytes: Vec<u8>,
    pub pages: usize,
    /// What could not be carried over in full, in words for the person.
    pub warnings: Vec<String>,
}

/// Converts a document held in memory. What it is goes by what is in it,
/// not its name: Word opens RTF named .doc, and so does this.
pub fn to_pdf(data: &[u8]) -> Result<Pdf, String> {
    to_pdf_checked(data).map_err(|e| match e {
        ConversionError::UnsupportedInput => "it is not a Word, RTF or OpenDocument file".into(),
        ConversionError::UnreadableInput(error) | ConversionError::Layout(error) => error,
    })
}

/// Separates format recognition, source parsing, and PDF layout failures.
#[derive(Debug)]
pub enum ConversionError {
    UnsupportedInput,
    UnreadableInput(String),
    Layout(String),
}

pub fn to_pdf_checked(data: &[u8]) -> Result<Pdf, ConversionError> {
    convert_bytes(data, false)
}

/// Converts uploaded Office bytes with hyperlinks omitted from the output.
pub fn to_pdf_for_intake(data: &[u8]) -> Result<Pdf, ConversionError> {
    convert_bytes(data, true)
}

fn convert_bytes(data: &[u8], omit_links: bool) -> Result<Pdf, ConversionError> {
    if ![&b"PK"[..], b"{\\rtf", &[0xd0, 0xcf, 0x11, 0xe0]]
        .iter()
        .any(|header| data.starts_with(header))
    {
        return Err(ConversionError::UnsupportedInput);
    }
    let mut doc = read(data).map_err(ConversionError::UnreadableInput)?;
    model::sanitize(&mut doc);
    let mut out = layout::lay_out(&doc).map_err(ConversionError::Layout)?;
    if omit_links {
        for page in &mut out.pages {
            page.ops.retain(|op| !matches!(op, layout::Op::Link { .. }));
        }
    }
    Ok(Pdf {
        bytes: pdf::write(&out, &doc.title),
        pages: out.pages.len(),
        warnings: out.warnings,
    })
}

fn read(data: &[u8]) -> Result<model::Doc, String> {
    if data.starts_with(b"PK") {
        let zip = zip::Zip::open(data).ok_or("the document is damaged")?;
        if zip.has("content.xml") {
            return odt::read(&zip);
        }
        return docx::read(&zip);
    }
    if data.starts_with(b"{\\rtf") {
        return rtf::read(data);
    }
    if data.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return doc::read(data);
    }
    Err("it is not a Word, RTF or OpenDocument file".into())
}

/// Converts every job in turn, calling `done` after each.
pub fn run(jobs: &[Job], overwrite: bool, mut done: impl FnMut(&Job, &Outcome)) -> Vec<Outcome> {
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
                match convert(&job.input, &job.output, overwrite) {
                    Ok(warnings) => Outcome::Converted(warnings),
                    Err(e) => Outcome::Failed(e),
                }
            }
        };
        done(job, &outcome);
        outcomes.push(outcome);
    }
    outcomes
}

/// Converts one file to `output`, and gives back what could not be carried
/// over in full. Without `overwrite`, an existing file at `output` is left
/// alone and is an error.
pub fn convert(input: &Path, output: &Path, overwrite: bool) -> Result<Vec<String>, String> {
    let fail = |e: std::io::Error| format!("cannot read {}: {e}", input.display());
    if std::fs::metadata(input).map_err(fail)?.len() > MAX_FILE {
        return Err("the file is too large".into());
    }
    let data = std::fs::read(input).map_err(fail)?;
    let pdf = work(data)?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot make folder {}: {e}", parent.display()))?;
    }
    place(&pdf.bytes, output, overwrite)?;
    Ok(pdf.warnings)
}

/// Converts on a thread with room for deep nesting, where a fault in a
/// damaged file is an error rather than the end of the program.
fn work(data: Vec<u8>) -> Result<Pdf, String> {
    std::thread::Builder::new()
        .name("convert".into())
        .stack_size(64 << 20)
        .spawn(move || to_pdf(&data))
        .map_err(|e| e.to_string())?
        .join()
        .unwrap_or_else(|_| Err("the document could not be read; it may be damaged".into()))
}

/// Writes the finished PDF. A new file is created only if none is there (so
/// a file that appeared meanwhile is not clobbered); an overwrite goes
/// through a temporary file beside the target and a rename.
fn place(made: &[u8], output: &Path, overwrite: bool) -> Result<(), String> {
    use std::io::Write;
    let fail = |e: std::io::Error| format!("cannot write {}: {e}", output.display());
    if overwrite {
        let mut temporary = output.as_os_str().to_os_string();
        temporary.push(".atelier-part");
        let temporary = PathBuf::from(temporary);
        std::fs::write(&temporary, made).map_err(fail)?;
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
        if let Err(e) = target.write_all(made).and_then(|()| target.sync_all()) {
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
        let made = b"%PDF-new";
        let target = dir.join("t.pdf");
        std::fs::write(&target, b"old").unwrap();
        assert!(place(made, &target, false).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        place(made, &target, true).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-new");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
