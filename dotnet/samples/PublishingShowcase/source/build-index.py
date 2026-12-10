from pathlib import Path
import json
from html import escape as e
r=Path(__file__).resolve().parents[1]
m=json.loads((r/'manifest.json').read_text())
v=json.loads((r/'verification/results.json').read_text())
details={
"01-invoice":"A compact service invoice with a four-column ledger, remittance note, status formatting, and a live reconciliation checkbox.",
"03-opening-procedure":"A procedure with a linked reading order, three-level lists, an inspection sheet, editable checkboxes, and a blank signature field.",
"05-exhibition-program":"An illustrated exhibition program with a JPEG cover, transparent PNG map, tab-leader contents, schedule, landscape insert, and feedback controls.",
"08-north-harbor-review":"The first monitoring brief. A flowing register spans three pages with repeated table heads and alternating running furniture.",
"12-estuary-monitor":"The longer rendition of the same brief template with different source data, nested tables, merged records, charts, and a close-out form.",
"20-field-notebook":"An expedition notebook mixing open writing pages with maps, landscape inserts, measurement tables, vector charts, review widgets, and an image watermark."
}
css='''*{box-sizing:border-box}body{margin:0;background:#edf1ef;color:#15333c;font:16px/1.6 system-ui,sans-serif}main{max-width:1150px;padding:clamp(16px,4vw,54px);margin:auto;background:#fff}header{border-bottom:3px solid #2a6e63;padding-bottom:18px}h1{font:700 clamp(36px,6vw,64px)/1 Georgia,serif;letter-spacing:-.025em;margin:0}.subtitle{color:#476368}h2{margin-top:40px}h3{font:700 21px/1.2 Georgia,serif;margin:.5em 0}a{color:#1d665b}a:hover{color:#9a4d32}.deck{display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:17px}.card{border:1px solid #d3e1db;padding:14px;background:#f8faf9}.card img{width:100%;height:auto;aspect-ratio:612/792;object-fit:contain;background:#eaf1eb;border:1px solid #dce7df}.tag{color:#455f66;font-size:.88rem}.links{display:flex;flex-wrap:wrap;gap:0 13px}.callout{background:#fcf0e5;padding:12px 16px;border-left:4px solid #a4512f}.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:10px}.grid img{max-width:100%;border:1px solid #d9e4df}figure{margin:0}figcaption{font-size:.88rem;color:#46635f}code{overflow-wrap:anywhere}details{border:1px solid #d8e4de;padding:8px 12px;margin:9px 0}summary{cursor:pointer}'''
out=f'''<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Atelier document showcase</title><style>{css}</style><main>
<header><h1>Atelier document showcase</h1><p class="subtitle">Six non-ERP documents · 49 original pages · four freehand designs and two uses of one monitoring brief template</p></header>
<h2>The documents</h2><div class="deck">'''
for d in m["Documents"]:
    k=d["Slug"]; title=d["Metadata"]["Title"]
    out+=f'''<article class="card"><a href="docs/{k}.pdf"><img src="previews/{k}-p01.png" alt="First page of {e(title)}"></a><h3>{e(title)}</h3><div class="tag">{d['Count']} pages · {e(d['Type'])}</div><p>{e(details[k])}</p>
<p class="links"><a href="docs/{k}.pdf">PDF</a><a href="docs/{k}.docx">DOCX</a><a href="source/{k}.atelier.json">Source JSON</a><a href="source/{k}.atelier.xml">Source XML</a></p>'''
    if d["Encrypted"]:
        out+=f'<p><a href="encrypted/{k}-encrypted.pdf">AES-256 encrypted PDF</a></p>'
    out+='</article>'
out+='''</div><h2>Encrypted copies</h2>'''
out+=f'''<p>A seeded random draw (<code>{m["Seed"]}</code>) selected three eligible documents. Atelier&rsquo;s encryptor excludes files containing a signature field, so the gallery procedure was outside the draw. The copies permit printing and form filling. They opened with each authorized sample password and rejected blank and incorrect passwords.</p>
<p>Open with <code>{m["OpenPassword"]}</code>. The owner password is <code>{m["OwnerPassword"]}</code>. These are public test credentials.</p>
<p class="callout">QPDF flags the missing trailer <code>/ID</code> in the three encrypted files. They opened successfully in Atelier and QPDF with the correct credentials, but carry the upstream warning.</p>
<h2>Diagonal borders</h2>
<p>The patched native build treats an absent diagonal and an explicit zero-width diagonal identically. The patched zero-width output differs from the omitted-diagonal control by <strong>{v["diagonal"]["omitted_vs_zero_rgb_pixel_changes"]} pixels</strong> at 144 DPI. The unpatched build differs from the corrected result by {v["diagonal"]["unpatched_zero_vs_fixed_zero_rgb_pixel_changes"]:,} pixels. Positive-width diagonals still render deliberately.</p>
<div class="grid">'''
for k,label in [("zero-unpatched","Original zero-width hairlines"),("omitted","No diagonals specified"),("zero","Patched zero-width diagonals"),("positive","Intentional 3 pt diagonals")]:
    out+=f'<figure><a href="verification/diagonal-{k}.pdf"><img src="verification/diagonal-{k}.png" alt="{label}"></a><figcaption>{label}</figcaption></figure>'
out+='''</div><p>The local Atelier fix is in the native table paint path. It filters both diagonal directions to positive widths before emitting a PDF line. The actual table cells in this showcase explicitly pass zero-width borders so the regression check covers their authoring pattern.</p>
<h2>Feature coverage and verification</h2>
<p>The PDFs exercise PDF metadata and custom properties, checked and unchecked widgets, a signature field, embedded JPEG and transparent PNG artwork, default/first/even running headers and footers, page numbers and references, rounded and transformed vector graphics, bar and ring charts, clipping, dashed lines, transparency, image/text watermarks, spread-sized sections, repeated table headings, nested tables, row/column spans, row sizing, custom borders, multilevel lists, and rich paragraph formatting.</p>
<p>All six unencrypted PDFs opened without QPDF repair or syntax warnings. All 49 pages rendered. Native source JSON and XML round-tripped. Every DOCX ZIP passed its integrity check. Word omits PDF-only features such as some repeating header variants, positioned frames, and named page references. The per-document export warnings are retained.</p>
<details><summary>Word round-trip</summary><p>The opening procedure was exported to Word and converted back to PDF. Word checkbox states return as printable marks. The blank PDF signature widget exports as a printable signature area.</p><p><a href="verification/procedure-docx-to-pdf.pdf">Converted PDF</a> · <a href="verification/word-conversion-warnings.txt">Conversion warnings</a></p></details>
<p class="links"><a href="verification/results.json">Verification results</a><a href="manifest.json">Document inventory and format warnings</a><a href="verification/engine-tests.log">61 Atelier tests</a><a href="source/Program.cs">Showcase generator</a><a href="source/atelier-zero-width-diagonals.patch">Native regression patch</a><a href="source/README.md">Reproduction notes</a></p></main></html>'''
(r/'index.html').write_text(out)
