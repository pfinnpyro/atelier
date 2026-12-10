# Atelier.Net

The .NET wrapper for Atelier's native PDF engine. Choose individual NuGet
packages or use `Atelier.Net` for all of them.

| Package | Namespace | API |
| --- | --- | --- |
| `Atelier.Net.Core` | `Atelier` | Open PDFs, inspect document facts and page geometry |
| `Atelier.Net.Rendering` | `Atelier.Rendering` | Render pages to bitmaps or caller-owned buffers |
| `Atelier.Net.Editing` | `Atelier.Editing` | Create blank pages, merge, append, add watermarks and stamps, and draw clipped overlays |
| `Atelier.Net.Export` | `Atelier.Export` | Export current PDF bytes to memory, streams, or files |
| `Atelier.Net.Security` | `Atelier.Security` | Open with passwords, inspect permissions, export with or without encryption |
| `Atelier.Net.Conversion` | `Atelier.Conversion` | Compose PDFs, export editable Word documents, and convert Word-family input |
| `Atelier.Net.Intake` | `Atelier.Intake` | Inspect and render uploads in a separate Atelier CLI process |

Core supplies the shared native engine for rendering, editing, export,
security, and conversion. Conversion also uses Rendering for raster
content in Word exports and Security for encrypted PDF publishing. Intake
uses a separate CLI executable.
The Windows x64 build includes the native DLL as a NuGet runtime asset.

### Author an Atelier document

`AtelierDocument` is Atelier's public contract for the content and layout of
a new printable document. Construct it from the content you want to publish.
Use sections, paragraphs, tables, images, lists, frames, and canvases to
describe the presentation. Atelier measures, wraps, places, and paginates
that content. All dimensions are in PDF points unless a property explicitly
takes fractions.

```csharp
using Atelier.Conversion;
using Atelier.Rendering;

var document = new AtelierDocument
{
    Title = "Shipment manifest",
    Margins = new PdfThickness(36),
    Sections =
    [
        new PdfSection
        {
            Header = new PdfParagraph("Shipment manifest"),
            Footer = new PdfParagraph
            {
                Runs = [new PdfTextRun("Page "), PdfTextRun.PageNumber(),
                    new PdfTextRun(" of "), PdfTextRun.PageCount()],
            },
            Blocks =
            [
                new PdfTable
                {
                    ColumnCount = 2,
                    ColumnWeights = [3, 1],
                    ColumnAlignments = [PdfAlignment.Left, PdfAlignment.Right],
                    HeaderRows = 1,
                    Rows =
                    [
                        new PdfTableRow([
                            new PdfTableCell { Blocks = [new PdfParagraph("Item")] },
                            new PdfTableCell { Blocks = [new PdfParagraph("Quantity")] },
                        ]),
                        new PdfTableRow([
                            new PdfTableCell { Blocks = [new PdfParagraph("Part A")] },
                            new PdfTableCell { Blocks = [new PdfParagraph("12")] },
                        ]),
                    ],
                },
            ],
        },
    ],
};

var output = document.ToPdf();
File.WriteAllBytes("manifest.pdf", output.Bytes);
File.WriteAllBytes("manifest.atelier.xml", AtelierDocumentFormat.ToXml(document));

using var pdf = output.OpenPdf();
byte[] preview = pdf.GetPage(0).RenderPng(dpi: 96);
File.WriteAllBytes("manifest-page-1.png", preview);
```

`ToPdf()` returns the finished PDF bytes and any layout warnings. Atelier
checks that the final PDF opens without repair and that its page count
matches the layout. Serve the bytes directly as `application/pdf` and use
the same bytes for download and preview. `RenderPng` runs Atelier's
renderer on the host and requires the matching native library. For
client-side rendering, pass the PDF bytes to the
[Atelier WebAssembly renderer](../crates/atelier-web/README.md).

`AtelierDocumentFormat` writes and reads versioned JSON and XML source files
with embedded images. The XML uses the .NET JSON-to-XML mapping, preserving
the source structure and types. `ToDocx()` writes an editable Office Open XML
document. Read the warnings on both PDF and Word results, especially when
font substitution or omitted Word features could affect the result.

`PdfFrame.Coordinates` can express fractions of either the page or the area
inside the section's margins. For example, a frame with `ContentFraction`,
`X = 0.5`, and `Width = 0.5` begins halfway across the area and extends to
its right edge. `PdfSection.MarginOverride` is null when the section inherits
the document margins.

Existing `PdfComposition` calls use the same model and layout engine.

### Compose named PDF form controls

Add a `PdfCheckbox` wherever you would add a flowing block, including in
a table cell. Give each field a unique name. A PDF viewer can toggle the
checkbox and save its value with the file.

```csharp
var document = new AtelierDocument
{
    Sections =
    [
        new PdfSection
        {
            Blocks =
            [
                new PdfCheckbox { FieldName = "Inspection complete", Label = "Done", Checked = true },
                new PdfCheckbox { FieldName = "Review approved", Label = "Approved" },
            ],
        },
    ],
};
byte[] pdf = document.ToPdf().Bytes;
```

`Size` sets both sides of the square in points and `Gap` sets the distance
to its label. Atelier lays out the label separately and uses it as the
field's accessible description unless you supply `Tooltip`. The square
keeps its dimensions as a table row grows. Each control has printable
checked and unchecked appearances. Use the PDF in a form-capable viewer
to edit field values.

The versioned Atelier source preserves field names and initial states.
DOCX export writes named checkbox content controls for Word. Apple Pages
imports the visible mark and exports it as static content. On Word import,
Atelier likewise preserves the mark and reports the loss of interactivity. A checkbox in repeating content must appear only
once in the finished PDF.
Use `PdfSignatureBlock.FieldName` to add a named signature field.

### Publish with metadata and encryption

```csharp
using Atelier.Conversion;
using Atelier.Security;

var document = new AtelierDocument
{
    Metadata = new PdfMetadata
    {
        FileName = "inspection-104.pdf",
        Title = "Equipment inspection",
        Author = "Sam Rivera",
        Subject = "Receiving inspection",
        DocumentNumber = "INS-104",
        Revision = "B",
        Custom = new() { ["Department"] = "Quality" },
    },
    Sections = [new() { Blocks = [new PdfParagraph("Inspection results")] }],
};

var output = document.ToEncryptedPdf(openingPassword, ownerPassword,
    PdfPermissions.Print | PdfPermissions.FillForms);
```

Atelier writes the author to the PDF's Author entry and identifies
itself separately as the Producer. `FileName` is a publishing hint
returned with the result. The caller chooses the actual path and download
name. `ToEncryptedPdf` uses native AES-256 and accepts passwords at
publish time. The serialized document source contains no passwords.
The security engine rejects encryption of PDFs containing signature fields.

`PdfConversion.FromWord` converts DOCX, DOC, RTF, and ODT to PDF.
`AtelierDocument.ToDocx()` exports editable Word files from the authored
model. Atelier does not reconstruct editable Word documents from arbitrary
PDF input.

### Convert through a format contract

`AtelierConversionEngine` runs a source contract's import followed by a
target contract's export. Both use `AtelierDocument` as their shared model.
The result contains bytes, a media type, and warnings from both stages.

```csharp
var engine = AtelierConversionEngine.Default;
var document = engine.Import("json", sourceJson).Document;
var pdf = engine.Export("pdf", document);
var xml = engine.Convert(".json", sourceJson, ".xml");
```

| Extension | Import | Export |
| --- | --- | --- |
| `json`, `xml` | Versioned Atelier source | Versioned Atelier source |
| `png` | Image on a single page at its embedded print resolution, or 96 DPI if absent | Transparent page render tagged at 96 DPI, for single-page documents |
| `pdf` | | Native PDF composition |
| `docx` | | Editable Word document |

To add a format, implement `IAtelierFormatContract` with its extension
and supported directions. Its `Import` maps source content and styles to
Atelier sections and blocks. Its `Export` consumes the same model. Pass
the contract to `new AtelierConversionEngine([contract])`. For an extension
with a built-in exporter, an import-only contract can add the missing
direction and keep the existing exporter.

The direct `PdfConversion.FromWord` API remains available. It uses the
native Office parser and layout engine. A Word importer for this registry
needs a mapping from Word to the public `AtelierDocument` model. Existing
PDF files can be opened and rendered with `PdfDocument`. Importing their
content as an editable Atelier document requires a separate mapping.

### Render

```csharp
using Atelier;
using Atelier.Rendering;

using var doc = PdfDocument.Open("report.pdf");
RenderedPage image = doc.GetPage(0).Render(new RenderOptions { Dpi = 150 });
```

Pages are zero-based, and visible dimensions are in points after crop and
rotation. Dispose documents when finished. Documents may be shared across
threads, including for parallel rendering.

### Create and export a packet

```csharp
using Atelier;
using Atelier.Editing;
using Atelier.Export;

using var cover = PdfComposer.Create();
using var stamped = cover.WithTextStamp(0, "APPROVED", 72, 690, 180, 32);
using var shipment = PdfDocument.Open("shipment.pdf");
using var manifest = PdfDocument.Open("manifest.pdf");
using var packet = PdfComposer.Merge(stamped, shipment);
using var complete = packet.AppendPages(manifest);
complete.Save("packet.pdf");
```

`PdfComposer.MergeBytes` merges without temporary files. `PdfPage.Geometry`
reports inherited boxes and raw rotation. `WithReviewStamp`,
`WithNormalizedOverlay`, and `WithHatchedBand` place content from the top left
of the visible, rotated page. `WithTextStamp` and `WithClippedOverlay` use
unrotated bottom-left PDF points. Stamps are printable annotations, and
overlays are page content. Editing returns a separate document, retains base
encryption, and follows the engine's signature write policy.

Merge copies page content, resources and annotations. Direct destinations to
copied pages follow the copied page references. Outline and named-destination
catalogs, document metadata, live AcroForm behavior, and certificates are outside
page merge. Merge rejects signed inputs and requires explicit unencrypted
export for encrypted inputs. Append retains the base document's catalog and
security, with the same limitations for imported pages.

### Word conversion and generated reports

```csharp
using Atelier.Conversion;

var converted = PdfConversion.FromWord(File.ReadAllBytes("report.docx"));
File.WriteAllBytes("report.pdf", converted.Bytes);
foreach (var warning in converted.Warnings)
    Console.WriteLine(warning);

var chart = PdfConversion.FromPng(File.ReadAllBytes("production.png"),
    792, 612, x: 36, y: 36, imageWidth: 720, imageHeight: 540);
var report = PdfConversion.FromReport(new PdfReport
{
    Title = "Shipment",
    Header = "Shipment manifest",
    Font = "Arial",
    Columns = ["Item", "Quantity"],
    Rows = [["Part A", "12"], ["Part B", "4"]],
});
```

Each conversion returns bytes, page count, and warnings. Word-family input is
identified by its bytes and includes DOCX, DOC, RTF, and ODT. The report layout
supports paragraphs, repeating headers and footers, font selection with fallback,
paginating tables with repeated column headings, and explicit section breaks.
`MeasureText` returns unwrapped glyph advance and font warnings. The PNG API
preserves transparency. Invoice and SDS template parity still needs testing.

### Compose a PDF

```csharp
using Atelier;
using Atelier.Conversion;
using Atelier.Editing;
using Atelier.Export;
using Atelier.Rendering;

var result = PdfConversion.Compose(new PdfComposition
{
    Title = "Shipment approval",
    Watermark = new PdfWatermark { Text = "DRAFT", Rotation = -35, Opacity = 0.2 },
    Sections =
    [
        new PdfSection
        {
            Header = new PdfParagraph("Shipment approval"),
            Footer = new PdfParagraph("Warehouse copy"),
            Blocks =
            [
                new PdfImage(File.ReadAllBytes("logo.png"), width: 120, height: 40),
                new PdfParagraph("Check the shipment before signing.")
                {
                    Format = new PdfParagraphFormat { LeftIndent = 24, FirstLineIndent = -12 },
                },
                new PdfList
                {
                    Levels = [new PdfListLevel { Marker = PdfListMarker.Decimal }],
                    Items =
                    [
                        new PdfListItem(0, new PdfParagraph("Check quantities.")),
                        new PdfListItem(1, new PdfParagraph("Compare each item to the manifest.")),
                    ],
                },
                new PdfTable
                {
                    ColumnCount = 2,
                    ColumnWeights = [3, 1],
                    HeaderRows = 1,
                    Rows =
                    [
                        new PdfTableRow([
                            new PdfTableCell { Blocks = [new PdfParagraph("Item")], Shading = 0xE6ECF2 },
                            new PdfTableCell { Blocks = [new PdfParagraph("Quantity")], Shading = 0xE6ECF2 },
                        ]),
                        new PdfTableRow([
                            new PdfTableCell
                            {
                                Blocks = [new PdfParagraph { Runs = [new PdfTextRun("Part A") { Bold = true }] }],
                                Borders = new PdfCellBorders { Bottom = new PdfCellBorder(0.5) },
                            },
                            new PdfTableCell { Blocks = [new PdfParagraph("12")] },
                        ]),
                    ],
                },
                new PdfSignatureBlock { Caption = new PdfParagraph("Approved by"), FieldName = "Approver" },
            ],
        },
    ],
});

using var pdf = PdfDocument.Open(result.Bytes);
RenderedPage preview = pdf.GetPage(0).Render(new RenderOptions { Dpi = 96 });
pdf.Save("approval.pdf");

using var review = pdf.WithWatermark(new PdfWatermark { Text = "REVIEW", Opacity = 0.15 }, [0]);
review.Save("approval-review.pdf");
```

Composition flows blocks across pages in order. Each section starts a page and can
set its own size, margins, repeating header and footer, and watermark. Images
preserve aspect ratio, and PNGs keep their transparency. Use positive first-line
offsets for first-line indents and negative offsets for hanging indents. List
levels start at zero, and a list can go 32 levels deep. Table cells can contain
paragraphs, lists, images, and one level of nested tables. Use `FieldName` to generate a named unsigned
signature field for a PDF viewer or signing service. A signature block can also
print a signature line and an optional image.

Watermark rectangles use fractions from the top left of the visible page.
`WithWatermark` accepts zero-based page indices and defaults to all pages.
It returns a separate document under the same encryption and signature write
policy as other edits. `Compose` and `WithWatermark` require the matching
updated Atelier native library.

### Margins, table alignment, and Word export

Set `PdfComposition.Margins` for document-wide page margins in points. A
section can override any four edges with its own `PdfThickness`. Set
`PdfTable.ColumnAlignments` to control text and image alignment per column.
A cell can override the alignment of its starting column. A paragraph can
override the alignment it inherits from its cell.

```csharp
var docx = WordExport.ToDocx(composition);
File.WriteAllBytes("approval.docx", docx.Bytes);

var doc = await WordExport.ToDocAsync(composition, absoluteSofficePath);
File.WriteAllBytes("approval.doc", doc.Bytes);
```

Word export uses the composition source. It writes editable paragraphs,
numbered lists, tables, and section geometry. Word paginates the content using
its own layout. PDF signature fields export as printable signature areas,
with a warning in the result. Binary `.doc` export requires an installed copy
of LibreOffice and uses its Word 97–2003 writer. The executable path must be
absolute. [LibreOffice conversion filters](https://help.libreoffice.org/latest/en-US/text/shared/guide/convertfilters.html)

Set `PdfTextRun.Hyperlink` to add a clickable link in the PDF and Word
exports. Embed QR codes with `PdfImage` using a lossless PNG that includes
its quiet zone. The single-page showcase includes both a link and a QR code
for the same example URL.

The [composition showcase](samples/CompositionShowcase/Program.cs) writes the
sample PDF, its Atelier XML source, one PNG per page at 144 DPI, and an
editable DOCX. Pass the optional LibreOffice path to also write DOC.

```text
dotnet run --project dotnet/samples/CompositionShowcase -c Release -- ./showcase-output
dotnet run --project dotnet/samples/CompositionShowcase -c Release -- --single-page ./brief-output
```

### Security and intake

```csharp
using Atelier.Security;

using var locked = PdfSecurity.Open("locked.pdf", "opening-password");
var security = locked.GetSecurity();
var plain = locked.ExportUnencrypted();
var restricted = locked.ExportEncrypted("", "new-owner-password", PdfPermissions.Print);
```

Ordinary exports preserve existing encryption. New encrypted copies use
AES-256 and printable ASCII passwords. An empty opening password allows the
file to open without prompting. A distinct owner password grants full access
when permissions are restricted. Restrictions apply in viewers that honor them.

```csharp
using Atelier.Intake;

var intake = new PdfIntake(trustedAbsoluteAtelierCliPath,
    timeout: TimeSpan.FromSeconds(15), maxConcurrentWorkers: 2);
int pages = await intake.InspectAsync(uploadBytes, cancellationToken);
byte[] preview = await intake.RenderAsync(uploadBytes, 0, cancellationToken);
var converted = await intake.ConvertWordAsync(uploadedOfficeBytes, cancellationToken);
```

The worker rejects PDF encryption before password handling. It refuses
cross-reference repair, attachments, external streams, active content, and
filters outside its allowlist. It caps input at 32 MiB, page count at 2,000,
objects at 50,000, decoded streams at 8 MiB each and 96 MiB total, and previews
at four million pixels. The wrapper limits output, deadlines and concurrent
requests per shared client and terminates overdue workers. On Windows it
assigns a 512 MiB Job Object limit before sending upload bytes. Office intake
omits output hyperlinks and returns warning counts without converter diagnostic
text. Deploy under a restricted account or sandbox for production filesystem
and network isolation. Apply a host memory quota outside Windows.

### Upgrade from 0.2

Add feature imports for extension methods such as `Render`, `Export`, and
`WithTextStamp`. Static creation and merge live on `PdfComposer`. Password
opening lives on `PdfSecurity`, with access facts from `GetSecurity()`.

### Build

Needs stable Rust and .NET 8 or newer.

```text
dotnet/build-native.ps1 -IncludeIntake
dotnet test dotnet -c Release
dotnet pack dotnet/Atelier.Net.sln -c Release -o out
```

The Windows build selects `x86_64-pc-windows-msvc` and records the Git
revision and working-tree status, ABI major, toolchain, Cargo.lock and binary
SHA-256 hashes, and native dependency trees. Core carries the provenance
manifest. Use `-RequireClean` for a pinned build. The managed wrapper checks
ABI 1 and resolves the binary from the matching runtime folder or beside
the application. Windows x64 is the production RID covered by this build.

For local Linux or macOS builds use `dotnet/build-native.sh`. Set
`ATELIER_INTAKE_TEST_WORKER` to the absolute path of the built CLI to run the
managed worker integration test. Set `ATELIER_INTAKE_STALL_WORKER` to the
absolute path of the executable built from `dotnet/tests/stall-worker.rs`
to also exercise timeout cleanup. The C# bindings under
`Atelier.Net.Core/Interop` are generated from `crates/atelier-ffi/src/lib.rs`.
