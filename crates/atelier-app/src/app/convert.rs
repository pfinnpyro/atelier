//! File > Convert Word to PDF: picks Word files, or a folder of them, and
//! has LibreOffice turn each into a PDF beside it, on a thread of its own.

use super::Viewer;
use atelier_convert::{Converter, Job, Outcome};
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// More converted files than this are not all opened in tabs.
const OPEN_AT_MOST: usize = 10;

pub(super) struct Running {
    updates: Receiver<Update>,
    total: usize,
    log: Vec<(Job, Outcome)>,
}

enum Update {
    One(Job, Outcome),
    /// Nothing could start (no LibreOffice, say).
    Failed(String),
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
        let jobs = match atelier_convert::plan(&picked, None, false) {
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
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        self.converting = Some(Running {
            updates: rx,
            total: jobs.len(),
            log: Vec::new(),
        });
        std::thread::spawn(move || {
            let converter = match Converter::new() {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(Update::Failed(e));
                    ctx.request_repaint();
                    return;
                }
            };
            for job in jobs {
                let outcome = if job.output.exists() {
                    Outcome::Exists
                } else {
                    match converter.convert(&job.input, &job.output, false) {
                        Ok(()) => Outcome::Converted,
                        Err(e) => Outcome::Failed(e),
                    }
                };
                if tx.send(Update::One(job, outcome)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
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
                Ok(Update::One(job, outcome)) => running.log.push((job, outcome)),
                Ok(Update::Failed(e)) => {
                    self.converting = None;
                    self.notice = None;
                    self.error = Some(e);
                    return;
                }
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
            .filter(|(_, o)| matches!(o, Outcome::Converted))
            .map(|(j, _)| j.output.clone())
            .collect();
        let mut lines = Vec::new();
        for (job, outcome) in &log {
            let name = job.input.file_name().unwrap_or_default().to_string_lossy();
            match outcome {
                Outcome::Converted => {}
                Outcome::Exists => lines.push(format!(
                    "{name}: {} already exists, so it was left alone.",
                    job.output.file_name().unwrap_or_default().to_string_lossy()
                )),
                Outcome::SameOutput(_) => {
                    lines.push(format!("{name}: another file makes the same PDF."))
                }
                Outcome::Failed(e) => lines.push(format!("{name}: {e}")),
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
        } else {
            self.notice = Some(message);
        }
        if converted.len() <= OPEN_AT_MOST {
            for path in &converted {
                self.open_path(path);
            }
        }
    }
}
