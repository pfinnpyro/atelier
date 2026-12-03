//! The inspector panel: the file at a glance, its objects and streams, its
//! form fields, and every script and action it carries. Scripts are shown
//! as text; approved form and click scripts run only through the helper sandbox.

use std::collections::BTreeMap;

use atelier_form::{Field, FieldKind, Value, flags};
use atelier_syntax::{Document, Name, ObjRef, Object};
use atelier_view::{Fact, Picked, children, has_children, object_at, overview, preview, summary};
use eframe::egui::{self, Color32, CursorIcon, Pos2, RichText, Stroke, StrokeKind};

use super::Viewer;

/// Stream data shown at most, in bytes.
const PREVIEW_LIMIT: usize = 256 * 1024;
/// Object tree depth at most, against reference loops.
const MAX_DEPTH: usize = 48;
const RISKY: Color32 = Color32::from_rgb(230, 140, 60);
/// Orange at 15% opacity, premultiplied.
const PICK_FILL: Color32 = Color32::from_rgba_premultiplied(35, 21, 9, 38);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Overview,
    Encryption,
    Objects,
    Fields,
    Actions,
    /// XFA and embedded files.
    Files,
}

#[derive(Default)]
pub(super) struct Inspector {
    pub open: bool,
    tab: Tab,
    /// The document generation the lists below were made for.
    made_for: Option<u64>,
    facts: Vec<Fact>,
    metadata: Option<MetadataDraft>,
    object_input: String,
    /// An object opened by number or picked on the page, shown above the
    /// trailer, and what it is.
    pinned: Option<(ObjRef, String)>,
    /// The pinned object's tree should open (once, when pinned).
    open_pinned: bool,
    /// Clicking the page picks an object instead of using it.
    pub picking: bool,
    /// What the pointer is over while picking: its page and the object.
    hover: Option<(usize, Picked)>,
    /// Decoded stream data being shown: its title and text.
    stream: Option<(String, String)>,
    /// Text being typed into a field's box, not yet committed.
    draft: Option<(usize, String)>,
}

impl Inspector {
    /// Forgets what was open for the previous file.
    pub fn reset(&mut self) {
        let open = self.open;
        let tab = self.tab;
        *self = Self::default();
        self.open = open;
        if tab != Tab::Encryption {
            self.tab = tab;
        }
    }

    /// Opens on XFA and embedded files.
    pub fn show_safety(&mut self) {
        self.tab = Tab::Files;
    }

    /// Opens on the scripts and actions.
    pub fn show_actions(&mut self) {
        self.tab = Tab::Actions;
    }

    fn pin(&mut self, obj: ObjRef, label: String) {
        self.pinned = Some((obj, label));
        self.open_pinned = true;
        self.stream = None;
    }
}

impl Viewer {
    pub(super) fn inspector_panel(&mut self, ui: &mut egui::Ui) {
        let Some(o) = &self.open else { return };
        let doc = o.doc.clone();
        let generation = o.generation;
        let insp = &mut self.inspector;
        if insp.made_for != Some(generation) {
            insp.facts = overview(&doc);
            if insp.metadata.as_ref().is_none_or(|draft| !draft.is_dirty()) {
                insp.metadata = Some(MetadataDraft::from_document(&doc));
            }
            insp.made_for = Some(generation);
        }
        let mut jump_to_field = None;
        egui::Panel::right("inspector")
            .resizable(true)
            .default_size(400.0)
            .size_range(super::controls::sidebar_width(ui, 150.0))
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let s = self.open.as_ref().map(|o| &o.safety);
                    let actions = s.map_or(0, |s| s.actions.len());
                    let scripts = s.map_or(0, |s| {
                        s.actions.iter().filter(|a| a.is_javascript()).count()
                            + s.xfa.as_ref().map_or(0, |x| x.scripts.len())
                    });
                    let files = s.map_or(0, |s| s.files.len());
                    let actions_label = if scripts > 0 {
                        format!("Actions ({scripts} scripts)")
                    } else {
                        format!("Actions ({actions})")
                    };
                    let files_label = format!("Files ({files})");
                    for (tab, label) in [
                        (Tab::Overview, "Overview".to_string()),
                        (Tab::Objects, "Objects".to_string()),
                        (Tab::Fields, "Fields".to_string()),
                        (Tab::Actions, actions_label),
                        (Tab::Files, files_label),
                    ] {
                        if ui
                            .selectable_label(self.inspector.tab == tab, label)
                            .clicked()
                        {
                            if self.inspector.tab == Tab::Encryption {
                                self.begin_inspector_security(&doc);
                            }
                            self.inspector.tab = tab;
                        }
                    }
                });
                ui.separator();
                match self.inspector.tab {
                    Tab::Overview => {
                        let (security, metadata) = overview_tab(ui, &doc, &mut self.inspector);
                        if let Some(changes) = metadata
                            && self.apply_metadata(changes)
                        {
                            self.inspector.metadata = None;
                        }
                        if security {
                            self.begin_inspector_security(&doc);
                            self.inspector.tab = Tab::Encryption;
                        }
                    }
                    Tab::Encryption => {
                        if ui.button("← Overview").clicked() {
                            self.begin_inspector_security(&doc);
                            self.inspector.tab = Tab::Overview;
                        }
                        ui.heading("Encryption and permissions");
                        egui::ScrollArea::vertical()
                            .id_salt("inspector-encryption")
                            .show(ui, |ui| self.inspector_security(ui, doc.is_encrypted()));
                    }
                    Tab::Objects => objects_tab(ui, &doc, &mut self.inspector),
                    Tab::Fields => jump_to_field = self.fields_tab(ui),
                    Tab::Actions => {
                        self.form_scripts_ui(ui);
                        self.actions_tab(ui);
                    }
                    Tab::Files => self.files_tab(ui),
                }
            });
        if let Some(at) = jump_to_field {
            self.focus_widget(at);
        }
    }

    fn apply_metadata(&mut self, changes: MetadataChanges) -> bool {
        self.commit_ink();
        self.finish_editing(true);
        let Some(o) = &mut self.open else {
            return false;
        };
        let previous = o.session.clone();
        if let Err(e) = o.session.edit_metadata(changes) {
            o.session = previous;
            self.error = Some(format!("Could not edit metadata: {e}"));
            return false;
        }
        if self.try_rebuild(&Default::default(), false) {
            true
        } else {
            if let Some(o) = &mut self.open {
                o.session = previous;
            }
            false
        }
    }

    /// The form's fields, each with a box to fill it in. Returns the
    /// widget picked to go to.
    fn fields_tab(&mut self, ui: &mut egui::Ui) -> Option<(usize, usize)> {
        let Some(fv) = self.open.as_ref().and_then(|o| o.form.as_ref()) else {
            if self
                .open
                .as_ref()
                .is_some_and(|o| atelier_form::document_has_xfa(&o.doc))
            {
                ui.colored_label(ui.visuals().warn_fg_color, "This PDF contains an XFA-only form. XFA layout, calculations and scripts are unsupported; no editable AcroForm fallback is available.");
            } else {
                ui.label("This file has no form fields.");
                if ui
                    .button("Find tables and form fields…")
                    .on_hover_text(
                        "Suggest fields for the boxes, lines and tables of a printed form",
                    )
                    .clicked()
                {
                    self.start_detect();
                }
            }
            return None;
        };
        let form = &fv.form;
        if form.has_xfa {
            ui.colored_label(
                ui.visuals().hyperlink_color,
                "Hybrid XFA form: edits update only the AcroForm fallback. XFA data and calculations are not synchronized.",
            );
        }
        if form.need_appearances {
            ui.colored_label(
                ui.visuals().hyperlink_color,
                "The file asks viewers to redraw its fields; Atelier did.",
            );
        }
        let property_rows: Vec<_> = self
            .open
            .as_ref()
            .map(|o| {
                form.fields
                    .iter()
                    .enumerate()
                    .filter_map(|(i, f)| {
                        o.session.field_style(i).map(|style| {
                            let bounds: Vec<_> = (0..f.widgets.len())
                                .filter_map(|w| o.session.widget_bounds(i, w).map(|r| (w, r)))
                                .collect();
                            (i, f.clone(), style, bounds)
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let fonts: Vec<_> = self
            .open
            .as_ref()
            .and_then(|o| {
                form.resources
                    .get(b"Font")
                    .and_then(|v| o.doc.resolve_dict(v).ok())
            })
            .map(|d| d.iter().map(|(n, _)| n.0.clone()).collect())
            .unwrap_or_default();
        let mut style_edit = None;
        let mut bounds_edit = None;
        let mut picked = None;
        let mut set = None;
        let draft = &mut self.inspector.draft;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for (i, f) in form.fields.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        let name = ui.add(egui::Button::new(&f.name).frame(false)
                            .wrap_mode(egui::TextWrapMode::Wrap))
                            .on_hover_text(f.tooltip.as_deref().unwrap_or("Go to this field"));
                        if name.clicked() && !f.widgets.is_empty() {
                            picked = Some((i, 0));
                        }
                        let mut kind = f.kind.label().to_string();
                        if f.is_read_only() {
                            kind.push_str(", read-only");
                        }
                        if f.has_flag(flags::REQUIRED) {
                            kind.push_str(", required");
                        }
                        ui.add(egui::Label::new(RichText::new(kind).weak()).wrap());
                        if let Some(v) = fill_box(ui, i, f, draft) {
                            set = Some((i, v));
                        }
                        ui.separator();
                    });
                }
                ui.separator();
                ui.weak("Text formatting and bounds (PDF points). Enable tracking and start a session in Changes to review edits together.");
                for (index, field, style, bounds) in &property_rows {
                    if !matches!(field.kind, FieldKind::Text | FieldKind::ComboBox | FieldKind::ListBox) || field.is_read_only() { continue; }
                    ui.push_id(("style", index), |ui| {
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(), ui.make_persistent_id("field-format"), false
                        ).show_header(ui, |ui| {
                            ui.add(egui::Label::new(format!("Format {}", field.name)).wrap());
                        }).body(|ui| {
                            let mut style = style.clone();
                            if field_style_controls(ui, &mut style, &fonts) {
                                style_edit = Some((*index, style));
                            }
                            for (widget, rect) in bounds {
                                let mut r = *rect;
                                ui.label(format!("Widget {}", widget + 1));
                                let mut x = r.x0;
                                let mut y = r.y0;
                                let mut width = r.x1 - r.x0;
                                let mut height = r.y1 - r.y0;
                                let mut changed = false;
                                ui.horizontal_wrapped(|ui| {
                                    changed |= ui.add(egui::DragValue::new(&mut x).prefix("X ").speed(0.5)).changed();
                                    changed |= ui.add(egui::DragValue::new(&mut y).prefix("Y ").speed(0.5)).changed();
                                    changed |= ui.add(egui::DragValue::new(&mut width).prefix("W ").range(0.1..=10000.0).speed(0.5)).changed();
                                    changed |= ui.add(egui::DragValue::new(&mut height).prefix("H ").range(0.1..=10000.0).speed(0.5)).changed();
                                });
                                if changed {
                                    r.x0 = x; r.y0 = y; r.x1 = x + width; r.y1 = y + height;
                                    bounds_edit = Some((*index, *widget, r));
                                }
                            }
                        });
                    });
                }
            });
        if style_edit.is_some() || bounds_edit.is_some() {
            self.finish_editing(true);
            if let Some(o) = &mut self.open {
                let field = style_edit
                    .as_ref()
                    .map(|(field, _)| *field)
                    .or_else(|| bounds_edit.as_ref().map(|(field, _, _)| *field))
                    .unwrap();
                let pages = o.session.pages_of(field).into_iter().collect();
                let result = if let Some((field, style)) = style_edit {
                    o.session.set_field_style(field, style)
                } else if let Some((field, widget, rect)) = bounds_edit {
                    o.session.set_widget_bounds(field, widget, rect)
                } else {
                    Ok(())
                };
                match result {
                    Ok(()) => self.rebuild(&pages, false),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        }
        if let Some((field, value)) = set {
            self.commit(field, value);
        }
        picked
    }
}

/// The box that fills in a field, matching its kind. Returns a new value
/// once one is picked, or once typing ends.
fn fill_box(
    ui: &mut egui::Ui,
    i: usize,
    f: &Field,
    draft: &mut Option<(usize, String)>,
) -> Option<Value> {
    let width = ui.available_width().min(220.0);
    if f.kind == FieldKind::PushButton {
        ui.label(RichText::new("has a script").weak())
            .on_hover_text(
                "Pressing it would run a script. Click it to review the script in Actions; \
             it runs only if you allow it.",
            );
        return None;
    }
    if !f.is_fillable() || f.is_read_only() {
        ui.add(egui::Label::new(f.display_value()).wrap());
        return None;
    }
    let typed =
        f.kind == FieldKind::Text || f.kind == FieldKind::ComboBox && f.has_flag(flags::EDIT);
    if typed {
        let mut text = match draft {
            Some((d, t)) if *d == i => t.clone(),
            _ => f.value.display(),
        };
        let multiline = f.has_flag(flags::MULTILINE);
        let mut edit = if multiline {
            egui::TextEdit::multiline(&mut text).desired_rows(2)
        } else {
            egui::TextEdit::singleline(&mut text)
        }
        .id_salt(("fill", i))
        .password(f.has_flag(flags::PASSWORD))
        .desired_width((width - 36.0).max(45.0));
        if let Some(m) = f.max_len.filter(|&m| m > 0) {
            edit = edit.char_limit(m);
        }
        let mut chosen = None;
        let resp = ui
            .horizontal(|ui| {
                let resp = ui.add(edit);
                // An editable combo box also offers its options.
                if f.kind == FieldKind::ComboBox && !f.options.is_empty() {
                    ui.menu_button("▾", |ui| {
                        for o in &f.options {
                            if ui.button(&o.display).clicked() {
                                chosen = Some(o.export.clone());
                                ui.close();
                            }
                        }
                    });
                }
                resp
            })
            .inner;
        if let Some(c) = chosen {
            *draft = None;
            return Some(Value::Text(c));
        }
        if resp.changed() {
            *draft = Some((i, text.clone()));
        }
        if resp.lost_focus() && draft.as_ref().is_some_and(|(d, _)| *d == i) {
            let (_, t) = draft.take()?;
            return Some(Value::Text(t));
        }
        return None;
    }
    match f.kind {
        FieldKind::Checkbox => {
            let on_state = f
                .states()
                .into_iter()
                .next()
                .unwrap_or_else(|| "Yes".into());
            let was = matches!(&f.value, Value::State(s) if *s == on_state);
            let mut on = was;
            ui.checkbox(&mut on, "");
            (on != was).then_some({
                if on {
                    Value::State(on_state)
                } else {
                    Value::None
                }
            })
        }
        FieldKind::Radio => {
            let current = match &f.value {
                Value::State(s) => Some(s.clone()),
                _ => None,
            };
            let mut pick = None;
            egui::ComboBox::from_id_salt(("fill", i))
                .width(width)
                .truncate()
                .selected_text(current.clone().unwrap_or_else(|| "Off".into()))
                .show_ui(ui, |ui| {
                    if !f.has_flag(flags::NO_TOGGLE_TO_OFF)
                        && ui.selectable_label(current.is_none(), "Off").clicked()
                    {
                        pick = Some(Value::None);
                    }
                    for s in f.states() {
                        if ui
                            .selectable_label(current.as_ref() == Some(&s), &s)
                            .clicked()
                        {
                            pick = Some(Value::State(s));
                        }
                    }
                });
            pick.filter(|v| !v.same_as(&f.value))
        }
        FieldKind::ComboBox | FieldKind::ListBox => {
            let chosen: Vec<String> = match &f.value {
                Value::Text(t) => vec![t.clone()],
                Value::Choices(c) => c.clone(),
                _ => Vec::new(),
            };
            let multi = f.kind == FieldKind::ListBox && f.has_flag(flags::MULTI_SELECT);
            let shown = f.display_value();
            let mut pick = None;
            egui::ComboBox::from_id_salt(("fill", i))
                .width(width)
                .truncate()
                .selected_text(if shown.is_empty() {
                    "(none)".to_string()
                } else {
                    shown
                })
                .show_ui(ui, |ui| {
                    for o in &f.options {
                        let on = chosen.contains(&o.export);
                        if multi {
                            let mut tick = on;
                            if ui.checkbox(&mut tick, &o.display).changed() {
                                let mut next: Vec<String> = f
                                    .options
                                    .iter()
                                    .filter(|x| {
                                        if x.export == o.export {
                                            tick
                                        } else {
                                            chosen.contains(&x.export)
                                        }
                                    })
                                    .map(|x| x.export.clone())
                                    .collect();
                                next.dedup();
                                pick = Some(Value::Choices(next));
                            }
                        } else if ui.selectable_label(on, &o.display).clicked() {
                            pick = Some(if f.kind == FieldKind::ListBox {
                                Value::Choices(vec![o.export.clone()])
                            } else {
                                Value::Text(o.export.clone())
                            });
                        }
                    }
                });
            pick
        }
        _ => {
            ui.add(egui::Label::new(f.display_value()).wrap());
            None
        }
    }
}

fn overview_tab(
    ui: &mut egui::Ui,
    doc: &Document,
    inspector: &mut Inspector,
) -> (bool, Option<MetadataChanges>) {
    let mut security = false;
    let mut metadata = None;
    egui::ScrollArea::vertical()
        .id_salt("inspector-overview")
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Grid::new("overview")
                .striped(true)
                .num_columns(2)
                .show(ui, |ui| {
                    for (label, value) in &inspector.facts {
                        if METADATA_FIELDS.iter().any(|(_, field)| field == label) {
                            continue;
                        }
                        ui.label(RichText::new(*label).strong());
                        let risky = matches!(
                            *label,
                            "Open action"
                                | "Document actions"
                                | "Document scripts"
                                | "Embedded files"
                        );
                        if *label == "Encrypted" {
                            ui.horizontal_wrapped(|ui| {
                                let arrow = ui
                                    .small_button("→")
                                    .on_hover_text("Encryption and permissions");
                                arrow.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        true,
                                        "Encryption and permissions",
                                    )
                                });
                                security = arrow.clicked();
                                ui.label(value);
                            });
                        } else if risky {
                            ui.colored_label(RISKY, value);
                        } else {
                            ui.label(value);
                        }
                        ui.end_row();
                    }
                });
            ui.separator();
            metadata = inspector
                .metadata
                .get_or_insert_with(|| MetadataDraft::from_document(doc))
                .show(ui, doc);
        });
    (security, metadata)
}

const METADATA_FIELDS: &[(&str, &str)] = &[
    ("Title", "Title"),
    ("Author", "Author"),
    ("Subject", "Subject"),
    ("Keywords", "Keywords"),
    ("Creator", "Creator"),
    ("Producer", "Producer"),
    ("CreationDate", "Created"),
    ("ModDate", "Modified"),
];

type MetadataChanges = BTreeMap<Name, Option<String>>;

struct MetadataField {
    key: Name,
    label: String,
    original: String,
    value: String,
    editable: bool,
}

#[derive(Default)]
struct MetadataDraft {
    fields: Vec<MetadataField>,
    new_key: String,
    error: Option<String>,
}

impl MetadataDraft {
    fn from_document(doc: &Document) -> Self {
        let info = doc.info().unwrap_or_default();
        let field = |key: Name, label: String| {
            let (original, editable) = match doc.get_key(&info, key.as_bytes()) {
                Ok(Object::String(value)) => (value.to_text(), true),
                Ok(Object::Null) => (String::new(), true),
                _ => (String::new(), false),
            };
            MetadataField {
                key,
                label,
                value: original.clone(),
                original,
                editable,
            }
        };
        let mut fields: Vec<_> = METADATA_FIELDS
            .iter()
            .map(|&(key, label)| field(Name::from(key), label.to_owned()))
            .collect();
        fields.extend(
            info.iter()
                .filter(|(key, _)| {
                    !METADATA_FIELDS
                        .iter()
                        .any(|(standard, _)| key.as_bytes() == standard.as_bytes())
                })
                .filter_map(|(key, _)| {
                    let field = field(key.clone(), key.as_str_lossy().into_owned());
                    field.editable.then_some(field)
                }),
        );
        Self {
            fields,
            ..Self::default()
        }
    }

    fn is_dirty(&self) -> bool {
        !self.new_key.is_empty() || self.fields.iter().any(|f| f.value != f.original)
    }

    fn show(&mut self, ui: &mut egui::Ui, doc: &Document) -> Option<MetadataChanges> {
        ui.heading("Document metadata");
        let label_width = 95.0_f32.min(ui.available_width() * 0.42);
        let value_width =
            (ui.available_width() - label_width - ui.spacing().item_spacing.x).clamp(75.0, 250.0);
        egui::Grid::new("metadata").num_columns(2).show(ui, |ui| {
            for field in &mut self.fields {
                ui.add_sized(
                    [label_width, ui.spacing().interact_size.y],
                    egui::Label::new(&field.label).truncate(),
                )
                .on_hover_text(&field.label);
                if field.editable {
                    let mut edit = egui::TextEdit::singleline(&mut field.value)
                        .id_salt(&field.key)
                        .desired_width(value_width);
                    if matches!(field.key.as_bytes(), b"CreationDate" | b"ModDate") {
                        edit = edit.hint_text("D:YYYYMMDDHHmmSS");
                    }
                    ui.add(edit);
                } else {
                    ui.weak("Non-text value");
                }
                ui.end_row();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_key)
                    .hint_text("Custom field name")
                    .desired_width(ui.available_width().min(135.0)),
            );
            if ui
                .add_enabled(
                    !self.new_key.trim().is_empty(),
                    egui::Button::new("Add field"),
                )
                .clicked()
            {
                let label = self.new_key.trim().to_string();
                let key = Name::from(label.as_str());
                if label.chars().any(char::is_control) || label.starts_with('/') {
                    self.error = Some(
                        "Enter a field name without a leading slash or control characters.".into(),
                    );
                } else if self.fields.iter().any(|f| f.key == key)
                    || doc
                        .info()
                        .is_some_and(|info| info.get(key.as_bytes()).is_some())
                {
                    self.error = Some("A field with that name already exists.".into());
                } else {
                    self.fields.push(MetadataField {
                        key,
                        label,
                        original: String::new(),
                        value: String::new(),
                        editable: true,
                    });
                    self.new_key.clear();
                    self.error = None;
                }
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.weak("Clear a value to remove it. Apply changes, then save the PDF.");
        let mut apply = false;
        ui.horizontal(|ui| {
            let changed = self.fields.iter().any(|f| f.value != f.original);
            apply = ui
                .add_enabled(changed, egui::Button::new("Apply metadata"))
                .clicked();
            if ui
                .add_enabled(self.is_dirty(), egui::Button::new("Reset"))
                .clicked()
            {
                *self = Self::from_document(doc);
            }
        });
        apply.then(|| {
            self.fields
                .iter()
                .filter(|f| f.value != f.original)
                .map(|f| {
                    (
                        f.key.clone(),
                        (!f.value.is_empty()).then(|| f.value.clone()),
                    )
                })
                .collect()
        })
    }
}

fn objects_tab(ui: &mut egui::Ui, doc: &Document, insp: &mut Inspector) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Object");
        let field = ui.add(
            egui::TextEdit::singleline(&mut insp.object_input)
                .hint_text("number")
                .desired_width(70.0),
        );
        let go = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui.button("Open").clicked() || go)
            && let Ok(n) = insp.object_input.trim().parse::<u32>()
        {
            let generation = match doc.xref_entry(n) {
                Some(atelier_syntax::XrefEntry::Offset { generation, .. }) => generation,
                _ => 0,
            };
            insp.pin(ObjRef::new(n, generation), String::new());
        }
        let pick = ui
            .add(egui::Button::selectable(insp.picking, "⌖ Point to select"))
            .on_hover_text("Click an annotation, field or page to show its object");
        if pick.clicked() {
            insp.picking = !insp.picking;
            insp.hover = None;
        }
    });
    if insp.picking {
        ui.colored_label(
            ui.visuals().hyperlink_color,
            "Click something on the page. Esc cancels.",
        );
    }
    let mut tree = Tree { doc, show: None };
    // With stream data open, the tree takes the top half.
    let tree_height = if insp.stream.is_some() {
        ui.available_height() * 0.5
    } else {
        f32::INFINITY
    };
    egui::ScrollArea::both()
        .id_salt("object-tree")
        .max_height(tree_height)
        .auto_shrink(false)
        .show(ui, |ui| {
            if let Some((r, label)) = &insp.pinned {
                let obj = doc.get(*r).unwrap_or(Object::Null);
                let title = if label.is_empty() {
                    r.to_string()
                } else {
                    format!("{r} ({label})")
                };
                // Picked objects open, and a new pick gets a fresh tree.
                let path = format!("pinned-{r}");
                let open = std::mem::take(&mut insp.open_pinned);
                node(ui, &mut tree, &title, &obj, path, 0, open);
            }
            let trailer = Object::Dict(doc.trailer().clone());
            node(
                ui,
                &mut tree,
                "Trailer",
                &trailer,
                "trailer".into(),
                0,
                false,
            );
        });
    if let Some((title, stream)) = tree.show {
        let text = match doc.decode_stream(&stream) {
            Ok(d) => preview(&d.data, PREVIEW_LIMIT),
            Err(e) => format!("Could not decode this stream: {e}"),
        };
        insp.stream = Some((title, text));
    }
    let mut close = false;
    if let Some((title, text)) = &insp.stream {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong());
            if ui.small_button("Close").clicked() {
                close = true;
            }
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(text.clone());
            }
        });
        egui::ScrollArea::both()
            .id_salt("stream-data")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut text.as_str())
                        .code_editor()
                        .desired_width(f32::INFINITY),
                );
            });
    }
    if close {
        insp.stream = None;
    }
}

/// The object tree being drawn: the document, and the stream picked to
/// show.
struct Tree<'a> {
    doc: &'a Document,
    show: Option<(String, atelier_syntax::Stream)>,
}

/// One object in the tree. References open to the object they point at.
fn node(
    ui: &mut egui::Ui,
    tree: &mut Tree<'_>,
    label: &str,
    obj: &Object,
    path: String,
    depth: usize,
    open: bool,
) {
    let doc = tree.doc;
    if depth > MAX_DEPTH {
        ui.label("… (too deep)");
        return;
    }
    let (target, title) = match obj {
        Object::Reference(r) => {
            let t = doc.get(*r).unwrap_or(Object::Null);
            let s = format!("{label}  →  {r}  {}", summary(&t));
            (t, s)
        }
        other => (other.clone(), format!("{label}  {}", summary(other))),
    };
    if !has_children(&target) {
        ui.label(RichText::new(title).monospace());
        return;
    }
    egui::CollapsingHeader::new(RichText::new(title).monospace())
        .id_salt(&path)
        .open(open.then_some(true))
        .show(ui, |ui| {
            if let Object::Stream(s) = &target {
                let name = match obj {
                    Object::Reference(r) => format!("Stream {r}"),
                    _ => format!("Stream {label}"),
                };
                if ui.small_button("Show data").clicked() {
                    tree.show = Some((name, s.clone()));
                }
            }
            for (i, (key, child)) in children(&target).into_iter().enumerate() {
                node(
                    ui,
                    tree,
                    &key,
                    &child,
                    format!("{path}/{i}"),
                    depth + 1,
                    false,
                );
            }
        });
}

impl Viewer {
    /// The form's scripts that check and work out values, each blocked
    /// until allowed here.
    fn form_scripts_ui(&mut self, ui: &mut egui::Ui) {
        let names: Vec<String> = self
            .open
            .as_ref()
            .and_then(|o| o.form.as_ref())
            .map(|fv| fv.form.fields.iter().map(|f| f.name.clone()).collect())
            .unwrap_or_default();
        let Some(state) = self.open.as_mut().and_then(|o| o.scripts.as_mut()) else {
            return;
        };
        let total = state.runnable().len();
        if total == 0 {
            return;
        }
        let allowed = state.allowed_count();
        egui::CollapsingHeader::new(
            RichText::new(format!("Form scripts: {allowed} of {total} allowed")).strong(),
        )
        .id_salt("form-scripts")
        .default_open(allowed == 0)
        .show(ui, |ui| {
            ui.label(
                "These scripts check what is typed and work out totals. They are blocked \
                 until you allow them. Allowed scripts run in a sandbox that can only read \
                 and set this form's fields: no files, no network, nothing else on your \
                 computer.",
            );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(allowed < total, egui::Button::new("Allow all"))
                    .clicked()
                {
                    state.allow_all();
                }
                if ui
                    .add_enabled(allowed > 0, egui::Button::new("Block all"))
                    .clicked()
                {
                    state.allowed.clear();
                }
            });
            let mut rows: Vec<(String, String)> = state
                .all
                .document
                .iter()
                .map(|(n, s)| {
                    (
                        format!("Document script \"{n}\" (defines helpers)"),
                        s.clone(),
                    )
                })
                .collect();
            for (i, f) in state.all.fields.iter().enumerate() {
                let name = names.get(i).map_or("?", String::as_str);
                for (what, s) in [
                    ("checks typing", &f.keystroke),
                    ("checks the value", &f.validate),
                    ("works out its value", &f.calculate),
                ] {
                    if let Some(s) = s {
                        rows.push((format!("Field {name}: {what}"), s.clone()));
                    }
                }
            }
            let mut toggle = None;
            egui::ScrollArea::vertical()
                .id_salt("form-script-list")
                .max_height(320.0)
                .show(ui, |ui| {
                    for (i, (label, source)) in rows.iter().enumerate() {
                        let mut on = state.is_allowed(source);
                        if ui.checkbox(&mut on, label.as_str()).changed() {
                            toggle = Some(source.clone());
                        }
                        egui::CollapsingHeader::new(RichText::new("Show the script").small())
                            .id_salt(("form-script", i))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut source.as_str())
                                        .code_editor()
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(1),
                                );
                            });
                    }
                });
            if let Some(s) = toggle {
                state.toggle(&s);
            }
            if state.all.fields.iter().any(|f| f.format.is_some()) {
                ui.label(
                    RichText::new(
                        "Formatting scripts (how a value looks, such as 1,234.50) are not run \
                         yet; values show as typed.",
                    )
                    .weak()
                    .small(),
                );
            }
        });
        ui.separator();
    }

    /// While picking: the object under the pointer, and a click pins it.
    /// Returns whether picking took the pointer.
    pub(super) fn pick_pointer(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        at: Option<(f64, f64)>,
    ) -> bool {
        if !self.inspector.picking {
            return false;
        }
        if !self.inspector.open || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.inspector.picking = false;
            self.inspector.hover = None;
            return true;
        }
        let Some(o) = &self.open else { return false };
        self.inspector.hover = at.and_then(|(lx, ly)| {
            let (page, _, _) = o.layout.page_at(lx, ly)?;
            let user = o.layout.to_user(page, lx, ly)?;
            let p = o.doc.pages().ok()?.get(page)?;
            object_at(&o.doc, p, user.x, user.y).map(|picked| (page, picked))
        });
        if self.inspector.hover.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        if response.clicked()
            && let Some((page, picked)) = self.inspector.hover.take()
        {
            let label = if picked.rect.is_none() {
                format!("page {}", page + 1)
            } else {
                picked.label
            };
            let insp = &mut self.inspector;
            insp.pin(picked.obj, label);
            insp.picking = false;
            insp.tab = Tab::Objects;
        }
        true
    }

    /// The outline of the object under the pointer while picking.
    pub(super) fn draw_pick(&self, ui: &egui::Ui, origin: Pos2) {
        let Some((page, picked)) = &self.inspector.hover else {
            return;
        };
        let rect = match &picked.rect {
            Some(r) => self.user_rect(*page, r, origin),
            None => self.open.as_ref().and_then(|o| {
                let r = o.layout.page_rect(*page)?;
                let shift = self.centre_shift();
                Some(egui::Rect::from_min_size(
                    origin + egui::Vec2::new((r.x + shift) as f32, r.y as f32),
                    egui::Vec2::new(r.w as f32, r.h as f32),
                ))
            }),
        };
        if let Some(r) = rect {
            let p = ui.painter();
            p.rect_filled(r, 0.0, PICK_FILL);
            p.rect_stroke(r, 0.0, Stroke::new(2.0, RISKY), StrokeKind::Outside);
        }
    }
}

/// Edits standard PDF text appearance properties; zero size/leading means automatic.
fn field_style_controls(
    ui: &mut egui::Ui,
    style: &mut atelier_form::FieldStyle,
    fonts: &[Vec<u8>],
) -> bool {
    let before = style.clone();
    let da = &mut style.appearance;
    egui::ComboBox::from_id_salt("font-resource")
        .width(ui.available_width().min(160.0))
        .truncate()
        .selected_text(
            da.font
                .as_ref()
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .unwrap_or_else(|| "Automatic font".into()),
        )
        .show_ui(ui, |ui| {
            for font in fonts {
                ui.selectable_value(
                    &mut da.font,
                    Some(font.clone()),
                    String::from_utf8_lossy(font),
                );
            }
        });
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::DragValue::new(&mut da.size)
                .prefix("Font size ")
                .range(0.0..=1000.0)
                .speed(0.25),
        );
        ui.add(
            egui::DragValue::new(&mut da.leading)
                .prefix("Line spacing ")
                .range(0.0..=10000.0)
                .speed(0.25),
        );
    });
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::DragValue::new(&mut da.character_spacing)
                .prefix("Character spacing ")
                .range(-1000.0..=1000.0)
                .speed(0.1),
        );
        ui.add(
            egui::DragValue::new(&mut da.word_spacing)
                .prefix("Word spacing ")
                .range(-1000.0..=1000.0)
                .speed(0.1),
        );
    });
    ui.weak(
        "Size 0: fit text. Line spacing 0: automatic. Coordinates use the PDF bottom-left origin.",
    );
    ui.horizontal(|ui| {
        ui.selectable_value(&mut style.alignment, 0, "Left");
        ui.selectable_value(&mut style.alignment, 1, "Center");
        ui.selectable_value(&mut style.alignment, 2, "Right");
    });
    // Preserve authored gray/CMYK values until a color is explicitly edited.
    let numbers: Vec<f32> = da
        .color
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    let mut rgb = match numbers.as_slice() {
        [g] => [*g; 3],
        [r, g, b] => [*r, *g, *b],
        [c, m, y, k] => [
            (1.0 - c) * (1.0 - k),
            (1.0 - m) * (1.0 - k),
            (1.0 - y) * (1.0 - k),
        ],
        _ => [0.0; 3],
    };
    ui.horizontal(|ui| {
        ui.label("Text color");
        if ui.color_edit_button_rgb(&mut rgb).changed() {
            da.color = format!("{} {} {} rg", rgb[0], rgb[1], rgb[2]);
        }
    });
    *style != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_field_text_does_not_set_inspector_minimum_width() {
        let ctx = egui::Context::default();
        let mut viewer = Viewer::blank(
            ctx.clone(),
            crate::settings::Settings {
                check_updates: false,
                ocr: false,
                orient_on_open: false,
                ..Default::default()
            },
        );
        let doc = Document::open(super::super::quality_tests::fixture(1)).unwrap();
        let mut update = doc.update();
        let reference = ObjRef::new(4, 0);
        let Object::Dict(mut field) = update.get(reference).unwrap() else {
            panic!("missing fixture field")
        };
        let text = Object::String(atelier_syntax::PdfString::from_text(
            &"LongUnbrokenFieldText".repeat(50),
        ));
        field.insert("T", text.clone());
        field.insert("V", text);
        field.insert("Ff", Object::Integer(1));
        update.set(reference, Object::Dict(field));
        viewer.open_bytes(update.to_bytes().unwrap(), "Fields.pdf".into(), None);
        viewer.inspector.tab = Tab::Fields;
        let mut draw = |events| {
            let mut remaining = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(900.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    viewer.inspector_panel(ui);
                    remaining = ui.available_rect_before_wrap();
                },
            );
            output.textures_delta.clear();
            remaining.right()
        };
        let edge = draw(Vec::new());
        assert!(
            edge > 450.0,
            "long field text forced the inspector wider: {edge}"
        );
        let from = egui::pos2(edge, 300.0);
        let to = from + egui::vec2(160.0, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![egui::Event::PointerMoved(from)]);
        draw(vec![button(from, true)]);
        draw(vec![egui::Event::PointerMoved(to)]);
        draw(vec![button(to, false)]);
        let resized = draw(Vec::new());
        assert!(
            resized > edge + 100.0,
            "inspector would not shrink: {edge} to {resized}"
        );
    }
}
