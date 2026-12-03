//! Each format from a file made here, read back from the PDF.
//!
//! With `ATELIER_CONVERT_KEEP` set to a folder, the PDFs are left there,
//! each beside the document it was made from (`name.pdf.input`).

use atelier_convert::to_pdf;
use atelier_render::extract_text;
use atelier_syntax::Document;

fn le16(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}

fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// A ZIP of stored parts.
fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in parts {
        let at = out.len() as u32;
        let n = data.len() as u32;
        out.extend(b"PK\x03\x04\x14\0\0\0\0\0\0\0\0\0\0\0\0\0");
        out.extend(le32(n));
        out.extend(le32(n));
        out.extend(le16(name.len() as u16));
        out.extend([0, 0]);
        out.extend(name.bytes());
        out.extend(*data);
        dir.extend(b"PK\x01\x02\x14\0\x14\0\0\0\0\0\0\0\0\0\0\0\0\0");
        dir.extend(le32(n));
        dir.extend(le32(n));
        dir.extend(le16(name.len() as u16));
        dir.extend([0; 12]);
        dir.extend(le32(at));
        dir.extend(name.bytes());
    }
    let (from, len) = (out.len() as u32, dir.len() as u32);
    out.extend(dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(le16(parts.len() as u16));
    out.extend(le16(parts.len() as u16));
    out.extend(le32(len));
    out.extend(le32(from));
    out.extend([0, 0]);
    out
}

/// The text of each page, its spaces made plain.
fn pages(name: &str, data: &[u8]) -> (Vec<String>, Vec<String>) {
    let pdf = to_pdf(data).unwrap_or_else(|e| panic!("{name}: {e}"));
    if let Ok(dir) = std::env::var("ATELIER_CONVERT_KEEP") {
        let dir = std::path::Path::new(&dir);
        std::fs::write(dir.join(name), &pdf.bytes).unwrap();
        // The document too, to start fuzzing from.
        std::fs::write(dir.join(format!("{name}.input")), data).unwrap();
    }
    let doc = Document::open(pdf.bytes).unwrap();
    let pages = doc.pages().unwrap();
    assert_eq!(pages.len(), pdf.pages);
    let text = pages
        .iter()
        .map(|p| {
            let t = extract_text(&doc, p).unwrap().plain_text();
            t.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect();
    (text, pdf.warnings)
}

fn has(page: &str, wanted: &[&str]) {
    for w in wanted {
        assert!(page.contains(w), "no {w:?} in {page:?}");
    }
}

/// A 2 by 2 PNG, red on top and half clear blue below, as stored deflate.
fn png() -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(body);
        out.extend([0; 4]);
    };
    chunk(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0]);
    let raw = [
        0, 255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255, 128, 0, 0, 255, 128,
    ];
    let mut z = vec![0x78, 1, 1, 18, 0, 237, 255];
    z.extend(raw);
    z.extend([0; 4]);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

const W: &str = r#"xmlns:w="w" xmlns:r="r" xmlns:a="a" xmlns:wp="wp" xmlns:pic="pic""#;

fn docx() -> Vec<u8> {
    let rel = |id: &str, kind: &str, target: &str, more: &str| {
        format!(r#"<Relationship Id="{id}" Type="http://x/{kind}" Target="{target}"{more}/>"#)
    };
    let root = format!(
        "<Relationships>{}</Relationships>",
        rel("r1", "officeDocument", "word/document.xml", "")
    );
    let rels = format!(
        "<Relationships>{}{}{}{}{}{}{}</Relationships>",
        rel("r1", "styles", "styles.xml", ""),
        rel("r2", "numbering", "numbering.xml", ""),
        rel("r3", "header", "header1.xml", ""),
        rel("r4", "footer", "footer1.xml", ""),
        rel("r5", "footnotes", "footnotes.xml", ""),
        rel("r6", "image", "media/i.png", ""),
        rel(
            "r7",
            "hyperlink",
            "https://example.com/x",
            r#" TargetMode="External""#
        ),
    );
    let styles = format!(
        r#"<w:styles {W}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Arial"/><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:default="1" w:styleId="N"/>
        <w:style w:type="paragraph" w:styleId="H"><w:basedOn w:val="N"/><w:pPr><w:keepNext/><w:spacing w:before="240"/></w:pPr><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style></w:styles>"#
    );
    let numbering = format!(
        r#"<w:numbering {W}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/><w:pPr><w:ind w:left="1440" w:hanging="720"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let item = |l: u8, t: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{l}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#
        )
    };
    let cell = |props: &str, t: &str| {
        format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>")
    };
    let field = |code: &str, old: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{old}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let body = format!(
        r#"<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="H"/></w:pPr><w:r><w:t>Title here</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">Plain </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r><w:r><w:t xml:space="preserve"> caf&#233; &amp; more</w:t></w:r>
        <w:ins><w:r><w:t xml:space="preserve"> added</w:t></w:r></w:ins><w:del><w:r><w:delText>removed</w:delText></w:r></w:del><w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>
        <w:p><w:hyperlink r:id="r7"><w:r><w:t>link</w:t></w:r></w:hyperlink></w:p>
        {}{}{}{}
        <w:tbl><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4"/><w:insideH w:val="single"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid>
        <w:tr>{}{}</w:tr><w:tr>{}{}</w:tr><w:tr>{}</w:tr></w:tbl>
        <w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData uri="picture"><pic:pic><a:blip r:embed="r6"/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/><w:t>Second page</w:t></w:r></w:p>
        <w:sectPr><w:headerReference w:type="default" r:id="r3"/><w:footerReference w:type="default" r:id="r4"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:left="1440" w:bottom="1440" w:right="1440" w:header="720" w:footer="720"/></w:sectPr></w:body></w:document>"#,
        item(0, "one"),
        item(1, "sub"),
        item(0, "two"),
        item(1, "again"),
        cell(r#"<w:vMerge w:val="restart"/>"#, "tall"),
        cell("", "r1c2"),
        cell("<w:vMerge/>", ""),
        cell("", "r2c2"),
        cell(r#"<w:gridSpan w:val="2"/>"#, "wide"),
    );
    let header = format!("<w:hdr {W}><w:p><w:r><w:t>My header</w:t></w:r></w:p></w:hdr>");
    let footer = format!(
        r#"<w:ftr {W}><w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r>{}<w:r><w:t xml:space="preserve"> of </w:t></w:r>{}</w:p></w:ftr>"#,
        field("PAGE", "77"),
        field("NUMPAGES", "88")
    );
    let notes = format!(
        r#"<w:footnotes {W}><w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> note text</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    zip(&[
        ("_rels/.rels", root.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/document.xml", body.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/header1.xml", header.as_bytes()),
        ("word/footer1.xml", footer.as_bytes()),
        ("word/footnotes.xml", notes.as_bytes()),
        ("word/media/i.png", &png()),
    ])
}

fn odt() -> Vec<u8> {
    let styles = r#"<o:document-styles><o:styles><s:default-style s:family="paragraph"><s:text-properties f:font-size="11pt" s:font-name="Arial"/></s:default-style></o:styles>
      <o:automatic-styles><s:page-layout s:name="pl"><s:page-layout-properties f:page-width="8.5in" f:page-height="11in" f:margin="1in"/></s:page-layout></o:automatic-styles>
      <o:master-styles><s:master-page s:name="Standard" s:page-layout-name="pl"><s:header><t:p>Odt header</t:p></s:header><s:footer><t:p>Page <t:page-number>9</t:page-number> of <t:page-count>9</t:page-count></t:p></s:footer></s:master-page></o:master-styles></o:document-styles>"#;
    let content = r#"<o:document-content><o:automatic-styles>
      <s:style s:name="P1" s:family="paragraph"><s:paragraph-properties f:break-before="page"/></s:style>
      <s:style s:name="T1" s:family="text"><s:text-properties f:font-weight="bold"/></s:style>
      <s:style s:name="C" s:family="table-column"><s:table-column-properties s:column-width="2in"/></s:style>
      <t:list-style s:name="L1"><t:list-level-style-number t:level="1" s:num-format="1" s:num-suffix="."/><t:list-level-style-bullet t:level="2" t:bullet-char="-"/></t:list-style></o:automatic-styles>
      <o:body><o:text><t:h t:outline-level="1">Odt title</t:h><t:p>Some   <t:span t:style-name="T1">bold</t:span> text<t:s t:c="2"/>&amp; a note<t:note t:note-class="footnote"><t:note-citation>1</t:note-citation><t:note-body><t:p>odt note</t:p></t:note-body></t:note>.</t:p>
      <t:list t:style-name="L1"><t:list-item><t:p>first</t:p><t:list><t:list-item><t:p>inner</t:p></t:list-item></t:list></t:list-item><t:list-item><t:p>second</t:p></t:list-item></t:list>
      <tb:table><tb:table-column tb:style-name="C" tb:number-columns-repeated="2"/><tb:table-row><tb:table-cell tb:number-columns-spanned="2"><t:p>span</t:p></tb:table-cell><tb:covered-table-cell/></tb:table-row><tb:table-row><tb:table-cell><t:p>a</t:p></tb:table-cell><tb:table-cell><t:p>b</t:p></tb:table-cell></tb:table-row></tb:table>
      <t:p><d:frame t:anchor-type="as-char" v:width="1in" v:height="1in"><d:image x:href="Pictures/i.png"/></d:frame></t:p>
      <t:p t:style-name="P1">Next page</t:p></o:text></o:body></o:document-content>"#;
    zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("Pictures/i.png", &png()),
    ])
}

fn rtf() -> Vec<u8> {
    let hex: String = png().iter().map(|b| format!("{b:02x}")).collect();
    format!(
        r#"{{\rtf1\ansi\ansicpg1252\deff0{{\fonttbl{{\f0\fswiss\fcharset0 Arial;}}}}{{\colortbl;\red255\green0\blue0;}}
{{\info{{\title Rtf title}}{{\author Nobody}}}}{{\*\generator hidden;}}{{\stylesheet{{\s0 Normal;}}}}
{{\header\pard\plain\f0 Rtf header\par}}{{\footer\pard\plain\f0 Page {{\field{{\*\fldinst PAGE}}{{\fldrslt 77}}}}\par}}
\pard\plain\f0\fs24 Hello {{\b bold}} caf\'e9 \u8364?5 {{\cf1 red}} {{\v secret}}\{{brace\}}{{\super {{\chftn}}{{\footnote\pard\plain\f0 {{\super\chftn}} rtf note}}}}\par
{{\field{{\*\fldinst{{HYPERLINK "https://example.com/"}}}}{{\fldrslt link text}}}}\par
\pard\plain\f0\li720\fi-360{{\listtext\f0 1.\tab}}item one\par
\trowd\trgaph100\cellx3000\cellx6000\pard\intbl\f0 c1\cell c2\cell\row
\trowd\clmgf\cellx3000\clmrg\cellx6000\pard\intbl merged\cell\cell\row
\pard\plain\f0{{\pict\pngblip\picwgoal720\pichgoal720 {hex}}}\par
\page After break\par}}"#
    )
    .into_bytes()
}

/// A compound file with a two-paragraph, one-table document.
fn doc() -> Vec<u8> {
    doc_with(false)
}

/// The same, with a floating picture anchored at the end of its last line
/// when `picture` is set: an anchor, a drawing and a picture store.
fn doc_with(picture: bool) -> Vec<u8> {
    let text = if picture {
        "Doc hello bold caf\u{e9}\rc1\u{7}c2\u{7}\u{7}Last line\u{8}\u{c}Page two\r"
    } else {
        "Doc hello bold caf\u{e9}\rc1\u{7}c2\u{7}\u{7}Last line\u{c}Page two\r"
    };
    let units: Vec<u8> = text.chars().map(|c| c as u8).collect();
    let n = units.len() as u32;
    let mut main = vec![0u8; 8192];
    let put = |m: &mut Vec<u8>, at: usize, b: &[u8]| m[at..at + b.len()].copy_from_slice(b);
    put(&mut main, 0, &le16(0xa5ec));
    put(&mut main, 2, &le16(0xc1));
    put(&mut main, 10, &le16(0x200));
    put(&mut main, 76, &le32(n));
    let base = 1024u32;
    put(&mut main, base as usize, &units);

    // Characters: "bold" is bold, and an anchor is a special character.
    let b = text.find("bold").unwrap() as u32;
    let chp = 2048;
    // Counted in characters, as the file counts them, not UTF-8 bytes.
    let anchor = text.chars().position(|c| c == '\u{8}').map(|x| x as u32);
    let mut fcs = vec![0, b, b + 4];
    if let Some(x) = anchor {
        fcs.extend([x, x + 1]);
    }
    fcs.push(n);
    let crun = fcs.len() - 1;
    for (i, v) in fcs.iter().enumerate() {
        put(&mut main, chp + i * 4, &le32(base + v));
    }
    main[chp + (crun + 1) * 4 + 1] = 100;
    put(&mut main, chp + 200, &[3, 0x35, 0x08, 1]);
    if anchor.is_some() {
        main[chp + (crun + 1) * 4 + 3] = 110;
        put(&mut main, chp + 220, &[3, 0x55, 0x08, 1]);
    }
    main[chp + 511] = crun as u8;

    // Paragraphs, by where each ends.
    let mut ends = vec![0u32];
    for (i, u) in units.iter().enumerate() {
        if matches!(u, 13 | 7 | 12) {
            ends.push(i as u32 + 1);
        }
    }
    let runs = ends.len() - 1;
    let pap = 2560;
    for (i, e) in ends.iter().enumerate() {
        put(&mut main, pap + i * 4, &le32(base + e));
    }
    let cell = [0u8, 0, 0x16, 0x24, 1];
    let mut row = vec![0u8, 0, 0x16, 0x24, 1, 0x17, 0x24, 1];
    row.extend(le16(0xd608));
    let mut def = vec![2u8];
    for x in [0u16, 2000, 4000] {
        def.extend(le16(x));
    }
    def.extend([0; 40]);
    row.extend(le16(def.len() as u16 + 1));
    row.extend(def);
    if row.len() % 2 == 0 {
        row.push(0);
    }
    put(&mut main, pap + 300, &[3]);
    put(&mut main, pap + 301, &cell);
    put(&mut main, pap + 320, &[(row.len() as u8).div_ceil(2)]);
    put(&mut main, pap + 321, &row);
    for (i, off) in [0u8, 150, 150, 160, 0, 0].into_iter().enumerate() {
        main[pap + (runs + 1) * 4 + i * 13] = off;
    }
    main[pap + 511] = runs as u8;

    // The table stream: where those pages are, and the pieces.
    let mut table = vec![0u8; 8192];
    let mut at = 16;
    let mut part = |main: &mut Vec<u8>, i: usize, b: &[u8]| {
        put(&mut table, at, b);
        put(main, 154 + i * 8, &le32(at as u32));
        put(main, 158 + i * 8, &le32(b.len() as u32));
        at += b.len() + 8;
    };
    let bte = |page: u32| [le32(base), le32(base + n), le32(page)].concat();
    part(&mut main, 12, &bte(4));
    part(&mut main, 13, &bte(5));
    let mut clx = vec![2u8];
    clx.extend(le32(16));
    clx.extend(le32(0));
    clx.extend(le32(n));
    clx.extend([0, 0]);
    clx.extend(le32(0x4000_0000 | (base * 2)));
    clx.extend([0, 0]);
    part(&mut main, 33, &clx);
    if let Some(x) = anchor {
        // The anchor: its position, then the shape's box in twips, in front
        // of the text and measured from the page.
        let mut spa = [le32(x), le32(n)].concat();
        spa.extend(le32(1025));
        for v in [1440u32, 1440, 2880, 2880] {
            spa.extend(le32(v));
        }
        spa.extend(le16((1 << 1) | (1 << 3) | (3 << 5)));
        spa.extend(le32(0));
        part(&mut main, 40, &spa);
        // The drawing group: a store holding the PNG, then the drawing
        // with the shape that shows it.
        let record = |inst: u16, kind: u16, body: &[u8]| {
            let container = matches!(kind, 0xf000..=0xf004);
            let head = inst << 4 | if container { 0xf } else { 0 };
            [&le16(head)[..], &le16(kind), &le32(body.len() as u32), body].concat()
        };
        let mut blip = vec![0u8; 17];
        blip.extend(png());
        let blip = record(0x6e0, 0xf01e, &blip);
        let mut bse = vec![6u8, 4];
        bse.extend([0; 16]);
        bse.extend(le16(0xff));
        bse.extend(le32(blip.len() as u32));
        bse.extend(le32(1));
        bse.extend(le32(0));
        bse.extend([0, 0, 0, 0]);
        bse.extend(&blip);
        let store = record(1, 0xf001, &record(6, 0xf007, &bse));
        let mut dgg = record(0, 0xf000, &store);
        let fsp = [le32(1025), le32(0xa00)].concat();
        let opt = [&le16(0x4104)[..], &le32(1)].concat();
        let shape = record(
            0,
            0xf004,
            &[record(0, 0xf00a, &fsp), record(1, 0xf00b, &opt)].concat(),
        );
        dgg.push(0);
        dgg.extend(record(0, 0xf002, &record(0, 0xf003, &shape)));
        part(&mut main, 50, &dgg);
    }

    // Sector 0 is the FAT, 1 the directory, then the two streams.
    let mut fat = vec![0xffff_fffd, 0xffff_fffe];
    for s in 0..2u32 {
        for i in 0..16 {
            let here = 2 + s * 16 + i;
            fat.push(if i == 15 { 0xffff_fffe } else { here + 1 });
        }
    }
    fat.resize(128, u32::MAX);
    let mut out = vec![0u8; 512];
    put(
        &mut out,
        0,
        &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1],
    );
    put(&mut out, 26, &[3, 0, 0xfe, 0xff, 9, 0, 6, 0]);
    put(&mut out, 44, &le32(1));
    put(&mut out, 48, &le32(1));
    put(&mut out, 56, &le32(4096));
    put(&mut out, 60, &le32(0xffff_fffe));
    put(&mut out, 68, &le32(0xffff_fffe));
    for i in 1..109 {
        put(&mut out, 76 + i * 4, &le32(u32::MAX));
    }
    out.extend(fat.iter().flat_map(|v| le32(*v)));
    for (name, kind, start) in [
        ("Root Entry", 5u8, 0xffff_fffeu32),
        ("WordDocument", 2, 2),
        ("1Table", 2, 18),
        ("", 0, 0),
    ] {
        let mut e = vec![0u8; 128];
        for (i, c) in name.encode_utf16().enumerate() {
            put(&mut e, i * 2, &le16(c));
        }
        put(&mut e, 64, &le16(name.len() as u16 * 2 + 2));
        e[66] = kind;
        put(&mut e, 116, &le32(start));
        put(&mut e, 120, &le32(if kind == 2 { 8192 } else { 0 }));
        out.extend(e);
    }
    out.extend(main);
    out.extend(table);
    out
}

#[test]
fn reads_docx() {
    let (p, warnings) = pages("docx.pdf", &docx());
    assert_eq!(p.len(), 2, "{p:?}");
    has(
        &p[0],
        &[
            "My header",
            "Title here",
            "Plain bold caf\u{e9} & more added",
            "link",
            "1. one",
            "1.a) sub",
            "2. two",
            "2.a) again",
            "tall",
            "r1c2",
            "r2c2",
            "wide",
            "note text",
            "Page 1 of 2",
        ],
    );
    has(&p[1], &["My header", "Second page", "Page 2 of 2"]);
    assert!(!p[0].contains("removed") && !p[0].contains("secret") && !p[0].contains("77"));
    assert_eq!(
        warnings.iter().filter(|w| !w.contains("font")).count(),
        0,
        "{warnings:?}"
    );
}

#[test]
fn reads_odt() {
    let (p, _) = pages("odt.pdf", &odt());
    assert_eq!(p.len(), 2, "{p:?}");
    has(
        &p[0],
        &[
            "Odt header",
            "Odt title",
            "Some bold text",
            "& a note",
            "1. first",
            "- inner",
            "2. second",
            "span",
            "odt note",
            "Page 1 of 2",
        ],
    );
    has(&p[1], &["Next page", "Page 2 of 2"]);
}

#[test]
fn reads_rtf() {
    let (p, _) = pages("rtf.pdf", &rtf());
    assert_eq!(p.len(), 2, "{p:?}");
    has(
        &p[0],
        &[
            "Rtf header",
            "Hello bold caf\u{e9} \u{20ac}5 red",
            "{brace}",
            "link text",
            "1. item one",
            "c1",
            "c2",
            "merged",
            "rtf note",
            "Page 1",
        ],
    );
    has(&p[1], &["After break", "Page 2"]);
    for gone in ["secret", "hidden", "Normal", "Nobody", "HYPERLINK", "77"] {
        assert!(!p[0].contains(gone), "{gone} in {:?}", p[0]);
    }
}

#[test]
fn reads_doc() {
    let (p, _) = pages("doc.pdf", &doc());
    assert_eq!(p.len(), 2, "{p:?}");
    has(
        &p[0],
        &["Doc hello bold caf\u{e9}", "c1", "c2", "Last line"],
    );
    has(&p[1], &["Page two"]);
}

#[test]
fn long_text_flows_and_stays_inside_the_page() {
    let line = "The committee reviews every clause of the agreement before it is signed. ";
    let body = format!("\\pard\\plain\\f0\\fs22\\qj {}\\par\n", line.repeat(6)).repeat(40);
    let data = format!("{{\\rtf1{{\\fonttbl{{\\f0 Arial;}}}}{body}}}");
    let pdf = to_pdf(data.as_bytes()).unwrap();
    let doc = Document::open(pdf.bytes).unwrap();
    let pages = doc.pages().unwrap();
    assert!(pages.len() > 2, "{}", pages.len());
    let mut found = 0;
    for p in pages {
        let t = extract_text(&doc, p).unwrap().plain_text();
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        found += t.matches("committee").count();
    }
    assert_eq!(found, 240);
}

#[test]
fn tells_why_it_cannot() {
    for bad in [&b""[..], b"PK\x03\x04", b"hello", &[0xd0, 0xcf, 0x11, 0xe0]] {
        assert!(to_pdf(bad).is_err());
    }
    let dtd = zip(&[(
        "word/document.xml",
        br#"<!DOCTYPE x [<!ENTITY a "aaaa">]><w:document><w:body/></w:document>"#,
    )]);
    assert!(to_pdf(&dtd).err().unwrap().contains("DTD"));
    let mut locked = doc();
    locked[512 + 1024 + 10 + 1] |= 1;
    assert!(to_pdf(&locked).err().unwrap().contains("password"));
}

/// Damaged files give a PDF or an error, never a fault or a hang.
#[test]
fn damage_is_survived() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (name, whole) in [
        ("docx", docx()),
        ("odt", odt()),
        ("rtf", rtf()),
        ("doc", doc()),
    ] {
        for round in 0..30 {
            let mut d = whole.clone();
            if round % 5 == 0 {
                d.truncate(next() as usize % whole.len());
            }
            for _ in 0..1 + next() % 8 {
                if d.is_empty() {
                    break;
                }
                let i = next() as usize % d.len();
                // The parts of a .doc that mean something are sparse.
                let i = if name == "doc" && round % 2 == 0 {
                    1536 + i % 3200
                } else {
                    i
                };
                if let Some(b) = d.get_mut(i) {
                    *b = next() as u8;
                }
            }
            let copy = d.clone();
            let r = std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn(move || to_pdf(&copy).map(|p| p.pages))
                .unwrap()
                .join();
            assert!(r.is_ok(), "{name} round {round} faulted");
        }
    }
}

#[test]
fn reads_a_floating_picture_in_doc() {
    let pdf = to_pdf(&doc_with(true)).unwrap();
    assert!(
        pdf.bytes.windows(6).any(|w| w == b"/Image"),
        "no picture in the PDF: {:?}",
        pdf.warnings
    );
    assert!(
        !pdf.warnings.iter().any(|w| w.contains("left out")),
        "{:?}",
        pdf.warnings
    );
    let (p, _) = pages("doc-picture.pdf", &doc_with(true));
    has(&p[0], &["Last line"]);
}

/// A .docx of just a body, with any other parts and relationships.
fn docx_body(body: &str, parts: &[(&str, &[u8])], rels: &str) -> Vec<u8> {
    let root = r#"<Relationships><Relationship Id="r1" Type="http://x/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let rels = format!("<Relationships>{rels}</Relationships>");
    let doc = format!("<w:document {W}><w:body>{body}</w:body></w:document>");
    let mut all: Vec<(&str, &[u8])> = vec![
        ("_rels/.rels", root.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
    ];
    all.extend_from_slice(parts);
    zip(&all)
}

/// Rust reads "NaN" and "inf" as numbers; a file that says them gets a
/// document laid out within Word's limits, not one that never ends.
#[test]
fn lengths_that_are_not_numbers_are_held_in_bounds() {
    let p = |rpr: &str, ppr: &str, t: &str| {
        format!("<w:p><w:pPr>{ppr}</w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t>{t}</w:t></w:r></w:p>")
    };
    let body = [
        p(r#"<w:sz w:val="NaN"/>"#, "", "nan size"),
        p(r#"<w:sz w:val="inf"/>"#, "", "inf size"),
        p(r#"<w:sz w:val="999999999"/>"#, "", "huge size"),
        p(
            r#"<w:spacing w:val="NaN"/>"#,
            r#"<w:ind w:left="NaN" w:hanging="inf"/>"#,
            "nan indent",
        ),
        p("", r#"<w:spacing w:line="NaN" w:before="inf"/>"#, "nan leading"),
        r#"<w:sectPr><w:pgSz w:w="NaN" w:h="2147483647"/><w:pgMar w:top="inf" w:left="99999999"/></w:sectPr>"#.into(),
    ]
    .concat();
    let (p, _) = pages("numbers.pdf", &docx_body(&body, &[], ""));
    let all = p.join(" ");
    // Type at Word's largest size sets a letter or two to a line.
    let joined = all.replace(' ', "");
    has(
        &joined,
        &["nansize", "infsize", "hugesize", "nanindent", "nanleading"],
    );
    assert!(p.len() < 20, "{} pages", p.len());
}

#[test]
fn notes_inside_notes_are_ignored() {
    let notes = format!(
        r#"<w:footnotes {W}><w:footnote w:id="1"><w:p><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:t>self note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let body = r#"<w:p><w:r><w:t>body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let rels = r#"<Relationship Id="f" Type="http://x/footnotes" Target="footnotes.xml"/>"#;
    let data = docx_body(body, &[("word/footnotes.xml", notes.as_bytes())], rels);
    let (p, _) = pages("notes.pdf", &data);
    has(&p[0], &["body", "self note"]);
}

/// An OpenDocument text of just a body.
fn odt_body(body: &str) -> Vec<u8> {
    let content = format!(
        r#"<o:document-content><o:automatic-styles/><o:body><o:text>{body}</o:text></o:body></o:document-content>"#
    );
    zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
    ])
}

#[test]
fn lists_deeper_than_ten_levels_are_drawn() {
    let mut body = String::new();
    for i in 0..15 {
        body.push_str(&format!("<t:list><t:list-item><t:p>level {i}</t:p>"));
    }
    body.push_str(&"</t:list-item></t:list>".repeat(15));
    let (p, _) = pages("deep-list.pdf", &odt_body(&body));
    has(&p[0], &["level 0", "level 9", "level 14"]);
}

#[test]
fn repeat_counts_cannot_ask_for_millions_of_cells() {
    let body = r#"<tb:table><tb:table-column tb:number-columns-repeated="2147483647"/><tb:table-row tb:number-rows-repeated="1000000000"><tb:table-cell tb:number-columns-repeated="1000000000"><t:p>x</t:p></tb:table-cell></tb:table-row></tb:table><t:p>after the table</t:p>"#;
    let pdf = to_pdf(&odt_body(body)).unwrap();
    assert!(
        pdf.warnings.iter().any(|w| w.contains("cut short")),
        "{:?}",
        pdf.warnings
    );
}

/// A chart is drawn from the values saved with it: its series, categories
/// and value labels are in the PDF.
#[test]
fn draws_a_chart_from_its_values() {
    let pt = |i: usize, v: &str| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#);
    let cats = format!(r#"<c:ptCount val="2"/>{}{}"#, pt(0, "Alpha"), pt(1, "Beta"));
    let vals = format!(r#"<c:ptCount val="2"/>{}{}"#, pt(0, "40"), pt(1, "75"));
    let chart = format!(
        r#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:tx><c:strRef><c:strCache><c:ptCount val="1"/>{}</c:strCache></c:strRef></c:tx><c:cat><c:strRef><c:strCache>{cats}</c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache>{vals}</c:numCache></c:numRef></c:val></c:ser></c:barChart><c:catAx/><c:valAx/></c:plotArea><c:legend/></c:chart></c:chartSpace>"#,
        pt(0, "Revenue")
    );
    let body = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="3657600" cy="2286000"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="c" r:id="rc"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let rels = r#"<Relationship Id="rc" Type="http://x/chart" Target="charts/chart1.xml"/>"#;
    let data = docx_body(body, &[("word/charts/chart1.xml", chart.as_bytes())], rels);
    let (p, w) = pages("chart.pdf", &data);
    has(&p.join(" "), &["Revenue", "Alpha", "Beta", "80"]);
    assert!(!w.iter().any(|w| w.contains("chart")), "{w:?}");
}

/// A small EMF: a box and a line of text.
fn emf(words: &str) -> Vec<u8> {
    let rec = |kind: u32, body: &[u8]| {
        let mut r = kind.to_le_bytes().to_vec();
        r.extend(le32(body.len() as u32 + 8));
        r.extend(body);
        r
    };
    let ints = |v: &[i32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let mut out = ints(&[1, 108, 0, 0, 199, 99, 0, 0, 5080, 2540]);
    out.extend(b" EMF");
    out.extend(ints(&[
        0x10000, 0, 0, 0, 0, 0, 0, 100, 100, 25, 25, 0, 0, 0, 0, 0,
    ]));
    out.truncate(108);
    out.extend(rec(43, &ints(&[10, 10, 190, 40])));
    let units: Vec<u8> = words.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut t = vec![0u8; 28];
    t.extend(ints(&[
        10,
        70,
        words.encode_utf16().count() as i32,
        76,
        0,
        0,
        0,
        0,
        0,
        0,
    ]));
    t.extend(&units);
    while t.len() % 4 != 0 {
        t.push(0);
    }
    out.extend(rec(84, &t));
    out.extend(rec(14, &[0; 12]));
    out
}

/// A small WMF with no placeable header: a window and a line of text.
fn wmf(words: &str) -> Vec<u8> {
    let w16 = |v: &[u16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let rec = |func: u16, params: &[u8]| {
        let mut r = le32((6 + params.len() as u32).div_ceil(2)).to_vec();
        r.extend(le16(func));
        r.extend(params);
        if r.len() % 2 != 0 {
            r.push(0);
        }
        r
    };
    let mut out = w16(&[1, 9, 0x300, 0, 0, 0, 0, 0, 0]);
    out.extend(rec(0x020c, &w16(&[100, 400])));
    let mut t = le16(words.len() as u16).to_vec();
    t.extend(words.as_bytes());
    if words.len() % 2 != 0 {
        t.push(0);
    }
    t.extend(w16(&[60, 10]));
    out.extend(rec(0x0521, &t));
    out.extend(rec(0, &[]));
    out
}

/// EMF and WMF pictures in RTF are drawn, their words with them.
#[test]
fn draws_metafile_pictures() {
    let hex = |d: &[u8]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let rtf = format!(
        r#"{{\rtf1\ansi{{\fonttbl{{\f0 Arial;}}}}\pard Before\par{{\pict\emfblip\picwgoal2880\pichgoal1440 {}}}\par{{\pict\wmetafile8\picwgoal2880\pichgoal720 {}}}\par After\par}}"#,
        hex(&emf("Enhanced words")),
        hex(&wmf("Windows words"))
    );
    let (p, w) = pages("metafiles.pdf", rtf.as_bytes());
    has(
        &p.join(" "),
        &["Before", "Enhanced words", "Windows words", "After"],
    );
    assert!(
        !w.iter().any(|w| w.contains("EMF") || w.contains("WMF")),
        "{w:?}"
    );
}
