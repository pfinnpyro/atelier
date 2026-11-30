use std::sync::Arc;

use atelier_syntax::{Dict, Document, ObjRef, Object, PdfString, Stream, Update};
use eframe::egui;
use image::ImageDecoder;

use super::{Creator, name, numbers};

pub(super) const MAX_BLOCKS: usize = 128;
const MAX_IMAGE_PIXELS: usize = 8_000_000;
pub(super) const MAX_PROJECT_IMAGE_PIXELS: usize = 64_000_000;
pub(super) const MAX_TEXT: usize = 100_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Alignment {
    Left,
    Center,
    Right,
}

impl Alignment {
    pub(super) fn offset(self, available: f64, width: f64) -> f64 {
        let extra = (available - width).max(0.0);
        match self {
            Self::Left => 0.0,
            Self::Center => extra / 2.0,
            Self::Right => extra,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TextStyle {
    Body,
    Heading,
    Caption,
}

impl TextStyle {
    pub(super) fn scale(self) -> f64 {
        match self {
            Self::Body => 1.0,
            Self::Heading => 1.5,
            Self::Caption => 0.8,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Body => "Body",
            Self::Heading => "Heading",
            Self::Caption => "Caption",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Raster {
    pub width: usize,
    pub height: usize,
    pub rgba: Arc<[u8]>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Content {
    Text(String, TextStyle),
    Image(Raster, bool),
    Table(super::table::Table, bool),
    Chart(String, bool),
}

impl Content {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Text(..) => "Text",
            Self::Image(..) => "Image",
            Self::Table(..) => "Table",
            Self::Chart(..) => "Chart",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Block {
    pub alignment: Alignment,
    pub width: u8,
    pub color: [u8; 3],
    pub content: Content,
}

impl Block {
    pub(super) fn new(content: Content) -> Self {
        let color = if matches!(content, Content::Text(..)) {
            [20, 20, 20]
        } else {
            [39, 96, 164]
        };
        Self {
            alignment: Alignment::Left,
            width: 100,
            color,
            content,
        }
    }

    pub(super) fn text(text: String) -> Self {
        Self::new(Content::Text(text, TextStyle::Body))
    }

    pub(super) fn object(&self, image: Option<ObjRef>) -> Object {
        let mut dict = Dict::new();
        dict.insert("Kind", name(self.content.label()));
        dict.insert("Alignment", name(self.alignment.label()));
        dict.insert("Width", Object::Integer(self.width.into()));
        dict.insert("Color", numbers(&self.color.map(f64::from)));
        match &self.content {
            Content::Text(text, style) => {
                dict.insert("Text", Object::String(PdfString::from_text(text)));
                dict.insert("Style", name(style.label()));
            }
            Content::Image(_, frame) => {
                if let Some(image) = image {
                    dict.insert("Image", Object::Reference(image));
                }
                dict.insert("Frame", Object::Bool(*frame));
            }
            Content::Table(table, header) => {
                dict.insert("TableData", table.object());
                dict.insert("Option", Object::Bool(*header));
            }
            Content::Chart(text, header) => {
                dict.insert("Text", Object::String(PdfString::from_text(text)));
                dict.insert("Option", Object::Bool(*header));
            }
        }
        Object::Dict(dict)
    }

    pub(super) fn read(doc: &Document, value: &Object, image_budget: &mut usize) -> Option<Self> {
        let dict = doc.resolve_dict(value).ok()?;
        let alignment = match dict.get(b"Alignment")?.as_name()?.as_bytes() {
            b"Left" => Alignment::Left,
            b"Center" => Alignment::Center,
            b"Right" => Alignment::Right,
            _ => return None,
        };
        let width = u8::try_from(dict.get(b"Width")?.as_i64()?).ok()?;
        if !(20..=100).contains(&width) {
            return None;
        }
        let values = dict.get(b"Color")?.as_array()?;
        let color = std::array::from_fn(|i| values.get(i).and_then(Object::as_f64).unwrap_or(-1.0));
        if !color.iter().all(|v| (0.0..=255.0).contains(v)) {
            return None;
        }
        let read_text = || {
            let text = dict.get(b"Text")?.as_string()?.to_text();
            (text.chars().count() <= MAX_TEXT).then_some(text)
        };
        let option = || dict.get(b"Option")?.as_bool();
        let content = match dict.get(b"Kind")?.as_name()?.as_bytes() {
            b"Text" => {
                let style = match dict.get(b"Style")?.as_name()?.as_bytes() {
                    b"Body" => TextStyle::Body,
                    b"Heading" => TextStyle::Heading,
                    b"Caption" => TextStyle::Caption,
                    _ => return None,
                };
                Content::Text(read_text()?, style)
            }
            b"Image" => Content::Image(
                Raster::read(doc, dict.get(b"Image")?, image_budget)?,
                dict.get(b"Frame")?.as_bool()?,
            ),
            b"Table" => Content::Table(
                if let Some(value) = dict.get(b"TableData") {
                    super::table::Table::read(&doc.resolve_dict(value).ok()?)?
                } else {
                    read_text()?.into()
                },
                option()?,
            ),
            b"Chart" => Content::Chart(read_text()?, option()?),
            _ => return None,
        };
        Some(Self {
            alignment,
            width,
            color: color.map(|v| v as u8),
            content,
        })
    }
}

impl Raster {
    pub(super) fn pick() -> Result<Option<Self>, String> {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG or JPEG image", &["png", "jpg", "jpeg"])
            .pick_file()
        else {
            return Ok(None);
        };
        let decoder = image::ImageReader::open(&path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .into_decoder()
            .map_err(|e| e.to_string())?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS as u64 {
            return Err("Choose an image with at most eight million pixels.".into());
        }
        let rgba = image::DynamicImage::from_decoder(decoder)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        Ok(Some(Self {
            width: w as usize,
            height: h as usize,
            rgba: rgba.into_raw().into(),
        }))
    }

    fn stream(&self, data: &[u8], space: &str) -> Stream {
        let mut dict = Dict::new();
        dict.insert("Type", name("XObject"));
        dict.insert("Subtype", name("Image"));
        dict.insert("ColorSpace", name(space));
        dict.insert("Width", Object::Integer(self.width as i64));
        dict.insert("Height", Object::Integer(self.height as i64));
        dict.insert("BitsPerComponent", Object::Integer(8));
        dict.insert("Filter", name("FlateDecode"));
        Stream {
            dict,
            data: atelier_filters::encode_flate(data).into(),
        }
    }

    pub(super) fn write(&self, update: &mut Update<'_>) -> ObjRef {
        let rgb: Vec<_> = self
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        let mut stream = self.stream(&rgb, "DeviceRGB");
        if self
            .rgba
            .iter()
            .skip(3)
            .step_by(4)
            .any(|alpha| *alpha != 255)
        {
            let alpha: Vec<_> = self.rgba.iter().skip(3).step_by(4).copied().collect();
            let mask = update.add(Object::Stream(self.stream(&alpha, "DeviceGray")));
            stream.dict.insert("SMask", Object::Reference(mask));
        }
        update.add(Object::Stream(stream))
    }

    fn read(doc: &Document, value: &Object, image_budget: &mut usize) -> Option<Self> {
        let Object::Stream(image) = doc.resolve(value).ok()? else {
            return None;
        };
        let width = usize::try_from(image.dict.get(b"Width")?.as_i64()?).ok()?;
        let height = usize::try_from(image.dict.get(b"Height")?.as_i64()?).ok()?;
        let pixels = width.checked_mul(height)?;
        if pixels == 0 || pixels > MAX_IMAGE_PIXELS {
            return None;
        }
        *image_budget = image_budget.checked_sub(pixels)?;
        let rgb = doc.decode_stream(&image).ok()?.data;
        if rgb.len() != pixels * 3 {
            return None;
        }
        let alpha = if let Some(mask) = image.dict.get(b"SMask") {
            let Object::Stream(mask) = doc.resolve(mask).ok()? else {
                return None;
            };
            let data = doc.decode_stream(&mask).ok()?.data;
            if data.len() != pixels {
                return None;
            }
            Some(data)
        } else {
            None
        };
        let rgba: Vec<_> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .flat_map(|(i, rgb)| [rgb[0], rgb[1], rgb[2], alpha.as_ref().map_or(255, |a| a[i])])
            .collect();
        Some(Self {
            width,
            height,
            rgba: rgba.into(),
        })
    }
}

impl Creator {
    pub(super) fn insert_menu(ui: &mut egui::Ui) -> Option<Result<Option<Block>, String>> {
        for (label, style) in [
            ("Paragraph", TextStyle::Body),
            ("Heading", TextStyle::Heading),
        ] {
            if ui.button(label).clicked() {
                ui.close();
                return Some(Ok(Some(Block::new(Content::Text(String::new(), style)))));
            }
        }
        if ui.button("Image…").clicked() {
            ui.close();
            return Some(
                Raster::pick()
                    .map(|image| image.map(|image| Block::new(Content::Image(image, false)))),
            );
        }
        if ui.button("Table").clicked() {
            ui.close();
            return Some(Ok(Some(Block::new(Content::Table(
                super::table::Table {
                    cells: vec![vec![String::new(); 2]; 2],
                    spans: Vec::new(),
                },
                false,
            )))));
        }
        if ui.button("Chart").clicked() {
            ui.close();
            return Some(Ok(Some(Block::new(Content::Chart(
                "A,10\nB,15\nC,8".into(),
                false,
            )))));
        }
        None
    }

    pub(super) fn block_controls(&mut self, ui: &mut egui::Ui, selected: usize) {
        let block = &mut self.blocks[selected];
        ui.push_id(selected, |ui| {
            egui::CollapsingHeader::new("Appearance")
                .default_open(matches!(block.content, Content::Text(..)))
                .show(ui, |ui| {
                    egui::Grid::new("block-style").show(ui, |ui| {
                        let alignment = ui.label("Alignment");
                        egui::ComboBox::from_id_salt("alignment")
                            .selected_text(block.alignment.label())
                            .width(95.0)
                            .show_ui(ui, |ui| {
                                for value in [Alignment::Left, Alignment::Center, Alignment::Right]
                                {
                                    ui.selectable_value(&mut block.alignment, value, value.label());
                                }
                            })
                            .response
                            .labelled_by(alignment.id);
                        ui.end_row();
                        let width = ui.label("Width");
                        ui.add(
                            egui::DragValue::new(&mut block.width)
                                .range(20..=100)
                                .suffix("%"),
                        )
                        .labelled_by(width.id)
                        .on_hover_text("Percentage of the column width");
                        ui.end_row();
                        let color = ui.label("Color");
                        ui.color_edit_button_srgb(&mut block.color)
                            .labelled_by(color.id);
                        ui.end_row();
                    })
                });
            let (text, hint) = match &mut block.content {
                Content::Text(_, style) => {
                    egui::ComboBox::from_id_salt("text-style")
                        .selected_text(style.label())
                        .show_ui(ui, |ui| {
                            for value in [TextStyle::Body, TextStyle::Heading, TextStyle::Caption] {
                                ui.selectable_value(style, value, value.label());
                            }
                        });
                    return;
                }
                Content::Image(image, frame) => {
                    ui.label(format!("{} × {} pixels", image.width, image.height));
                    ui.checkbox(frame, "Frame");
                    if ui.button("Replace image…").clicked() {
                        match Raster::pick() {
                            Ok(Some(replacement)) => *image = replacement,
                            Ok(None) => (),
                            Err(error) => self.error = Some(error),
                        }
                    }
                    return;
                }
                Content::Table(_, header) => {
                    ui.checkbox(header, "Repeat first row as header");
                    return;
                }
                Content::Chart(text, line) => {
                    ui.checkbox(line, "Line chart");
                    ui.label(
                        "Enter a label and a numeric value on each line, separated by a comma.",
                    );
                    (text, "Chart data")
                }
            };
            ui.add(
                egui::TextEdit::multiline(text)
                    .desired_width(ui.available_width())
                    .desired_rows(5)
                    .hint_text(hint)
                    .char_limit(MAX_TEXT),
            );
        });
    }
}
