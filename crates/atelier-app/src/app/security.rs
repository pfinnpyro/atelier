//! Security export workflows and signing identity selection.
use super::Viewer;
use atelier_syntax::Permissions;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum SigningSource {
    #[default]
    Pem,
    Pkcs12,
    #[cfg(windows)]
    WindowsStore,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum ExportMode {
    Encrypt,
    Unencrypted,
    Sign,
}

#[derive(Default)]
pub(super) struct SecurityUi {
    pub open: bool,
    remove_encryption: bool,
    password: String,
    confirm: String,
    owner: String,
    confirm_owner: String,
    permissions: i32,
    certificate: Option<PathBuf>,
    key: Option<PathBuf>,
    key_password: String,
    source: SigningSource,
    #[cfg(windows)]
    windows: super::windows_identity::StoreUi,
    identity: Option<PathBuf>,
    job: Option<Receiver<Result<String, String>>>,
}

impl Viewer {
    pub(super) fn open_signing(&mut self) {
        self.commit_ink();
        self.finish_editing(true);
        self.security.key_password.clear();
        self.security.open = true;
    }

    pub(super) fn security_window(&mut self, ctx: &egui::Context) {
        if let Some(job) = &self.security.job {
            match job.try_recv() {
                Ok(result) => {
                    self.security.job = None;
                    match result {
                        Ok(message) => self.notice = Some(message),
                        Err(e) => self.error = Some(e),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.security.job = None;
                    self.error = Some("The security export worker stopped unexpectedly.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
            }
        }
        if !self.security.open {
            return;
        }
        let mut open = true;
        let mut export = false;
        egui::Window::new("Sign with certificate")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                let s = &mut self.security;
                ui.add_enabled_ui(s.job.is_none(), |ui| {
                        ui.label("Signs the entire current revision, including any ink signatures you placed. Later edits will be a separate revision.");
                        ui.label("Choose a file identity or an available system certificate. Inspect exported signatures in the Signatures sidebar. Revocation is not checked.");
                        let previous = s.source;
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut s.source, SigningSource::Pem, "PEM certificate and key");
                            ui.selectable_value(&mut s.source, SigningSource::Pkcs12, "PKCS#12 identity");
                            #[cfg(windows)]
                            ui.selectable_value(&mut s.source, SigningSource::WindowsStore, "Windows certificate store");
                        });
                        if previous != s.source { s.key_password.clear(); }
                        if s.source == SigningSource::Pkcs12 {
                            if ui.button("Choose identity (.p12 / .pfx)...").clicked()
                                && let Some(path) = rfd::FileDialog::new().add_filter("PKCS#12 identities", &["p12", "pfx"]).pick_file() {
                                s.identity = Some(path); s.key_password.clear();
                            }
                            if let Some(path) = &s.identity { ui.label(path.file_name().unwrap_or_default().to_string_lossy()); }
                            ui.label("Identity password (leave empty if none)");
                        } else if s.source == SigningSource::Pem {
                            for (label, path) in [("Certificate (PEM)…", &mut s.certificate), ("Private key (PEM)…", &mut s.key)] {
                                ui.horizontal(|ui| {
                                    if ui.button(label).clicked() && let Some(p) = rfd::FileDialog::new().add_filter("PEM files", &["pem", "crt", "key"]).pick_file() { *path = Some(p); s.key_password.clear(); }
                                    ui.label(path.as_ref().and_then(|p| p.file_name()).map(|p| p.to_string_lossy()).unwrap_or_default());
                                });
                            }
                            ui.label("Private key password (if encrypted)");
                        }
                        #[cfg(windows)]
                        if s.source == SigningSource::WindowsStore { s.windows.draw(ui); }
                        if s.source == SigningSource::Pem || s.source == SigningSource::Pkcs12 {
                            ui.add(egui::TextEdit::singleline(&mut s.key_password).password(true));
                        }
                    let ready = self.open.is_some() && match s.source {
                        SigningSource::Pem => s.certificate.is_some() && s.key.is_some(),
                        SigningSource::Pkcs12 => s.identity.is_some(),
                        #[cfg(windows)]
                        SigningSource::WindowsStore => s.windows.selected.is_some(),
                    };
                    export = ui.add_enabled(ready, egui::Button::new("Sign and export copy…")).clicked();
                });
                if self.security.job.is_some() {
                    ui.spinner();
                }
            });
        self.security.open = open;
        if !open {
            self.security.key_password.clear();
        }
        if export {
            self.start_security_export(ExportMode::Sign);
        }
    }

    pub(super) fn begin_inspector_security(&mut self, doc: &atelier_syntax::Document) {
        self.security.clear_encryption_passwords();
        self.security.remove_encryption = doc.is_encrypted();
        self.security.permissions =
            Permissions::from_flags(doc.permissions().unwrap_or(-4)).flags();
    }

    pub(super) fn inspector_security(&mut self, ui: &mut egui::Ui, encrypted: bool) {
        let password_width = ui.available_width().min(200.0);
        let s = &mut self.security;
        let mut export = None;
        ui.add_enabled_ui(s.job.is_none(), |ui| {
            if encrypted && ui.checkbox(&mut s.remove_encryption, "Disable encryption in exported copy").changed() {
                s.clear_encryption_passwords();
            }
            if encrypted && s.remove_encryption {
                ui.label("Anyone with the exported PDF can open it. The original stays encrypted.");
                if ui.button("Export unencrypted copy…").clicked() {
                    export = Some(ExportMode::Unencrypted);
                }
            } else {
                        ui.label("Opening password (optional, up to 127 printable ASCII characters)");
                        ui.add(egui::TextEdit::singleline(&mut s.password).password(true).desired_width(password_width));
                        ui.label("Confirm opening password");
                        ui.add(egui::TextEdit::singleline(&mut s.confirm).password(true).desired_width(password_width));
                        ui.label("Owner password (grants full access)");
                        ui.add(egui::TextEdit::singleline(&mut s.owner).password(true).desired_width(password_width));
                        ui.label("Confirm owner password");
                        ui.add(egui::TextEdit::singleline(&mut s.confirm_owner).password(true).desired_width(password_width));
                        ui.label("Allow readers to");
                        for (bit, label) in [
                            (Permissions::PRINT, "Print"),
                            (Permissions::HIGH_QUALITY_PRINT, "Print at high quality"),
                            (Permissions::COPY, "Copy content"),
                            (Permissions::MODIFY, "Edit content"),
                            (Permissions::ANNOTATE, "Add or edit annotations"),
                            (Permissions::FILL_FORMS, "Fill forms"),
                            (Permissions::ASSEMBLE, "Assemble pages"),
                        ] {
                            let mut allowed = s.permissions & bit != 0;
                            if ui.add_enabled_ui(bit != Permissions::HIGH_QUALITY_PRINT || s.permissions & Permissions::PRINT != 0, |ui| {
                                ui.checkbox(&mut allowed, label)
                            }).inner.changed() {
                                if allowed {
                                    s.permissions |= bit;
                                } else {
                                    s.permissions &= !bit;
                                    if bit == Permissions::PRINT {
                                        s.permissions &= !Permissions::HIGH_QUALITY_PRINT;
                                    }
                                }
                            }
                        }
                        ui.weak("Restrictions require an owner password distinct from the opening password. They apply in viewers that honor PDF permissions.");
                if ui.add_enabled(s.encryption_ready(), egui::Button::new("Export encrypted copy…")).clicked() {
                    export = Some(ExportMode::Encrypt);
                }
            }
        });
        if s.job.is_some() {
            ui.spinner();
        }
        if let Some(mode) = export {
            self.start_security_export(mode);
        }
    }

    fn start_security_export(&mut self, mode: ExportMode) {
        self.commit_ink();
        self.finish_editing(true);
        if !self.try_rebuild(&std::collections::HashSet::new(), false) {
            return;
        }
        let Some(o) = &self.open else { return };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF documents", &["pdf"])
            .set_file_name(match mode {
                ExportMode::Sign => "signed.pdf",
                ExportMode::Encrypt => "encrypted.pdf",
                ExportMode::Unencrypted => "unencrypted.pdf",
            })
            .save_file()
        else {
            return;
        };
        if o.path.as_ref().is_some_and(|source| {
            source == &path
                || source
                    .canonicalize()
                    .ok()
                    .zip(path.canonicalize().ok())
                    .is_some_and(|(a, b)| a == b)
        }) {
            self.error = Some("Choose a new file for the security export.".into());
            return;
        }
        if mode == ExportMode::Sign
            && [
                &self.security.certificate,
                &self.security.key,
                &self.security.identity,
            ]
            .into_iter()
            .flatten()
            .any(|credential| {
                credential == &path
                    || credential
                        .canonicalize()
                        .ok()
                        .zip(path.canonicalize().ok())
                        .is_some_and(|(a, b)| a == b)
            })
        {
            self.error =
                Some("Choose an output file different from your signing credentials.".into());
            return;
        }
        let doc = o.doc.clone();
        let permissions = Permissions::from_flags(self.security.permissions);
        let password = std::mem::take(&mut self.security.password);
        let owner = std::mem::take(&mut self.security.owner);
        let key_password = std::mem::take(&mut self.security.key_password);
        self.security.clear_encryption_passwords();
        let identity = match self.security.source {
            SigningSource::Pkcs12 => self
                .security
                .identity
                .clone()
                .map(super::identity::Identity::Pkcs12),
            SigningSource::Pem => self
                .security
                .certificate
                .clone()
                .zip(self.security.key.clone())
                .map(|(certificate, key)| super::identity::Identity::Pem { certificate, key }),
            #[cfg(windows)]
            SigningSource::WindowsStore => self
                .security
                .windows
                .selected
                .clone()
                .map(super::identity::Identity::WindowsStore),
        };
        let author = self.settings.review_author.clone();
        let (tx, rx) = mpsc::channel();
        let wake = self.ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("security-export".into())
            .spawn(move || {
                let result = (|| -> Result<String, String> {
                    let (bytes, description) = match mode {
                        ExportMode::Sign => {
                            let identity = identity.ok_or("Choose signing credentials")?;
                            (
                                super::identity::sign_document(
                                    &doc,
                                    &author,
                                    &identity,
                                    &key_password,
                                )?,
                                "Certificate-signed",
                            )
                        }
                        ExportMode::Encrypt => {
                            let owner = if owner.is_empty() { &password } else { &owner };
                            let bytes = doc
                                .update()
                                .to_encrypted_bytes_with_permissions(&password, owner, permissions)
                                .map_err(|e| e.to_string())?;
                            (bytes, "Encrypted")
                        }
                        ExportMode::Unencrypted => {
                            let bytes = doc
                                .update()
                                .to_unencrypted_bytes()
                                .map_err(|e| e.to_string())?;
                            (bytes, "Unencrypted")
                        }
                    };
                    super::write_replacing(&path, &bytes)
                        .map_err(|e| format!("Could not export {}: {e}", path.display()))?;
                    Ok(format!(
                        "{description} copy exported to {}.",
                        path.display()
                    ))
                })();
                let _ = tx.send(result);
                wake.request_repaint();
            });
        match spawned {
            Ok(_) => self.security.job = Some(rx),
            Err(e) => self.error = Some(format!("Could not start security export: {e}")),
        }
    }
}

impl SecurityUi {
    fn clear_encryption_passwords(&mut self) {
        self.password.clear();
        self.confirm.clear();
        self.owner.clear();
        self.confirm_owner.clear();
    }

    fn encryption_ready(&self) -> bool {
        let printable = |s: &str| s.len() <= 127 && s.bytes().all(|b| (32..=126).contains(&b));
        let unrestricted = Permissions::from_flags(self.permissions) == Permissions::ALL;
        self.password == self.confirm
            && self.owner == self.confirm_owner
            && printable(&self.password)
            && printable(&self.owner)
            && if unrestricted {
                !self.password.is_empty() || !self.owner.is_empty()
            } else {
                !self.owner.is_empty() && self.password != self.owner
            }
    }
}
