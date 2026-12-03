use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::RangeInclusive;

use atelier_syntax::{Dict, Document, Error, Name, ObjRef, Object, PdfString, Result, Update};

use crate::{PageSlot, Session};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageNumberStyle {
    #[default]
    Decimal,
    RomanLower,
    RomanUpper,
    PrefixOnly,
}

impl PageNumberStyle {
    fn format(self, number: usize) -> String {
        match self {
            Self::Decimal => number.to_string(),
            Self::RomanLower => roman(number).to_ascii_lowercase(),
            Self::RomanUpper => roman(number),
            Self::PrefixOnly => String::new(),
        }
    }
}

fn roman(mut number: usize) -> String {
    if number > 3999 {
        return number.to_string();
    }
    let mut out = String::new();
    for (value, digits) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while number >= value {
            number -= value;
            out.push_str(digits);
        }
    }
    out
}

fn alphabetic(number: usize, first: char) -> String {
    let number = number.saturating_sub(1);
    let letter = char::from_u32(first as u32 + (number % 26) as u32).unwrap();
    std::iter::repeat_n(letter, (number / 26 + 1).min(256)).collect()
}

/// Expanded display labels, when the file has a PDF page-label number tree.
pub fn page_labels(doc: &Document) -> Option<Vec<String>> {
    fn visit(
        doc: &Document,
        node: &Object,
        depth: usize,
        seen: &mut HashSet<ObjRef>,
        rules: &mut BTreeMap<usize, Dict>,
    ) -> Option<()> {
        if depth > 32 || seen.len() >= 100_000 {
            return None;
        }
        if let Some(r) = node.as_reference()
            && !seen.insert(r)
        {
            return None;
        }
        let Object::Dict(node) = doc.resolve(node).ok()? else {
            return None;
        };
        if let Object::Array(nums) = doc.get_key(&node, b"Nums").ok()? {
            for pair in nums.chunks_exact(2) {
                let index = usize::try_from(pair[0].as_i64()?).ok()?;
                let Object::Dict(value) = doc.resolve(&pair[1]).ok()? else {
                    return None;
                };
                rules.insert(index, value);
            }
        }
        if let Object::Array(kids) = doc.get_key(&node, b"Kids").ok()? {
            for kid in kids {
                visit(doc, &kid, depth + 1, seen, rules)?;
            }
        }
        Some(())
    }
    let catalog = doc.catalog().ok()?;
    let tree = catalog.get(b"PageLabels")?;
    let mut rules = BTreeMap::new();
    visit(doc, tree, 0, &mut HashSet::new(), &mut rules)?;
    let pages = doc.pages().ok()?;
    Some(
        (0..pages.len())
            .map(|index| {
                let Some((&start, rule)) = rules.range(..=index).next_back() else {
                    return (index + 1).to_string();
                };
                let prefix = match doc.get_key(rule, b"P") {
                    Ok(Object::String(s)) => s.to_text(),
                    _ => String::new(),
                };
                let first = doc
                    .get_key(rule, b"St")
                    .ok()
                    .and_then(|o| o.as_i64())
                    .and_then(|i| usize::try_from(i).ok())
                    .unwrap_or(1)
                    .max(1);
                let number = first.saturating_add(index - start);
                let suffix = match doc
                    .get_key(rule, b"S")
                    .ok()
                    .as_ref()
                    .and_then(Object::as_name)
                    .map(Name::as_bytes)
                {
                    Some(b"D") => number.to_string(),
                    Some(b"R") => roman(number),
                    Some(b"r") => roman(number).to_ascii_lowercase(),
                    Some(b"A") => alphabetic(number, 'A'),
                    Some(b"a") => alphabetic(number, 'a'),
                    _ => String::new(),
                };
                format!("{prefix}{suffix}")
            })
            .collect(),
    )
}

fn write_labels(catalog: &mut Dict, labels: impl IntoIterator<Item = String>) {
    let mut nums = Vec::new();
    for (index, label) in labels.into_iter().enumerate() {
        let mut rule = Dict::new();
        rule.insert("P", Object::String(PdfString::from_text(&label)));
        nums.extend([Object::Integer(index as i64), Object::Dict(rule)]);
    }
    let mut tree = Dict::new();
    tree.insert("Nums", Object::Array(nums));
    catalog.insert("PageLabels", Object::Dict(tree));
}

#[derive(Clone, Default)]
pub(crate) struct Navigation {
    labels: BTreeMap<PageSlot, String>,
    titles: BTreeMap<ObjRef, String>,
    additions: Vec<(PageSlot, String)>,
}

impl Navigation {
    pub fn changed(&self) -> bool {
        !(self.labels.is_empty() && self.titles.is_empty() && self.additions.is_empty())
    }
}

impl Session {
    pub fn set_page_labels(
        &mut self,
        range: RangeInclusive<usize>,
        prefix: &str,
        style: PageNumberStyle,
        first: usize,
    ) {
        let mut changes = Vec::new();
        for (ordinal, index) in range
            .take_while(|&page| page < self.order.len())
            .enumerate()
        {
            let label = format!(
                "{prefix}{}",
                style.format(first.max(1).saturating_add(ordinal))
            );
            let old = self
                .navigation
                .labels
                .insert(self.order[index], label.clone())
                .unwrap_or_default();
            changes.push((index, old, label));
        }
        if let Some((page, _, label)) = changes.first() {
            self.touch(
                "Page labels".into(),
                String::new(),
                format!("{} pages starting at {label}", changes.len()),
                Some(*page),
            );
        }
    }

    pub fn add_bookmark(&mut self, page: usize, title: &str) {
        if let Some(&slot) = self.order.get(page) {
            self.navigation.additions.push((slot, title.to_owned()));
            self.touch(
                "Add bookmark".into(),
                String::new(),
                title.into(),
                Some(page),
            );
        }
    }

    pub fn rename_bookmark(&mut self, object: ObjRef, title: &str) -> bool {
        if let Some((_, item)) = atelier_view::bookmark_objects(&self.base)
            .into_iter()
            .find(|(r, _)| *r == object)
        {
            let old = self
                .navigation
                .titles
                .insert(object, title.to_owned())
                .unwrap_or(item.title);
            self.touch("Bookmark title".into(), old, title.into(), item.page);
            true
        } else {
            false
        }
    }

    pub fn rename_bookmark_at(&mut self, index: usize, title: &str) -> bool {
        let existing = atelier_view::bookmark_objects(&self.base);
        if let Some(&(object, _)) = existing.get(index) {
            return self.rename_bookmark(object, title);
        }
        let Some((slot, saved)) = self
            .navigation
            .additions
            .iter_mut()
            .filter(|(slot, _)| self.order.contains(slot))
            .nth(index - existing.len())
        else {
            return false;
        };
        let page = self.order.iter().position(|s| s == slot);
        let old = std::mem::replace(saved, title.to_owned());
        self.touch("Bookmark title".into(), old, title.into(), page);
        true
    }

    pub(crate) fn write_navigation(
        &self,
        update: &mut Update<'_>,
        refs: &HashMap<PageSlot, ObjRef>,
        reordered: bool,
    ) -> Result<()> {
        let change_labels = !self.navigation.labels.is_empty()
            || reordered
                && (self.base.catalog()?.contains_key(b"PageLabels")
                    || self
                        .files
                        .iter()
                        .any(|file| file.catalog().is_ok_and(|c| c.contains_key(b"PageLabels"))));
        if !self.navigation.changed() && !change_labels {
            return Ok(());
        }
        let catalog_ref = self
            .base
            .trailer()
            .get(b"Root")
            .and_then(Object::as_reference)
            .ok_or_else(|| Error::Structure("The PDF catalog has no object reference".into()))?;
        let Object::Dict(mut catalog) = update.get(catalog_ref)? else {
            return Err(Error::Structure("Invalid PDF catalog".into()));
        };
        if change_labels {
            let own = page_labels(&self.base);
            let inserted: Vec<_> = self.files.iter().map(|doc| page_labels(doc)).collect();
            write_labels(
                &mut catalog,
                self.order.iter().enumerate().map(|(index, slot)| {
                    self.navigation
                        .labels
                        .get(slot)
                        .cloned()
                        .or_else(|| match *slot {
                            PageSlot::Own(page) => own.as_ref()?.get(page).cloned(),
                            PageSlot::Added { file, page } => {
                                inserted.get(file)?.as_ref()?.get(page).cloned()
                            }
                        })
                        .unwrap_or_else(|| (index + 1).to_string())
                }),
            );
        }
        for (reference, title) in &self.navigation.titles {
            if let Object::Dict(mut item) = update.get(*reference)? {
                item.insert("Title", Object::String(PdfString::from_text(title)));
                update.set(*reference, Object::Dict(item));
            }
        }
        for (slot, title) in &self.navigation.additions {
            if let Some(&page) = refs.get(slot) {
                append_bookmark(update, &mut catalog, page, title)?;
            }
        }
        update.set(catalog_ref, Object::Dict(catalog));
        Ok(())
    }
}

fn title_and_target(title: &str, page: ObjRef, top: Option<f64>) -> Dict {
    let mut item = Dict::new();
    item.insert("Title", Object::String(PdfString::from_text(title)));
    let mut dest = vec![Object::Reference(page)];
    if let Some(top) = top {
        dest.extend([
            Object::Name(Name::from("XYZ")),
            Object::Null,
            Object::Real(top),
            Object::Null,
        ]);
    } else {
        dest.push(Object::Name(Name::from("Fit")));
    }
    item.insert("Dest", Object::Array(dest));
    item
}

fn append_bookmark(
    update: &mut Update<'_>,
    catalog: &mut Dict,
    page: ObjRef,
    title: &str,
) -> Result<()> {
    let root = match catalog.get(b"Outlines") {
        Some(object) if !object.is_null() => {
            let Object::Dict(dict) = update.resolve(object)? else {
                return Err(Error::Structure("Invalid bookmark tree".into()));
            };
            match object.as_reference() {
                Some(root) => root,
                None => update.add(Object::Dict(dict)),
            }
        }
        _ => {
            let mut dict = Dict::new();
            dict.insert("Type", Object::Name(Name::from("Outlines")));
            update.add(Object::Dict(dict))
        }
    };
    let Object::Dict(mut outline) = update.get(root)? else {
        return Err(Error::Structure("Invalid bookmark root".into()));
    };
    let mut item = title_and_target(title, page, None);
    item.insert("Parent", Object::Reference(root));
    let last = outline.get(b"Last").and_then(Object::as_reference);
    if let Some(last) = last {
        item.insert("Prev", Object::Reference(last));
    }
    let new = update.add(Object::Dict(item));
    if let Some(last) = last {
        let Object::Dict(mut previous) = update.get(last)? else {
            return Err(Error::Structure("Invalid last bookmark".into()));
        };
        previous.insert("Next", Object::Reference(new));
        update.set(last, Object::Dict(previous));
    } else if outline.get(b"First").is_none() {
        outline.insert("First", Object::Reference(new));
    } else {
        return Err(Error::Structure(
            "The bookmark tree has no usable last item".into(),
        ));
    }
    outline.insert("Last", Object::Reference(new));
    let count = outline
        .get(b"Count")
        .and_then(Object::as_i64)
        .unwrap_or_default()
        .saturating_add(1);
    outline.insert("Count", Object::Integer(count));
    update.set(root, Object::Dict(outline));
    catalog.insert("Outlines", Object::Reference(root));
    Ok(())
}

/// Preserve local destinations that still exist in the extracted PDF.
pub(crate) fn export_navigation(
    doc: &Document,
    update: &mut Update<'_>,
    catalog: &mut Dict,
    kept: &[(usize, ObjRef)],
) -> Result<()> {
    if let Some(labels) = page_labels(doc) {
        write_labels(
            catalog,
            kept.iter().filter_map(|&(old, _)| labels.get(old).cloned()),
        );
    } else {
        catalog.remove(b"PageLabels");
    }
    catalog.remove(b"Outlines");
    let retained: HashMap<_, _> = kept.iter().copied().collect();
    let mut nodes = Vec::<(Dict, Vec<usize>)>::new();
    let mut stack = Vec::<Option<usize>>::new();
    let mut roots = Vec::new();
    for item in atelier_view::bookmarks(doc) {
        stack.truncate(item.depth);
        let current = item
            .page
            .and_then(|index| retained.get(&index))
            .copied()
            .map(|page| {
                let index = nodes.len();
                nodes.push((title_and_target(&item.title, page, item.top), Vec::new()));
                if let Some(parent) = stack.iter().rev().flatten().next() {
                    nodes[*parent].1.push(index);
                } else {
                    roots.push(index);
                }
                index
            });
        stack.push(current);
    }
    if nodes.is_empty() {
        return Ok(());
    }
    let root = update.add(Object::Null);
    let references: Vec<_> = nodes.iter().map(|_| update.add(Object::Null)).collect();
    fn siblings(
        nodes: &[(Dict, Vec<usize>)],
        references: &[ObjRef],
        update: &mut Update<'_>,
        parent: ObjRef,
        group: &[usize],
    ) -> i64 {
        let mut total = 0;
        for (position, &index) in group.iter().enumerate() {
            let mut item = nodes[index].0.clone();
            item.insert("Parent", Object::Reference(parent));
            if let Some(&previous) = position.checked_sub(1).and_then(|p| group.get(p)) {
                item.insert("Prev", Object::Reference(references[previous]));
            }
            if let Some(&next) = group.get(position + 1) {
                item.insert("Next", Object::Reference(references[next]));
            }
            let children = &nodes[index].1;
            let mut count = 0;
            if let (Some(&first), Some(&last)) = (children.first(), children.last()) {
                item.insert("First", Object::Reference(references[first]));
                item.insert("Last", Object::Reference(references[last]));
                count = siblings(nodes, references, update, references[index], children);
                item.insert("Count", Object::Integer(count));
            }
            update.set(references[index], Object::Dict(item));
            total += 1 + count;
        }
        total
    }
    let count = siblings(&nodes, &references, update, root, &roots);
    let mut tree = Dict::new();
    tree.insert("Type", Object::Name(Name::from("Outlines")));
    tree.insert("First", Object::Reference(references[roots[0]]));
    tree.insert(
        "Last",
        Object::Reference(references[*roots.last().unwrap()]),
    );
    tree.insert("Count", Object::Integer(count));
    update.set(root, Object::Dict(tree));
    catalog.insert("Outlines", Object::Reference(root));
    Ok(())
}
