//! Places a generated text or image tile in page content.

use atelier_syntax::{Dict, Document, Error, Name, ObjRef, Object, Page, Result, Stream, Update};

use crate::pages::Copier;

pub struct WatermarkPlacement {
    /// Top-left rectangle as fractions of the visible, rotated page.
    pub bounds: [f64; 4],
    pub opacity: f64,
    /// Clockwise degrees in the displayed page.
    pub rotation: f64,
    pub foreground: bool,
    pub repeat_horizontal: usize,
    pub repeat_vertical: usize,
    pub horizontal_step: f64,
    pub vertical_step: f64,
}

fn structure(message: &str) -> Error {
    Error::Structure(message.into())
}

fn stream(update: &mut Update<'_>, dict: Dict, data: Vec<u8>) -> Object {
    Object::Reference(update.add(Object::Stream(Stream {
        dict,
        data: data.into(),
    })))
}

fn name(text: &str) -> Object {
    Object::Name(Name::new(text))
}

fn register(
    update: &Update<'_>,
    resources: &mut Dict,
    category: &str,
    prefix: &str,
    object: Object,
) -> Result<String> {
    let mut entries = match resources.get(category.as_bytes()) {
        None => Dict::new(),
        Some(value) => match update.resolve(value)? {
            Object::Dict(entries) => entries,
            _ => {
                return Err(structure(
                    "watermark resource category must be a dictionary",
                ));
            }
        },
    };
    let key = (0..)
        .map(|n| format!("{prefix}{n}"))
        .find(|key| entries.get(key.as_bytes()).is_none())
        .expect("a finite dictionary has an unused key");
    entries.insert(key.as_str(), object);
    resources.insert(category, Object::Dict(entries));
    Ok(key)
}

pub fn place_watermark(
    update: &mut Update<'_>,
    tile: &Document,
    indices: &[usize],
    placement: &WatermarkPlacement,
) -> Result<()> {
    let pages = tile.pages()?;
    let [page] = pages else {
        return Err(structure("watermark tile must contain one page"));
    };
    let (width, height) = (page.media_box.width(), page.media_box.height());
    let mut group = Dict::new();
    group.insert("S", name("Transparency"));
    group.insert("I", Object::Bool(true));
    let resources = Copier::new(tile, &[]).resources(update, page)?;
    let mut dict = Dict::new();
    dict.insert("Type", name("XObject"));
    dict.insert("Subtype", name("Form"));
    dict.insert(
        "BBox",
        Object::Array([0.0, 0.0, width, height].map(Object::Real).to_vec()),
    );
    dict.insert("Resources", Object::Dict(resources));
    dict.insert("Group", Object::Dict(group));
    let form = stream(update, dict, page.contents(tile)?);

    let mut state = Dict::new();
    state.insert("Type", name("ExtGState"));
    state.insert("ca", Object::Real(placement.opacity));
    state.insert("CA", Object::Real(placement.opacity));
    let state = Object::Reference(update.add(Object::Dict(state)));

    let doc = update.document();
    if doc.version().as_str() < "1.4" {
        let root = doc
            .trailer()
            .get(b"Root")
            .and_then(Object::as_reference)
            .ok_or_else(|| structure("watermark requires an indirect catalog"))?;
        let Object::Dict(mut catalog) = update.get(root)? else {
            return Err(structure("watermark requires a catalog dictionary"));
        };
        catalog.insert("Version", name("1.4"));
        update.set(root, Object::Dict(catalog));
    }
    let pages = doc.pages()?;
    for &index in indices {
        let page = pages
            .get(index)
            .ok_or_else(|| structure("watermark page is out of range"))?;
        let reference = page
            .obj_ref
            .ok_or_else(|| structure("watermark requires an indirect page"))?;
        let mut dict = page_dict(update, reference)?;
        let mut resources = match dict.get(b"Resources") {
            None => page.resources.clone(),
            Some(value) => match update.resolve(value)? {
                Object::Dict(resources) => resources,
                Object::Null => page.resources.clone(),
                _ => return Err(structure("page resources must be a dictionary")),
            },
        };
        let form_name = register(update, &mut resources, "XObject", "AtelierWM", form.clone())?;
        let state_name = register(
            update,
            &mut resources,
            "ExtGState",
            "AtelierWM",
            state.clone(),
        )?;
        dict.insert("Resources", Object::Dict(resources));
        let crop = page.crop_box;
        let (visible_width, visible_height) = if page.rotate % 180 == 90 {
            (crop.height(), crop.width())
        } else {
            (crop.width(), crop.height())
        };
        let [x, y, w, h] = placement.bounds;
        let horizontal = placement.repeat_horizontal.clamp(1, 32);
        let vertical = placement.repeat_vertical.clamp(1, 32);
        let step_x = placement.horizontal_step.max(0.0) / visible_width;
        let step_y = placement.vertical_step.max(0.0) / visible_height;
        let mut draw = String::from("/Artifact BMC\n");
        for row in 0..vertical {
            for column in 0..horizontal {
                let repeated = WatermarkPlacement {
                    bounds: [
                        x + column as f64 * (w + step_x),
                        y + row as f64 * (h + step_y),
                        w,
                        h,
                    ],
                    ..*placement
                };
                let [a, b, c, d, e, f] = transform(page, width, height, &repeated)?;
                draw.push_str(&format!(
                    "q {:.8} {:.8} {:.8} {:.8} re W n /{state_name} gs {a:.10} {b:.10} {c:.10} {d:.10} {e:.8} {f:.8} cm /{form_name} Do Q\n",
                    crop.x0,
                    crop.y0,
                    crop.width(),
                    crop.height(),
                ));
            }
        }
        draw.push_str("EMC\n");

        let existing = dict.get(b"Contents").cloned().unwrap_or_default();
        let middle = match update.resolve(&existing)? {
            Object::Null => Vec::new(),
            Object::Array(parts) => parts,
            Object::Stream(_) if existing.as_reference().is_some() => vec![existing],
            Object::Stream(s) => vec![Object::Reference(update.add(Object::Stream(s)))],
            _ => return Err(structure("page content must be a stream or array")),
        };
        let (before, after) = if placement.foreground {
            ("q\n".to_string(), format!("\nQ\n{draw}"))
        } else {
            (format!("{draw}q\n"), "\nQ\n".to_string())
        };
        let mut contents = vec![stream(update, Dict::new(), before.into_bytes())];
        contents.extend(middle);
        contents.push(stream(update, Dict::new(), after.into_bytes()));
        dict.insert("Contents", Object::Array(contents));
        update.set(reference, Object::Dict(dict));
    }
    Ok(())
}

fn page_dict(update: &Update<'_>, reference: ObjRef) -> Result<Dict> {
    match update.get(reference)? {
        Object::Dict(dict) => Ok(dict),
        _ => Err(structure("watermark requires a page dictionary")),
    }
}

fn transform(
    page: &Page,
    width: f64,
    height: f64,
    placement: &WatermarkPlacement,
) -> Result<[f64; 6]> {
    let crop = page.crop_box;
    let (u, v) = match page.rotate {
        90 => ([0.0, 1.0], [-1.0, 0.0]),
        180 => ([-1.0, 0.0], [0.0, -1.0]),
        270 => ([0.0, -1.0], [1.0, 0.0]),
        _ => ([1.0, 0.0], [0.0, 1.0]),
    };
    let (visible_width, visible_height) = if page.rotate % 180 == 90 {
        (crop.height(), crop.width())
    } else {
        (crop.width(), crop.height())
    };
    let [x, y, w, h] = placement.bounds;
    let (sin, cos) = (-placement.rotation.rem_euclid(360.0))
        .to_radians()
        .sin_cos();
    // The requested bounds describe the visible watermark rectangle, not a
    // max-size box that the generated tile must fit inside. Scale the tile's
    // two axes independently so adding metadata or repeats cannot shrink the
    // background and border unexpectedly.
    let scale_x = w * visible_width / width;
    let scale_y = h * visible_height / height;
    let [a, b] = std::array::from_fn(|i| scale_x * (cos * u[i] + sin * v[i]));
    let [c, d] = std::array::from_fn(|i| scale_y * (-sin * u[i] + cos * v[i]));
    let x = (x + w / 2.0 - 0.5) * visible_width;
    let y = (0.5 - y - h / 2.0) * visible_height;
    let e = crop.x0 + crop.width() / 2.0 + x * u[0] + y * v[0] - (a * width + c * height) / 2.0;
    let f = crop.y0 + crop.height() / 2.0 + x * u[1] + y * v[1] - (b * width + d * height) / 2.0;
    let matrix = [a, b, c, d, e, f];
    if scale_x <= 0.0 || scale_y <= 0.0 || !matrix.iter().all(|n| n.is_finite()) {
        return Err(structure("watermark does not fit the visible page"));
    }
    Ok(matrix)
}
