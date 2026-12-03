//! Mirrors the document information fields that have Dublin Core equivalents.

use atelier_syntax::{Error, Name, Object, Result, Stream, Update};
use roxmltree::Document as Xml;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const EMPTY: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;

pub(crate) fn sync(update: &mut Update<'_>, info: &atelier_syntax::Dict) -> Result<()> {
    let doc = update.document();
    let before = doc.info().unwrap_or_default();
    let mut changes = Vec::new();
    for (key, property, list) in [
        (&b"Title"[..], "title", "Alt"),
        (b"Author", "creator", "Seq"),
        (b"Subject", "description", "Alt"),
    ] {
        let value = doc.get_key(info, key)?;
        if value != doc.get_key(&before, key)? {
            changes.push((property, list, value.as_string().map(|s| s.to_text())));
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    let root = doc
        .trailer()
        .get(b"Root")
        .and_then(Object::as_reference)
        .ok_or_else(|| invalid("catalog has no object reference"))?;
    let Object::Dict(mut catalog) = update.get(root)? else {
        return Err(invalid("catalog is not a dictionary"));
    };
    let source = catalog.get(b"Metadata").cloned().unwrap_or_default();
    let (mut dict, bytes) = match update.resolve(&source)? {
        Object::Stream(stream) => {
            let decoded = doc.decode_stream(&stream)?;
            (stream.dict, decoded.data)
        }
        Object::Null if changes.iter().all(|(_, _, value)| value.is_none()) => return Ok(()),
        Object::Null => (Default::default(), EMPTY.as_bytes().to_vec()),
        _ => return Err(invalid("catalog Metadata is not a stream")),
    };
    let (packet, utf16) = decode_packet(bytes)?;
    let data = rewrite(&packet, &changes)?;
    let data = if let Some(little_endian) = utf16 {
        let mut bytes = if little_endian {
            vec![255, 254]
        } else {
            vec![254, 255]
        };
        for unit in data.encode_utf16() {
            bytes.extend(if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        bytes
    } else {
        data.into_bytes()
    };
    dict.remove(b"Filter");
    dict.remove(b"DecodeParms");
    dict.insert("Type", Object::Name(Name::from("Metadata")));
    dict.insert("Subtype", Object::Name(Name::from("XML")));
    let stream = Object::Stream(Stream {
        dict,
        data: data.into(),
    });
    if let Some(reference) = source.as_reference() {
        update.set(reference, stream);
    } else {
        let reference = update.add(stream);
        catalog.insert("Metadata", Object::Reference(reference));
        update.set(root, Object::Dict(catalog));
    }
    Ok(())
}

fn decode_packet(bytes: Vec<u8>) -> Result<(String, Option<bool>)> {
    let little_endian = if bytes.starts_with(&[255, 254]) {
        true
    } else if bytes.starts_with(&[254, 255]) {
        false
    } else {
        return String::from_utf8(bytes)
            .map(|text| (text, None))
            .map_err(|_| invalid("packet is neither UTF-8 nor BOM-marked UTF-16"));
    };
    let chunks = bytes[2..].chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return Err(invalid("truncated UTF-16 packet"));
    }
    let units: Vec<_> = chunks
        .map(|c| {
            if little_endian {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16(&units)
        .map(|text| (text, Some(little_endian)))
        .map_err(|_| invalid("invalid UTF-16 packet"))
}

fn invalid(detail: &str) -> Error {
    Error::Structure(format!("Cannot update XMP metadata: {detail}"))
}

fn rewrite(packet: &str, changes: &[(&str, &str, Option<String>)]) -> Result<String> {
    let xml = Xml::parse(packet).map_err(|e| invalid(&e.to_string()))?;
    let rdf = xml
        .descendants()
        .find(|n| n.has_tag_name((RDF, "RDF")))
        .ok_or_else(|| invalid("packet has no RDF element"))?;
    let mut edits = Vec::new();
    let mut additions = String::new();
    for (property, list, value) in changes {
        let value = value.as_deref().map(escape).transpose()?;
        let mut written = false;
        for description in rdf
            .children()
            .filter(|n| n.is_element() && n.attribute((RDF, "about")).is_none_or(str::is_empty))
        {
            for attribute in description
                .attributes()
                .filter(|a| a.namespace() == Some(DC) && a.name() == *property)
            {
                edits.push((attribute.range(), String::new()));
            }
            for element in description
                .children()
                .filter(|n| n.has_tag_name((DC, *property)))
            {
                if *list == "Alt"
                    && let Some(alt) = element.children().find(|n| n.has_tag_name((RDF, "Alt")))
                {
                    let items: Vec<_> = alt
                        .children()
                        .filter(|n| n.has_tag_name((RDF, "li")))
                        .collect();
                    if value.is_none()
                        && items
                            .iter()
                            .all(|item| item.attribute((XML, "lang")) == Some("x-default"))
                    {
                        edits.push((element.range(), String::new()));
                        continue;
                    }
                    for item in &items {
                        if item.attribute((XML, "lang")) == Some("x-default") {
                            let replacement = if !written {
                                value
                                    .as_deref()
                                    .map(|text| lang_item(text, true))
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            };
                            written |= value.is_some();
                            edits.push((item.range(), replacement));
                        }
                    }
                    if !written && let Some(text) = &value {
                        let range = alt.range();
                        let contents = &packet[range.clone()];
                        if let Some(end) = contents.rfind("</") {
                            let at = range.start + end;
                            edits.push((at..at, lang_item(text, true)));
                            written = true;
                        } else {
                            edits.push((element.range(), String::new()));
                        }
                    }
                    continue;
                }
                edits.push((element.range(), String::new()));
            }
        }
        if !written && let Some(text) = value {
            let item = lang_item(&text, *list == "Alt");
            additions.push_str(&format!(
                "<dc:{property}><rdf:{list}>{item}</rdf:{list}></dc:{property}>"
            ));
        }
    }
    if !additions.is_empty() {
        let description = format!(
            r#"<rdf:Description xmlns:rdf="{RDF}" xmlns:dc="{DC}" rdf:about="">{additions}</rdf:Description>"#
        );
        let range = rdf.range();
        let element = &packet[range.clone()];
        if let Some(end) = element.rfind("</") {
            let at = range.start + end;
            edits.push((at..at, description));
        } else if element.ends_with("/>") {
            let name = element[1..]
                .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .next()
                .unwrap_or_default();
            edits.push((range.end - 2..range.end, format!(">{description}</{name}>")));
        } else {
            return Err(invalid("invalid RDF element"));
        }
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut result = packet.to_owned();
    for (range, replacement) in edits.into_iter().rev() {
        result.replace_range(range, &replacement);
    }
    Ok(result)
}

fn lang_item(text: &str, default_language: bool) -> String {
    let language = if default_language {
        r#" xml:lang="x-default""#
    } else {
        ""
    };
    format!(r#"<rdf:li xmlns:rdf="{RDF}"{language}>{text}</rdf:li>"#)
}

fn escape(text: &str) -> Result<String> {
    let mut escaped = String::new();
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\r' => escaped.push_str("&#13;"),
            '\t' | '\n' => escaped.push(ch),
            ch if ch < ' ' || matches!(ch, '\u{fffe}' | '\u{ffff}') => {
                return Err(invalid("text contains a character XML cannot represent"));
            }
            ch => escaped.push(ch),
        }
    }
    Ok(escaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_common_properties_and_keeps_translations_and_other_schemas() {
        let packet = format!(
            r#"<?xpacket begin=""?><r:RDF xmlns:r="{RDF}" xmlns:d="{DC}" xmlns:t="urn:test"><r:Description r:about="" d:creator="Old" t:id="keep"><d:title><r:Alt><r:li xml:lang="x-default">Old</r:li><r:li xml:lang="fr">Titre</r:li></r:Alt></d:title><d:description><r:Alt><r:li xml:lang="x-default">Remove</r:li></r:Alt></d:description></r:Description></r:RDF><?xpacket end="w"?>"#
        );
        let packet = rewrite(
            &packet,
            &[
                ("title", "Alt", Some("A & <B>".into())),
                ("creator", "Seq", Some("Clara".into())),
                ("description", "Alt", None),
            ],
        )
        .unwrap();
        let xml = Xml::parse(&packet).unwrap();
        let find = |property| xml.descendants().find(|n| n.has_tag_name((DC, property)));
        let title = find("title").unwrap();
        assert!(title.descendants().any(|n| n.text() == Some("A & <B>")));
        assert!(title.descendants().any(|n| n.text() == Some("Titre")));
        assert!(
            find("creator")
                .unwrap()
                .descendants()
                .any(|n| n.text() == Some("Clara"))
        );
        assert!(find("description").is_none());
        assert!(
            xml.descendants()
                .any(|node| node.attribute(("urn:test", "id")) == Some("keep"))
        );
        assert!(packet.ends_with(r#"<?xpacket end="w"?>"#));
    }
}
