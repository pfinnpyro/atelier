use std::collections::HashSet;

use atelier_form::PageNumberStyle;
use eframe::egui;

use super::Viewer;

pub(super) struct Navigation {
    start: usize,
    end: usize,
    first_number: usize,
    prefix: String,
    style: PageNumberStyle,
    bookmark_page: usize,
    title: String,
    bookmark: Option<usize>,
    section: Option<bool>,
}

impl Viewer {
    pub(super) fn open_navigation(&mut self) {
        let current = self.current_page();
        self.open_page_navigation(current, current, None);
    }

    pub(super) fn open_page_navigation(
        &mut self,
        first: usize,
        last: usize,
        section: Option<bool>,
    ) {
        let Some(open) = &self.open else {
            return;
        };
        if let Err(error) = open.doc.signature_write_policy().check(false) {
            self.error = Some(error.to_string());
            return;
        }
        let bookmark = if section == Some(false) {
            atelier_view::bookmarks(&open.doc)
                .into_iter()
                .enumerate()
                .find(|(_, item)| item.page == Some(first))
        } else {
            None
        };
        self.navigation = Some(Navigation {
            start: first + 1,
            end: last + 1,
            first_number: 1,
            prefix: String::new(),
            style: PageNumberStyle::Decimal,
            bookmark_page: first + 1,
            title: bookmark
                .as_ref()
                .map_or_else(String::new, |(_, item)| item.title.clone()),
            bookmark: bookmark.map(|(index, _)| index),
            section,
        });
    }

    pub(super) fn navigation_window(&mut self, ctx: &egui::Context) {
        let Some(mut navigation) = self.navigation.take() else {
            return;
        };
        let Some(open) = &self.open else {
            return;
        };
        let count = open.layout.page_count().max(1);
        let bookmarks = atelier_view::bookmarks(&open.doc);
        let mut shown = true;
        let mut label_pages = false;
        let mut apply_bookmark = false;
        egui::Window::new(match navigation.section {
            Some(true) => "Page Labels",
            Some(false) => "Bookmarks",
            None => "Page Labels and Bookmarks",
        })
        .default_width(460.0)
        .open(&mut shown)
        .show(ctx, |ui| {
            if navigation.section != Some(false) {
                ui.heading("Page labels");
                ui.horizontal_wrapped(|ui| {
                    ui.label("First page");
                    ui.add(egui::DragValue::new(&mut navigation.start).range(1..=count));
                    ui.label("Last page");
                    ui.add(
                        egui::DragValue::new(&mut navigation.end).range(navigation.start..=count),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("label-number-style")
                        .selected_text(style_label(navigation.style))
                        .show_ui(ui, |ui| {
                            for style in [
                                PageNumberStyle::Decimal,
                                PageNumberStyle::RomanLower,
                                PageNumberStyle::RomanUpper,
                                PageNumberStyle::PrefixOnly,
                            ] {
                                ui.selectable_value(
                                    &mut navigation.style,
                                    style,
                                    style_label(style),
                                );
                            }
                        });
                    if navigation.style != PageNumberStyle::PrefixOnly {
                        ui.label("Start at");
                        ui.add(egui::DragValue::new(&mut navigation.first_number).range(1..=99999));
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut navigation.prefix)
                        .hint_text("Optional prefix")
                        .char_limit(64),
                );
                label_pages = ui
                    .add_enabled(
                        navigation.end >= navigation.start
                            && (navigation.style != PageNumberStyle::PrefixOnly
                                || !navigation.prefix.is_empty()),
                        egui::Button::new("Apply page labels"),
                    )
                    .clicked();
            }
            if navigation.section != Some(true) {
                if navigation.section.is_none() {
                    ui.separator();
                }
                ui.heading("Bookmarks");
                let picked = navigation.bookmark.and_then(|i| bookmarks.get(i));
                egui::ComboBox::from_id_salt("edit-bookmark")
                    .selected_text(picked.map_or("New bookmark", |item| &item.title))
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(&mut navigation.bookmark, None, "New bookmark")
                            .clicked()
                        {
                            navigation.title.clear();
                        }
                        for (index, item) in bookmarks.iter().enumerate() {
                            let indent = "  ".repeat(item.depth.min(12));
                            if ui
                                .selectable_value(
                                    &mut navigation.bookmark,
                                    Some(index),
                                    format!("{indent}{}", item.title),
                                )
                                .clicked()
                            {
                                navigation.title = item.title.clone();
                            }
                        }
                    });
                if navigation.bookmark.is_none() {
                    ui.horizontal(|ui| {
                        ui.label("Destination page");
                        ui.add(
                            egui::DragValue::new(&mut navigation.bookmark_page).range(1..=count),
                        );
                    });
                }
                ui.add(
                    egui::TextEdit::singleline(&mut navigation.title)
                        .hint_text("Bookmark title")
                        .char_limit(256),
                );
                apply_bookmark = ui
                    .add_enabled(
                        !navigation.title.trim().is_empty(),
                        egui::Button::new(if picked.is_some() {
                            "Rename bookmark"
                        } else {
                            "Add bookmark"
                        }),
                    )
                    .clicked();
            }
        });
        if label_pages || apply_bookmark {
            self.finish_editing(true);
            let open = self.open.as_mut().unwrap();
            let before = open.session.clone();
            if label_pages {
                open.session.set_page_labels(
                    navigation.start - 1..=navigation.end - 1,
                    &navigation.prefix,
                    navigation.style,
                    navigation.first_number,
                );
            }
            if apply_bookmark {
                let title = navigation.title.trim();
                if let Some(index) = navigation.bookmark {
                    if !open.session.rename_bookmark_at(index, title) {
                        self.error =
                            Some("That bookmark has changed. Reopen the navigation editor.".into());
                    }
                } else {
                    open.session
                        .add_bookmark(navigation.bookmark_page - 1, title);
                    navigation.title.clear();
                }
            }
            if self.try_rebuild(&HashSet::new(), false) {
                let open = self.open.as_mut().unwrap();
                open.page_labels = atelier_form::page_labels(&open.doc);
                open.outline = None;
                open.outline_asked = false;
            } else {
                self.open.as_mut().unwrap().session = before;
            }
        }
        if shown {
            self.navigation = Some(navigation);
        }
    }
}

fn style_label(style: PageNumberStyle) -> &'static str {
    match style {
        PageNumberStyle::Decimal => "1, 2, 3",
        PageNumberStyle::RomanLower => "i, ii, iii",
        PageNumberStyle::RomanUpper => "I, II, III",
        PageNumberStyle::PrefixOnly => "Prefix only",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn labels_and_bookmarks_follow_a_page_through_reorder_and_export() {
        let doc = atelier_syntax::Document::open(super::super::quality_tests::fixture(3)).unwrap();
        let mut session = atelier_form::Session::new(Arc::new(doc));
        session.set_page_labels(0..=2, "Section ", PageNumberStyle::RomanLower, 1);
        session.add_bookmark(1, "Before rename");
        assert!(session.rename_bookmark_at(0, "Résumé"));
        session.move_pages(&[1], 0);
        let doc = session.build().unwrap().doc;
        assert_eq!(
            atelier_form::page_labels(&doc).unwrap(),
            ["Section ii", "Section i", "Section iii"]
        );
        let bookmarks = atelier_view::bookmarks(&doc);
        assert_eq!(bookmarks[0].title, "Résumé");
        assert_eq!(bookmarks[0].page, Some(0));
        let extract = atelier_syntax::Document::open(session.extract(&[2, 0]).unwrap()).unwrap();
        assert_eq!(
            atelier_form::page_labels(&extract).unwrap(),
            ["Section iii", "Section ii"]
        );
        assert_eq!(atelier_view::bookmarks(&extract)[0].page, Some(1));
    }
}
