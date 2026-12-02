//! File > Convert Word to PDF: one Word file is saved as a PDF where the
//! person chooses; several, or a folder of them, each become a PDF beside
//! the original. The converting is done on a thread of its own.

use super::Viewer;
use atelier_convert::{Job, Outcome};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// More converted files than this are not all opened in tabs.
const OPEN_AT_MOST: usize = 10;

pub(super) struct Running {
    updates: Receiver<(Job, Outcome)>,
    total: usize,
    log: Vec<(Job, Outcome)>,
}

/// The name a PDF is saved under: the one given, with `.pdf` added when it
/// has no extension of that kind.
fn with_pdf_extension(path: PathBuf) -> PathBuf {
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if is_pdf {
        path
    } else {
        let mut name = path.into_os_string();
        name.push(".pdf");
        PathBuf::from(name)
    }
}

/// The file name to show for a path.
fn shown(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl Viewer {
    pub(super) fn convert_word(&mut self, folder: bool) {
        if self.converting.is_some() {
            self.error = Some("Wait for the current conversion to finish.".into());
            return;
        }
        let picked: Vec<PathBuf> = if folder {
            rfd::FileDialog::new()
                .set_title("Convert the Word files in folder")
                .pick_folder()
                .into_iter()
                .collect()
        } else {
            rfd::FileDialog::new()
                .set_title("Convert Word files to PDF")
                .add_filter("Word documents", atelier_convert::WORD_EXTENSIONS)
                .pick_files()
                .unwrap_or_default()
        };
        if picked.is_empty() {
            return;
        }
        let mut jobs = match atelier_convert::plan(&picked, None, false) {
            Ok(jobs) if jobs.is_empty() => {
                self.error = Some("There are no Word documents in that folder.".into());
                return;
            }
            Ok(jobs) => jobs,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        // One file is saved where the person says, as Save As would; the
        // dialog has already asked before replacing a PDF that is there.
        let mut overwrite = false;
        if let [job] = jobs.as_mut_slice()
            && !folder
        {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Save the PDF as")
                .add_filter("PDF", &["pdf"])
                .set_file_name(shown(&job.output));
            if let Some(dir) = job.output.parent().filter(|d| !d.as_os_str().is_empty()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(output) = dialog.save_file() else {
                return;
            };
            job.output = with_pdf_extension(output);
            overwrite = true;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        self.converting = Some(Running {
            updates: rx,
            total: jobs.len(),
            log: Vec::new(),
        });
        std::thread::spawn(move || {
            atelier_convert::run(&jobs, overwrite, |job, outcome| {
                // The window takes each result as it comes.
                let copy = match outcome {
                    Outcome::Converted(w) => Outcome::Converted(w.clone()),
                    Outcome::Exists => Outcome::Exists,
                    Outcome::SameOutput(p) => Outcome::SameOutput(p.clone()),
                    Outcome::Failed(e) => Outcome::Failed(e.clone()),
                };
                let _ = tx.send((job.clone(), copy));
                ctx.request_repaint();
            });
        });
        self.notice = Some("Converting Word files to PDF…".into());
    }

    pub(super) fn poll_convert(&mut self, ctx: &egui::Context) {
        let Some(running) = &mut self.converting else {
            return;
        };
        let mut finished = false;
        loop {
            match running.updates.try_recv() {
                Ok(one) => running.log.push(one),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        let (done, total) = (running.log.len(), running.total);
        if !finished {
            self.notice = Some(format!("Converting Word files to PDF… {done} of {total}"));
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }
        let log = self.converting.take().map(|r| r.log).unwrap_or_default();
        let converted: Vec<PathBuf> = log
            .iter()
            .filter(|(_, o)| matches!(o, Outcome::Converted(_)))
            .map(|(j, _)| j.output.clone())
            .collect();
        let mut lines = Vec::new();
        for (job, outcome) in &log {
            let name = shown(&job.input);
            match outcome {
                Outcome::Converted(warnings) => {
                    lines.extend(warnings.iter().map(|w| format!("{name}: {w}")));
                }
                Outcome::Exists => lines.push(format!(
                    "{name}: {} already exists, so it was left alone.",
                    shown(&job.output)
                )),
                Outcome::SameOutput(_) => {
                    lines.push(format!("{name}: another file makes the same PDF."))
                }
                Outcome::Failed(e) => lines.push(format!("{name}: {e}")),
            }
        }

        // A PDF replaced while open in a tab is shown afresh, unless that
        // tab has changes of its own, which are not thrown away.
        let mut to_open = Vec::new();
        if converted.len() <= OPEN_AT_MOST {
            for path in &converted {
                match self.tab_with(path) {
                    Some(i) if self.tab_unsaved(i) => lines.push(format!(
                        "{} is open with changes not saved, so the tab still shows the old one. Close it and open the PDF again to see the new one.",
                        shown(path)
                    )),
                    Some(i) => {
                        self.close_tab(i);
                        to_open.push(path.clone());
                    }
                    None => to_open.push(path.clone()),
                }
            }
        }

        let mut message = match converted.len() {
            0 => "No files were converted.".to_string(),
            1 => format!("Converted to {}.", converted[0].display()),
            n => format!(
                "Converted {n} files to PDF in {}.",
                converted[0]
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ),
        };
        for line in &lines {
            message.push('\n');
            message.push_str(line);
        }
        if converted.is_empty() {
            self.notice = None;
            self.error = Some(message);
            return;
        }
        if to_open.is_empty() {
            self.notice = Some(message);
            return;
        }
        // Shown once the PDFs have loaded, which clears the notice.
        self.notice = Some("Opening the converted PDFs…".into());
        self.convert_report = Some(message);
        for path in &to_open {
            self.open_path(path);
        }
        // Nothing went on loading (it could not start): show it now.
        if self.loading == 0
            && let Some(report) = self.convert_report.take()
        {
            self.notice = Some(report);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_under_a_pdf_name() {
        assert_eq!(
            with_pdf_extension("a/report".into()),
            PathBuf::from("a/report.pdf")
        );
        assert_eq!(
            with_pdf_extension("a/report.PDF".into()),
            PathBuf::from("a/report.PDF")
        );
        assert_eq!(
            with_pdf_extension("a/q3.docx".into()),
            PathBuf::from("a/q3.docx.pdf")
        );
    }
}
