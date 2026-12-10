//! Page organizing: the order of the pages, and pages copied in from
//! other files. The page tree is rewritten as one flat list when the order
//! changes; pages copied in bring every object they use, renumbered.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use atelier_syntax::{Dict, Document, Name, ObjRef, Object, Page, Result, Stream, Update};

/// Applies positioned single-page drawings to matching displayed pages, then appends a manifest.
pub fn apply_review(
    doc: &Arc<Document>,
    drawings: &[(usize, Document)],
    manifest: Option<Arc<Document>>,
) -> Result<Arc<Document>> {
    doc.signature_write_policy().check(true)?;
    if let Some(manifest) = &manifest {
        if manifest.is_encrypted() {
            return Err(atelier_syntax::Error::Password);
        }
        manifest.signature_write_policy().check(true)?;
    }
    let mut update = doc.update();
    for (index, drawing) in drawings {
        let page = doc.pages()?.get(*index).ok_or_else(|| {
            atelier_syntax::Error::Structure("review page is out of range".into())
        })?;
        overlay(&mut update, page, drawing)?;
    }
    let edited = if update.is_empty() {
        doc.clone()
    } else {
        Arc::new(doc.reopen(update.to_bytes()?)?)
    };
    if let Some(manifest) = manifest {
        let mut session = crate::Session::new(edited);
        session.insert_file(manifest, usize::MAX)?;
        Ok(session.build()?.doc)
    } else {
        Ok(edited)
    }
}

fn overlay(update: &mut Update<'_>, page: &Page, drawing: &Document) -> Result<()> {
    let error = |message: &str| atelier_syntax::Error::Structure(message.into());
    let [source] = drawing.pages()? else {
        return Err(error("review drawing must have one page"));
    };
    let bounds = page.crop_box;
    let (w, h) = if page.rotate % 180 == 90 {
        (bounds.height(), bounds.width())
    } else {
        (bounds.width(), bounds.height())
    };
    if (w - source.crop_box.width()).abs() > 0.01 || (h - source.crop_box.height()).abs() > 0.01 {
        return Err(error("review drawing size differs from the displayed page"));
    }
    let reference = page
        .obj_ref
        .ok_or_else(|| error("review requires an indirect page"))?;
    let Object::Dict(mut dict) = update.get(reference)? else {
        return Err(error("invalid page dictionary"));
    };
    let mut resources = match update.resolve(dict.get(b"Resources").unwrap_or(&Object::Null))? {
        Object::Dict(resources) => resources,
        _ => page.resources.clone(),
    };
    let mut xobjects = match update.resolve(resources.get(b"XObject").unwrap_or(&Object::Null))? {
        Object::Dict(xobjects) => xobjects,
        _ => Dict::new(),
    };
    let mut copier = Copier::new(drawing, &[0]);
    let imported = copier.convert_dict(update, &source.resources, 0);
    copier.drain(update)?;

    let mut form = Dict::new();
    form.insert("Type", Object::Name(Name::from("XObject")));
    form.insert("Subtype", Object::Name(Name::from("Form")));
    form.insert(
        "BBox",
        Object::Array([0.0, 0.0, w, h].map(Object::Real).to_vec()),
    );
    form.insert("Resources", Object::Dict(imported));
    let form = update.add(Object::Stream(Stream {
        dict: form,
        data: source.contents(drawing)?.into(),
    }));
    let name = (0..)
        .map(|n| format!("AtelierReview{n}"))
        .find(|n| !xobjects.contains_key(n.as_bytes()))
        .unwrap();
    xobjects.insert(name.as_str(), Object::Reference(form));
    resources.insert("XObject", Object::Dict(xobjects));
    dict.insert("Resources", Object::Dict(resources));

    let transform = match page.rotate {
        90 => [0.0, 1.0, -1.0, 0.0, bounds.x1, bounds.y0],
        180 => [-1.0, 0.0, 0.0, -1.0, bounds.x1, bounds.y1],
        270 => [0.0, -1.0, 1.0, 0.0, bounds.x0, bounds.y1],
        _ => [1.0, 0.0, 0.0, 1.0, bounds.x0, bounds.y0],
    };
    let number = |n: f64| format!("{n:.8}");
    let operands = transform.map(number).join(" ");
    let begin = update.add(Object::Stream(Stream {
        dict: Dict::new(),
        data: (&b"q\n"[..]).into(),
    }));
    let end = update.add(Object::Stream(Stream {
        dict: Dict::new(),
        data: format!("\nQ\nq {operands} cm /{name} Do Q\n")
            .into_bytes()
            .into(),
    }));
    let original = dict.get(b"Contents").cloned().unwrap_or_default();
    let mut contents = vec![Object::Reference(begin)];
    match update.resolve(&original)? {
        Object::Null => {}
        Object::Array(items) => contents.extend(items),
        Object::Stream(_) if original.as_reference().is_some() => contents.push(original),
        Object::Stream(stream) => {
            contents.push(Object::Reference(update.add(Object::Stream(stream))))
        }
        _ => return Err(error("invalid original page contents")),
    }
    contents.push(Object::Reference(end));
    dict.insert("Contents", Object::Array(contents));
    update.set(reference, Object::Dict(dict));
    Ok(())
}

/// Where a page of the edited document comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PageSlot {
    /// Page `n` of the document as opened.
    Own(usize),
    /// Page `page` of the `file`th file added.
    Added { file: usize, page: usize },
}

/// How deep direct objects may nest when copied.
const MAX_DEPTH: usize = 64;

/// Copies objects from another document into an update, giving each a
/// new number. References to pages that are not being copied become null,
/// so a link to another page does not drag that page in.
pub(crate) struct Copier<'a> {
    src: &'a Document,
    map: HashMap<ObjRef, ObjRef>,
    /// Pages of the source that are not copied.
    left_out: HashSet<ObjRef>,
    queue: VecDeque<(ObjRef, ObjRef)>,
}

impl<'a> Copier<'a> {
    pub fn new(src: &'a Document, copied: &[usize]) -> Self {
        let pages = src.pages().unwrap_or_default();
        let keep: HashSet<usize> = copied.iter().copied().collect();
        let left_out = pages
            .iter()
            .enumerate()
            .filter(|(i, _)| !keep.contains(i))
            .filter_map(|(_, p)| p.obj_ref)
            .collect();
        Self {
            src,
            map: HashMap::new(),
            left_out,
            queue: VecDeque::new(),
        }
    }

    /// The new number for a source object, reserving one the first time.
    fn target(&mut self, update: &mut Update, r: ObjRef) -> ObjRef {
        if let Some(&t) = self.map.get(&r) {
            return t;
        }
        let t = update.add(Object::Null);
        self.map.insert(r, t);
        self.queue.push_back((r, t));
        t
    }

    /// An object with its references pointing at the copies.
    fn convert(&mut self, update: &mut Update, obj: &Object, depth: usize) -> Object {
        if depth > MAX_DEPTH {
            return Object::Null;
        }
        match obj {
            Object::Reference(r) if self.left_out.contains(r) => Object::Null,
            Object::Reference(r) => Object::Reference(self.target(update, *r)),
            Object::Array(items) => Object::Array(
                items
                    .iter()
                    .map(|o| self.convert(update, o, depth + 1))
                    .collect(),
            ),
            Object::Dict(d) => Object::Dict(self.convert_dict(update, d, depth)),
            Object::Stream(s) => Object::Stream(Stream {
                dict: self.convert_dict(update, &s.dict, depth),
                data: s.data.clone(),
            }),
            other => other.clone(),
        }
    }

    fn convert_dict(&mut self, update: &mut Update, d: &Dict, depth: usize) -> Dict {
        let mut out = Dict::new();
        for (k, v) in d.iter() {
            out.insert(k.clone(), self.convert(update, v, depth + 1));
        }
        out
    }

    /// Copies everything reserved so far, and what that uses in turn.
    fn drain(&mut self, update: &mut Update) -> Result<()> {
        while let Some((src, target)) = self.queue.pop_front() {
            let obj = match self.src.get(src) {
                Ok(o) => o,
                Err(_) => Object::Null,
            };
            let copied = self.convert(update, &obj, 0);
            update.set(target, copied);
        }
        Ok(())
    }

    /// Copies the resources of a generated tile without importing its page.
    pub fn resources(&mut self, update: &mut Update, page: &Page) -> Result<Dict> {
        let resources = self.convert_dict(update, &page.resources, 0);
        self.drain(update)?;
        Ok(resources)
    }

    /// Copies a page as a child of `parent`, with the attributes it
    /// inherits written onto it. Returns the new page's reference.
    pub fn page(&mut self, update: &mut Update, page: &Page, parent: ObjRef) -> Result<ObjRef> {
        // Reserve the page first, so its annotations' /P point at the copy.
        let target = match page.obj_ref {
            Some(r) => self.target(update, r),
            None => update.add(Object::Null),
        };
        // The queued copy of the page itself is replaced below.
        self.queue.retain(|(_, t)| *t != target);
        let mut source = page.dict.clone();
        for key in [
            b"Parent".as_slice(),
            b"MediaBox",
            b"CropBox",
            b"Rotate",
            b"Resources",
        ] {
            source.remove(key);
        }
        let mut dict = self.convert_dict(update, &source, 0);
        dict.insert("Parent", Object::Reference(parent));
        // Imported pages must not pick up a crop or rotation from the target page tree.
        dict.insert("MediaBox", rect_object(&page.media_box));
        dict.insert(
            "CropBox",
            rect_object(&page.declared_crop_box.unwrap_or(page.media_box)),
        );
        dict.insert("Rotate", Object::Integer(page.raw_rotate));
        let resources = self.convert_dict(update, &page.resources, 0);
        dict.insert("Resources", Object::Dict(resources));
        update.set(target, Object::Dict(dict));
        self.drain(update)?;
        Ok(target)
    }
}

/// Writes what a page inherits from the page tree onto the page itself,
/// so it keeps its look when it moves to a new parent.
pub(crate) fn inherit(dict: &mut Dict, page: &Page) {
    if dict.get(b"MediaBox").is_none() {
        dict.insert("MediaBox", rect_object(&page.media_box));
    }
    if dict.get(b"CropBox").is_none()
        && let Some(crop) = &page.declared_crop_box
    {
        dict.insert("CropBox", rect_object(crop));
    }
    if dict.get(b"Rotate").is_none() && page.raw_rotate != 0 {
        dict.insert("Rotate", Object::Integer(page.raw_rotate));
    }
}

fn rect_object(r: &atelier_syntax::Rect) -> Object {
    Object::Array([r.x0, r.y0, r.x1, r.y1].map(Object::Real).to_vec())
}

/// The catalog's page tree root.
pub(crate) fn pages_root(update: &Update) -> Result<ObjRef> {
    let catalog = update.document().catalog()?;
    match catalog.get(b"Pages") {
        Some(Object::Reference(r)) => Ok(*r),
        _ => Err(atelier_syntax::Error::Structure(
            "the page tree is not an object of its own".into(),
        )),
    }
}

/// Makes `kids` the whole page tree, in order.
pub(crate) fn set_kids(update: &mut Update, root: ObjRef, kids: &[ObjRef]) -> Result<()> {
    let mut dict = match update.get(root)? {
        Object::Dict(d) => d,
        _ => Dict::new(),
    };
    dict.insert("Type", Object::Name(Name::new("Pages")));
    dict.insert(
        "Kids",
        Object::Array(kids.iter().map(|r| Object::Reference(*r)).collect()),
    );
    dict.insert("Count", Object::Integer(kids.len() as i64));
    update.set(root, Object::Dict(dict));
    Ok(())
}
