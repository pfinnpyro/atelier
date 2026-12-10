# Atelier


<img src="/crates/atelier-app/assets/atelier.png" alt="Atelier logo, document with a decorative roman letter 'A'." align="left" width="250">
A native PDF viewer and editor, written from the ground up in Rust. No webview:
the PDF engine (parsing, decompression, fonts, rendering, saving) is our own code,
and the app draws pages straight to the GPU.

Release packaging supports Windows x64, macOS on Apple Silicon, and Linux x64/ARM64
(GNU glibc 2.35+). Linux packages include a per-user installer and managed updates. The current development
host is Windows; macOS runtime validation and Keychain work are deferred until a Mac or native CI is available.
See the [single roadmap and current status](docs/roadmap.md) for all planned work.

### Status
The core viewer and editor are in place: pages render with paths, strokes,
clipping, colour, images, text, shadings and patterns. The app also supports
multiple tabs, search, forms, page organization, markup, printing and OCR.
Transparency groups, blend modes and soft masks have working support; PDF
fidelity still needs broader coverage and validation against real-world files.

The viewer opens a file (from the Open button, Ctrl+O, by dropping it on the
window, or on the command line), scrolls through all pages, zooms, selects and
copies text, and searches. Pages are drawn by our renderer in 1024-pixel tiles
on background threads; the window only puts finished tiles on screen, so
moving or resizing it never touches the document.

Fonts a file does not embed are drawn with the system's metric-compatible
fonts: Arial, Times New Roman and Courier New on Windows and macOS, and
Liberation (or DejaVu) on Linux. Chinese, Japanese and Korean text uses the
system's CJK fonts for its script (Yu Gothic, Microsoft YaHei, Malgun Gothic
and the like on Windows; Noto CJK, IPA or WenQuanYi on Linux). Set
`ATELIER_FONT_DIR` to add a folder to search.

Adobe's predefined CJK CMaps are built in, compiled from Adobe's
cmap-resources (BSD-3-Clause; see
`crates/atelier-render/src/font/data/ADOBE-CMAPS-LICENSE.txt`).

| Crate | What it does |
| --- | --- |
| `atelier-filters` | Our own Flate (inflate and a compressor), LZW, ASCII85, ASCIIHex and RunLength, PNG and TIFF predictors, and image decoders: JPEG (baseline and progressive), CCITT fax, JBIG2 and JPEG 2000 |
| `atelier-color` | Colour management: ICC profiles (matrix/TRC and LUT based), CalGray, CalRGB and Lab, and press-like DeviceCMYK |
| `atelier-crypto` | The hashes and ciphers PDF encryption uses (MD5, SHA-2, RC4, AES), the passphrase sealing form profiles use, and the approved algorithms OpenPGP protection uses (AES-GCM, HKDF, AES key wrap, ECDH and ECDSA on NIST P-256 and P-384) |
| `atelier-syntax` | Lexer, object model, xref tables, xref streams, object streams, incremental updates, broken-file repair, page tree, content stream parsing |
| `atelier-font` | Our font readers: TrueType and OpenType, CFF (including CID-keyed) and Type 1 outlines, character maps and metrics, plus the standard encodings, the Adobe Glyph List and the 14 standard fonts' widths |
| `atelier-raster` | Our rasterizer: exact-area anti-aliased fills (non-zero and even-odd), strokes with joins, caps and dashes, clip masks, image drawing |
| `atelier-render` | Content stream interpreter, graphics state, colour spaces, Form XObjects, images, PDF fonts (simple, CID, Type 3, CMaps including Adobe's predefined CJK ones, ToUnicode), text drawing and extraction |
| `atelier-form` | Interactive forms (AcroForm): the field tree, filling values and drawing field appearances, finding tables and fields on printed forms, form profiles and the matching that fills from them, markup and revisions |
| `atelier-pgp` | OpenPGP (RFC 9580) restricted to NIST-approved algorithms: version 6 keys on P-256 and P-384, messages sealed with AES-GCM, and the wrapper PDF that carries a protected document |
| `atelier-ocr` | Reads the words in scanned pages, so they can be searched, copied and turned upright |
| `atelier-print` | Sends pages to a printer: the system print spooler on Windows, `lp` elsewhere |
| `atelier-fieldml` | Small learned models that read form labels: what each field asks for, which fields belong together, and whose they are. Not used by the app yet |
| `atelier-view` | Viewer logic without a window: page layout, the tile grid and cache, text selection and search |
| `atelier-script` | The form-script sandbox: a JavaScript engine (Boa) with only the form's values and Acrobat's form helpers, run in a helper process |
| `atelier-app` | The viewer window (`atelier-viewer`), built on eframe (winit, wgpu and egui) |
| `atelier-convert` | Turns Word documents into PDFs: readers for OOXML, binary Word, RTF and OpenDocument, page layout, font subsetting and the PDF writer |
| `atelier-cli` | The `atelier` command for inspecting and rendering files |
| `atelier-ffi` | C interface to the engine, built as `atelier.dll` for other languages |
| `atelier-web` | WebAssembly bindings for rendering PDF pages in a browser |

Damaged files are read the way other viewers read them: a wrong `/Length`, wrong
object offsets, a broken `startxref` or a missing xref table are repaired by
scanning the file, and truncated Flate data keeps whatever decoded.

## Build and test

```
cargo test --workspace
cargo run --release -p atelier-app -- some.pdf
cargo run --release -p atelier-cli -- info some.pdf
```

The viewer needs Rust 1.95 or newer; the library crates build with 1.85.

### Scan performance benchmark

Run the headless viewer benchmark against a built-in 20-page synthetic scan.
It reports document load time, the first visible tile, orientation decisions,
and the first sharp render of each of the first three pages at its final rotation.

```sh
cargo test --locked -p atelier-app measure_scan_pipeline -- --ignored --nocapture
```

Set `ATELIER_QA_OCR_MODELS` to the folder containing Atelier's pinned OCR models
to also report time to first searchable page and sustained OCR throughput.
`ATELIER_QA_OPEN_PDF` substitutes a local PDF, and `ATELIER_QA_OCR_WORKERS`
overrides the automatic worker count. Set `ATELIER_QA_STRICT=1` to fail when
the first tile exceeds one second, the first three pages exceed three seconds,
or enabled OCR falls below one page per second. Use the same input, build
profile, model files, and hardware when comparing runs. The headless test
measures the viewer pipeline through tile delivery.

## Releases and updates

The first official release is **1.0.0**. Shared RustRover run/build/package
configurations are in `.run/`. Build packages locally with:

```sh
python3 tools/package_release.py macos-arm64
# On Windows, with MSVC build tools and Inno Setup 6:
python tools/package_release.py windows-x64 --installer
# On Linux, with the corresponding target linker and libraries:
python3 tools/package_release.py linux-x64
python3 tools/package_release.py linux-arm64
# Or build both Linux targets through Docker on any host:
python tools/package_linux.py both
```

Packages and checksums are written to `dist/<version>/<platform>/`. A matching
`v<version>` tag builds all four platforms and creates a complete draft GitHub release;
manual workflow runs produce downloadable build artifacts. Stable tags use
`v1.0.0`; Preview tags use a suffix such as `v1.1.0-beta.1`.

The updater supports Windows installation and verified updates/rollback for managed
Linux installations. macOS and portable Linux copies use manual downloads.
See [release operations](docs/releases.md) for
prerequisites, publication steps and signing limitations. Development priorities
are maintained in the [roadmap](docs/roadmap.md).

## Tabs and recent files

Each file opens in its own tab, and keeps its place, zoom, search and picked
pages while another tab is in front. Opening a file that is already open
brings its tab forward. The ⏷ beside Open lists the last 12 files, which also
show on the start screen; a file that has gone is taken off the list when
picked. Closing the window asks about each tab with unsaved changes in turn.
Enable **Reopen the previous workspace on startup** in Settings to restore
saved files, window groups, the active tab, page, and zoom when opening Atelier
without a file. Crash recovery handles unsaved edits separately.

## Marking up

The **Mark** menu:

- **Highlight**: select text, then pick a colour and *Highlight the selected
  text* (or right-click the selection). Each line gets its own box, and the
  text shows through.
- **Add a comment**: select text and choose *Comment on selected text* for an
  inline highlighted note, or right-click a page to pin a note. Click saved or
  new comments to edit their author, subject and text. Creation and modification
  timestamps are kept as standard PDF metadata.
- **Draw**: drag on a page; pick an ink colour and width in the bar along
  the bottom. Enter adds the lines drawn so far, Esc puts the pen down.
- **Ink signature…**: draw your signature once on the pad, then click where it goes.
  It is kept in `signature.txt` beside the settings, on this computer only,
  for next time; *Draw a new signature…* replaces it. This is a drawn
  signature. Use **Back ink with a certificate…** to sign the complete document revision.
  Settings provides a preview, named signature copies, selection, replacement and deletion,
  plus an option to offer certificate signing after placing ink.

Use **Tools → Mark** to place a **Rectangle**, **Ellipse**, or **Text Box**.
Click on the page, then set the position, size, and color. Select a box to
show corner handles. Drag its body to move it or drag a corner to resize it.
Right-click a box created in Atelier to change its text, color, or exact
dimensions, including after saving and reopening the PDF.

Right-click ink, including saved ink, to edit, redraw or remove it. The drawing
bar provides a stroke eraser, erase-last-stroke and clear controls. Changes to colour
and width apply when the drawing is committed. Ctrl/Cmd+Z undoes annotation
additions, removals and comment edits (up to 100 operations). Marks are saved as standard Highlight, Text and Ink
annotations (also Underline and StrikeOut), each with its own appearance, so
other PDF apps show them too.

## Creating a PDF

Choose **File → New PDF** and start typing on the page. Atelier flows the
text through columns and adds pages as you write. Click existing text to
place the caret, or drag to select it. Use **Insert** to add paragraphs,
headings, PNG/JPEG images, tables, and bar or line charts.

**Layout** opens the paper, margin, column, typography, and baseline controls
alongside the page. Layout changes reflow the document as you make them.
**Guides** shows the non-printing margin, column, and baseline lines.
Drag a block's grip to reorder or align it, or drag a side handle to change
its width with snapping at the half-column and full-column guides. Use
**Block** for alignment, width, and color, or double-click an image or chart
to open its controls.

**Save** writes the editable project into the PDF and leaves the editor open.
**Done** applies the edits and returns to PDF viewing. After reopening the
PDF, choose **Edit Document** to keep editing. Reflow preserves annotations
on retained pages and stops if it would remove an annotated page or replace
externally edited page content.

Click a table cell and type a value or a formula such as `=A1*B1` or
`=SUM(A1:A4)`. **Tab** moves across cells, **Enter** moves down, and
**Esc** restores the value from before the current edit. You can paste
a tab-separated range from a spreadsheet. The computed results appear
in the PDF, and the formulas stay editable when you reopen the project.

Drag across cells or Shift-click to select a range. Use Shift-arrow keys
to extend the selection when the grid has focus. Copy and paste the range
with the usual shortcuts or the table's context menu. Copies retain formulas
as written, with empty fields for the covered portion of merged cells.

Drag numbered row handles or lettered column handles to reorder them, or
click **+** at a boundary to insert. Right-click a selection or open **⋯**
on the table to merge it. **Split cell** restores covered cells or divides
one cell side by side or top and bottom. Use the usual undo and redo
shortcuts or the table menu to step through changes to the active table.

## Document security

The Save dropdown offers **Encrypt a copy…** and **Sign with certificate…**.
Both export to a separate file and leave the working document open.

- Encryption writes AES-256 revision 6 (PDF 2.0), using system randomness for
  keys, salts and per-object IVs. The first UI uses one password for opening and
  owner access, with unrestricted permissions after opening. New passwords must
  be printable ASCII and at most 127 bytes. Changing existing encryption and
  encrypting documents with signature fields are not supported yet.
- File signing uses OpenSSL with PEM credentials or a PKCS#12 identity (`.p12`/`.pfx`).
  Select the identity type in **Document security**, choose credentials and enter any
  key/identity password. PKCS#12 files must contain one signing identity; included CA
  certificates are embedded in CMS. Passwordless identities are supported.
- On Windows, **Windows certificate store** discovers identities in the current user's
  Personal store. Select a certificate by subject and thumbprint; Windows handles private
  key access and may prompt for authorization. Native signing includes the signer
  certificate only and does not require OpenSSL. Mac Keychain is not implemented.
- Both providers create an invisible detached CMS signature over the current revision,
  including placed ink. Private keys are not extracted into Atelier settings; passwords
  are not saved or placed in command arguments. Encrypted-PDF signing is unsupported.
- The sidebar's **Signatures** tab automatically checks supported detached CMS using
  OpenSSL. It lists each verifying signer, certificate details, signed-byte endpoint and
  later-byte warnings, with separate integrity, chain trust and date results. **Verify
  again** refreshes results. Choose a PEM CA bundle for this document or use OpenSSL's
  configured CA store, which can differ from the OS store. Embedded certificates do not
  establish trust. Certificate checks use purpose `any`, not document-signing policy.

Revocation, trusted timestamps, historical signature enumeration and classification of
subsequent edits remain unsupported. A valid signature over earlier bytes does not
certify later changes. No overall trusted-document or PAdES conformance is claimed.
Tests cover signing and tampering, PKCS#12 and PEM failures, chain/date checks, and native
Windows CMS with ephemeral test keys. Historical Mac tests do not validate this working
tree on macOS. See the [roadmap](docs/roadmap.md) for scope, evidence and outstanding gates.

## OpenPGP protection

**Protect with OpenPGP…** in the Save dropdown encrypts a copy of the whole document
for people's keys, a passphrase, or both. This is a new scheme, not PDF's own
encryption, and other PDF viewers do not open it yet: they show a cover page that says
so. It is built only from published standards, so anyone can implement it.

- **What a protected file is.** The complete PDF is encrypted as one OpenPGP message
  (RFC 9580) and carried as the encrypted payload of a small wrapper PDF (ISO 32000-2,
  7.6.7; payload filter name `AtelierOpenPGP`, version 1). Nothing of the document
  shows from outside, not its structure, page count or metadata, and any change to
  the encrypted data is detected before a byte is shown. Signatures inside stay valid,
  since the file inside is kept byte for byte. The attachment `document.pdf.pgp` is an
  ordinary OpenPGP message: any RFC 9580 program that supports the algorithms below
  decrypts it to the original PDF. (GnuPG 2.4 does not implement RFC 9580's AEAD
  packets; Sequoia, rpgp, OpenPGP.js 6 and GopenPGP 3 do.)
- **Algorithms.** Only ones NIST approves: version 6 keys on NIST P-256 or P-384
  (ECDSA to certify, one-pass ECDH with the SP 800-56A single-step SHA-2 derivation
  and the AES key wrap to encrypt), HKDF-SHA256, and AES-256 in GCM over 256 KiB
  chunks. RSA, Curve25519, OCB, CFB, compression and version 4 keys are refused by
  name. Certificates are used only after every self-signature has been checked, and
  revoked or expired ones are refused.
- **Keys.** The same window makes your key, exports its certificate (the public half,
  which you give to others), backs the key up, and keeps other people's certificates.
  Your key is sealed under a passphrase the way form profiles are, is decrypted only
  into memory to open a document, and is locked again straight after. Check a
  certificate's fingerprint with its owner before relying on it; Atelier does not.
- **Opening and saving.** Opening a protected file asks for your key's passphrase or
  the document's. Saving seals the changed document again for exactly the same readers
  (the session-key reuse RFC 9580 provides for, with a fresh salt), so it never lands
  on disk in the clear and you need neither the others' certificates nor the
  passphrase. That also means saving cannot add or drop a reader: anyone who could
  read the file before can read it after. To change who can read it, export a new
  protected copy. An unprotected copy is written only when you ask for one.
- **Passphrases.** OpenPGP turns a passphrase into a key with its own iterated S2K,
  which is not a NIST-approved function. The ordinary packages offer it; the FIPS
  packages encrypt to keys only and do not open by passphrase.
- **Not yet.** The file is decrypted and sealed whole, in memory, on the interface
  thread, so very large files pause the window. Argon2 passphrases, secret keys locked
  inside an OpenPGP file, signing the message, and a macOS menu bar entry are not done.

The same is available from the command line: `atelier keygen`, `atelier protect` and
`atelier unprotect`, and every other command opens a protected file given `--key` or
`--passphrase`. A key made by `keygen` is written unlocked; keep the file safe.

## Converting Word files to PDF

Atelier reads Word files and sets them in pages with its own code: no other
program is run, macros are never looked at, and nothing a document links to is
opened. It reads `.docx`, `.docm`, `.dotx`, `.dotm`, `.doc` and `.dot` (Word 97
and later), `.rtf` and `.odt`, going by what is in a file, not its name.

- **Command line.** `atelier convert <file or folder>... [-o <folder>]
  [--recursive] [--overwrite]`. A folder converts the Word files in it. The PDFs
  go beside their originals or in `-o`.
- **In the app.** *File > Convert Word to PDF > Word Files…* converts one file
  to a PDF saved where you choose; several files, or *Folder of Word Files…*,
  become PDFs beside their originals. The PDFs open when they are made, and
  the notice in the toolbar says where they went and what did not carry over.
- **In Explorer.** The Windows installer can add *Convert to PDF with Atelier* to
  the right-click menu of Word files, and *Convert Word files to PDF with
  Atelier* to that of folders. On Windows 11 they are under *Show more options*.

It carries over styles, lists, tables, headers and footers, footnotes, fields,
links, sections, columns, and PNG, JPEG, GIF and BMP pictures. Fonts are embedded
when their licence allows. Line and page breaks can differ from Word's. Not
drawn yet: charts, SmartArt, shapes, EMF, WMF and TIFF pictures; text is not
wrapped around floating objects, equations are plain text, and right-to-left and
Indic scripts are not shaped. Most of these are reported when a file converts,
so check the PDF when a note appears.

## Organizing pages

Use **Organize** in the toolbar to open a page grid. Select pages using the
checkboxes, Shift-click a range, and drag a page to move the selected group.
Move to start/end, rotate and export work on the selected pages.

- **Insert PDF…** chooses another PDF and inserts its pages at the document's
  beginning/end, or before/after the selected pages.
- **Split…** exports two new PDFs at a page boundary.
- **Export…** saves the selected pages as a separate PDF.
- **Print selected…** opens the Print dialog on the selected pages.
- **Find blank pages…** previews proposed removals and highlights detected copier
  streaks and exposed scan edges. Artifact candidates start unchecked. In the
  review, use Up and Down to navigate and Space to change a page's selection.
- **Undo removal** restores the last removal before saving. Ctrl/Cmd+Z and
  Ctrl/Cmd+Shift+Z step through ordinary page, form, and annotation edits.
- **Scan cleanup…** previews automatic deskew and edge trimming, manual crop
  margins, and optional streak covering on the selected pages. Save writes a
  cleaned copy. Crop and streak covering preserve underlying source content.

Use **File → Page Labels and Bookmarks…** to apply labels to a range, add
bookmarks, or rename them. Explicit labels and retained local bookmark
destinations follow pages when reordered or exported. **File → Compare with
PDF…** compares a second document using linked navigation, visual overlay,
nearby text-based page matching, and word differences.

The markup menu includes rectangles, ellipses, arrows, and text boxes. Use
**Move and Resize Annotations** to adjust marks added during the current editing
session. Use **File → Secure Redaction…** to open the redaction toolbar on
the main canvas. Drag an area, select text, click an image, or mark detected
table cells while using the usual zoom, pan, and page navigation. Each
selection becomes one or more marks. **Find text…** searches all pages for a word,
phrase, or regular expression. Review and select the matches before marking
them. Pending marks stay with their tab until export or explicit discard. Right-click
selected text to mark it directly. The image context menu can mark an image
for redaction, copy its pixels, or save it as a PNG.

**Preserve text and vectors** rebuilds supported image objects and inline
images, embedded outline fonts including Identity-V vertical text, and
Type 3 fonts with supported vector and inline stencil glyphs. It removes
glyphs and image pixels that overlap marks and reconstructs the visible
parts of crossing axis-aligned filled rectangles. Page transparency groups,
supported blend modes, opacity, and solid color overrides are supported.
Non-device color overrides and blend spaces are resolved to RGB without
carrying the source profiles into the copy. Export stops on unsupported
content such as graphics-state soft masks. **Export page images** is available
for complex pages. Both modes
rebuild the PDF and omit attachments, forms, annotations, document metadata,
and revision history. Before saving, Atelier reopens the copy and verifies
the generated objects and marked regions.

The navigation sidebar retains page previews, outline, thumbnail spreads,
selection, rotation and deletion. Find (Ctrl/Cmd+F or the main menu) reveals
search. **Side by side** in the toolbar pairs pages in the main document view.
Each main toolbar button's icon/text mode is configurable in Settings; **Set all**
applies one style to every configurable button. macOS uses its native titlebar
so window controls retain the system's vertical placement.

Saving page deletion uses a full rewrite, but tracked history can still retain earlier
page snapshots. Use the raster redaction workflow for a copy that excludes
source history. Extracting pages into a new file omits source-level forms and
begins a fresh history.

## Finding tables and form fields

**Find tables and form fields…** in the main menu (also on the inspector's Fields tab
when a file has none) looks at every page of a printed form for ruled tables, boxes,
lines to write on and check boxes, and suggests a field for each, named after the
label printed beside it or, in a table, its row and column headings. Places that
already have a field are left alone.

A form laid out as a table, with each label in a cell of its own, gets its fields in
the blank cells: a blank is named by the label in the cell before it or over it, and
the room left over in a label's cell is not offered as somewhere to write. A check
square drawn inside a cell is suggested at its own size, and the cell around it is
left alone; when no text stands beside the square, it takes the label of its row.

Suggestions lie over the pages in green. Click one to pick it (Tab goes to the next),
drag it to move it and its edges to resize it, and use the bar at the bottom to
rename it, change its kind (one line of text, several lines, or a check box), add it
(Enter, or a double click) or dismiss it (Delete). **Add all** takes every suggestion,
and dragging on bare page draws a field by hand. Added fields fill in like any others
and are saved with the file; until then they can still be renamed or removed, and any
field that is not read-only can be moved and resized the same way. Tables are outlined
in purple, and **Tables** in the bar copies one as tab-separated text for a spreadsheet.

A blank labelled for a signature ("Signature", "Sign here") is suggested as an empty
signature field, and one labelled for initials as a short text field set in the middle
of its box; labels are read in English only. A short blank (up to an inch and a
quarter) set against a statement to be agreed to, such as "____ I certify that…" or
"____ We hereby acknowledge…", is taken as one for initials too, whether the statement
follows the blank, ends just before it or stands over it; a misspelt or misread letter
in the verb is allowed for. Clicking an empty signature field puts
your saved ink signature in it, sized to fit, or opens the pad to draw one first.
A file with a signature field cannot be exported with **Encrypt a copy**.

Text in added fields is sized to fit its box, shrinking as more is typed, unless a
size is set: pick one in the review bar, or right-click any text field and use
**Text size**. A ticked check box shows a filled square by default. The mark (filled
square, check, cross, dot, diamond or star) is a preference in Settings under
**Forms**; **Check marks** in the review bar gives the open document a mark of its own,
kept in the file, and can redraw every check box with it; and each check box can be
given another from the bar or its right-click menu (**Mark when ticked**).

Detection works from what the page draws, so it needs no network and no model. Scans
are read from their picture instead: ruled boxes and tables are found, lines to write
on once OCR has read the labels beside them, and small check boxes not at all. Radio buttons and drop-down lists are
not suggested, and nothing can be added to an XFA form or to a
signed file whose signature forbids changes. `atelier detect file.pdf [-o out.pdf]`
does the same from the command line.

## Filling forms from a profile

**Fill from a profile…** in the main menu keeps named sets of details, such as
"Home" and "Work", and fills forms with them. A profile has places for a name, a
point of contact, a mailing address, a street address, city, state, ZIP code, email
and phone, and takes any other details you add under labels of your own.

Pick a profile and choose **This page** or **Whole document**. Atelier lists the
fields it would fill and with what; untick any that are wrong, then **Fill**. Fields
that already hold something are left alone unless **Replace what is already filled
in** is ticked. Only text fields and lists of choices are filled, never check boxes,
password fields or read-only ones. The search box finds profiles by name or by
anything in them, allowing for a misspelling.

Fields are matched by what they are called, their tooltip first and their name
otherwise. Word order, filler words ("Name of applicant"), abbreviations ("Tel",
"Addr") and small misspellings are allowed for; extra words that change the meaning
are not, so "Company name", "Spouse name" and "Address line 2" are left empty, as is
anything in a group named for somebody else (`Employer.Address`). A field asking for
city, state and ZIP together gets all three. A detail you add is matched by its
label, and commas give it other names: "SSN, Social security number". Labels are
read in English only. A printed form needs its fields first: see above.

A profile can be encrypted with a passphrase. An encrypted profile is decrypted only
into memory, and only while the Form profiles window is open: closing the window,
**Lock**, or five minutes without use overwrites the details and the keys, and nothing
decrypted is ever written to disk. The passphrase is not kept, and without it the
profile cannot be recovered. Only the profile's name is readable in its file. What a
profile fills in becomes part of the document, as if typed.

The file is sealed with PBKDF2-HMAC-SHA256 (600,000 rounds), AES-256-CBC and
HMAC-SHA256. Which code does that depends on the package:

- The ordinary packages use Atelier's own `atelier-crypto`, which has not been
  independently reviewed.
- The **FIPS packages** (`-fips` in their names; Windows x64 so far) do every one of
  those operations, and draw their random numbers, in Windows CNG's Cryptographic
  Primitives Library, the module Microsoft has validated under FIPS 140, and run none
  of Atelier's own cryptography for profiles. New passphrases must have at least
  eight characters. About Atelier says when a copy is the FIPS build, and a FIPS
  build updates only to FIPS packages.

Profiles sealed by either open in the other. The FIPS build covers form profiles and
OpenPGP protection (see above; there CNG does the hashing, HKDF, AES-GCM, key
agreement, signatures and random numbers, and the AES key wrap is the standard's loop
around CNG's AES). Password-protecting a PDF with its own scheme, checking an update's
checksum and reading encrypted PDFs still use Atelier's own code, as the PDF format's
own scheme is not a FIPS one, and signatures go through OpenSSL as before. In the
ordinary packages OpenPGP uses Atelier's own implementations of the same approved
algorithms, tested against published vectors, OpenSSL, CNG and another OpenPGP
implementation, and self-tested at start, but not validated or independently reviewed. Using a validated module does not make
Atelier itself validated; whether a FIPS build satisfies a given policy is for
whoever accredits the system. macOS and Linux have no FIPS package yet.

Overwriting is best effort: the text boxes used to edit a profile keep
copies that are dropped but not overwritten, memory can be paged to disk by the
system, and turning encryption on overwrites the old plain file in place, which a
solid-state drive may not honour. Profiles are kept in a `profiles` folder beside
the settings file.

## Changes and history

The review pane's **Changes** tab supports opt-in tracking, explicit editing sessions,
author/time and before/after details, revision navigation, dependency-safe Accept/Reject,
and tracked undo/redo. Form, script-driven field, visibility, page, annotation and
comment edits can be recorded; arbitrary page text replacement remains unsupported.

The PDF contains a private snapshot journal that other viewers do not understand and
may discard. Earlier values and deleted content can remain recoverable. Current history
restores snapshots, not independent semantic merges. See [editing history](docs/editing-history.md)
for property tracking/storage and the [roadmap](docs/roadmap.md) for planned extensions.

## Form scripts

Many forms carry JavaScript that checks what is typed and works out totals.
Atelier blocks all of it until you allow it. When a file has form scripts,
a notice says so; open the inspector (F12), go to **Actions**, read the
scripts and tick the ones to allow, or use *Allow all*. Allowing lasts
while the file is open; the next time it opens, its scripts are blocked
again.

Allowed scripts run in a separate helper process with an empty environment,
started for each change and stopped after two seconds per script. Inside it,
a script sees only this form's field values and a small set of Acrobat
objects (`getField`, `event`, `app.alert`, `util.printf` and the `AF`
number, percent, range and special-format helpers). It cannot reach files,
the network, the app or the computer. What comes back is a list of new field
values and which fields to show or hide, which the viewer checks and
applies like any other edit.

Keystroke and validate scripts run when a value is committed, then every
calculation runs in the form's calculation order, each calculated value
passing its own validate script. Formatting scripts (how a value looks, such
as 1,234.50) are not run yet, and nothing else in the file (open actions,
links that launch programs, print scripts) ever runs.

## Viewer keys

| Key | Does |
| --- | --- |
| Ctrl+O | Open a file, in a new tab |
| Ctrl+Tab, Ctrl+Shift+Tab | Next and previous tab |
| Ctrl+W | Close the tab (asks first when it has unsaved changes) |
| Ctrl+Z | Undo a tracked edit or the latest annotation |
| Ctrl+Shift+Z | Redo a tracked edit |
| Ctrl+wheel, Ctrl+= and Ctrl+−, Ctrl+0 | Zoom around the pointer, zoom in and out, 100% |
| Page Up, Page Down, Space, Home, End, arrows | Move through the document |
| Drag | Select text; Ctrl+C copies it, Esc clears it |
| Ctrl+F, Enter, Shift+Enter, F3 | Search, next match, previous match |
## Document composition and rendering

[Atelier.Net](dotnet/README.md) exposes Atelier's native engine to .NET.
Use [`AtelierDocument`](dotnet/README.md#author-an-atelier-document) to author
content and layout, then let Atelier measure, place, and paginate it for PDF
export. The same document can be saved as JSON or XML source or exported as
editable DOCX.

The [Atelier WebAssembly renderer](crates/atelier-web/README.md) renders the
exported PDF pages in the browser.

## The `atelier` command

```
atelier info <file.pdf>                  version, structure and page count
atelier pages <file.pdf>                 one line per page: boxes and rotation
atelier objects <file.pdf>               every object number and where it lives
atelier obj <file.pdf> <num> [gen]       print one object
atelier stream <file.pdf> <num> [gen]    write a stream's decoded bytes to stdout
atelier content <file.pdf> <page>        write a page's decoded content (page from 1)
atelier render <file.pdf> <page|all> [--dpi N] [-o out.png]
                                         render pages to PNG
atelier bench <file.pdf> [--dpi N] [--pages N] [--threads N]
                                         time drawing the first pages in tiles, the
                                         way the viewer draws them
atelier text <file.pdf> [page|all] [--glyphs]
                                         print the text of pages; --glyphs prints each
                                         glyph with its box
atelier arrange <file.pdf> <pages> -o <out.pdf>
                                         keep the pages listed, in that order (3,1-2)
atelier extract <file.pdf> <pages> -o <out.pdf>
                                         save the pages listed as a new file
atelier merge <file.pdf> <more.pdf...> -o <out.pdf>
                                         add the other files' pages at the end
atelier keygen <name> -o <base> [--curve p256|p384]
                                         make an OpenPGP key: <base>.cert.asc to give
                                         out, <base>.key.asc to keep (not locked)
atelier protect <file.pdf> -o <out.pdf> [--to <cert.asc>]... [--passphrase <pw>]
                                         encrypt the whole file with OpenPGP
atelier unprotect <file.pdf> -o <out.pdf>
                                         save the PDF inside a protected file
```

## Comparing against a reference renderer

`tools/make_samples.py DIR` writes small test PDFs that exercise fills, strokes,
clipping, colour, images, JPEG images, forms and text in every font type. `tools/refdiff.py FILE...` renders them with
Atelier and with poppler's `pdftoppm` and prints how many pixels differ
(`--keep DIR` also writes side-by-side images). `tools/fontcheck.py FONT`
compares every glyph outline with fontTools'. `tools/gen_font_data.py`
regenerates the font tables in `atelier-font/src/data`.

## Development roadmap

The [roadmap and current status](docs/roadmap.md) is the only implementation plan.
It groups shared foundations, records completed work and acceptance gates, and separates
Windows-host work from deferred platform tasks. See [editing history](docs/editing-history.md)
for current revision semantics and the [historical QA record](QA_EVALUATION.md) for past observations.
