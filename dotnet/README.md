# Atelier.Net

The .NET wrapper for Atelier's native PDF engine. Choose individual NuGet
packages or use `Atelier.Net` for all of them.

| Package | Namespace | API |
| --- | --- | --- |
| `Atelier.Net.Core` | `Atelier` | Open PDFs, inspect document facts and page geometry |
| `Atelier.Net.Rendering` | `Atelier.Rendering` | Render pages to bitmaps or caller-owned buffers |
| `Atelier.Net.Editing` | `Atelier.Editing` | Create blank pages, merge, append, stamp, and draw clipped overlays |
| `Atelier.Net.Drawing` | `Atelier.Drawing` | Shared contracts for positioned drawing and review |
| `Atelier.Net.Export` | `Atelier.Export` | Export current PDF bytes to memory, streams, or files |
| `Atelier.Net.Security` | `Atelier.Security` | Open with passwords, inspect permissions, export with or without encryption |
| `Atelier.Net.Conversion` | `Atelier.Conversion` | Convert Word-family files and create PDF charts and reports |
| `Atelier.Net.Intake` | `Atelier.Intake` | Inspect and render uploads in a separate Atelier CLI process |

Core supplies a single shared native engine for rendering, editing, export,
security, and conversion. Editing and Intake share the lightweight Drawing
contracts. Intake uses a separate CLI executable and has no dependency on
the managed Core or native DLL.
The Windows x64 build includes the native DLL as a NuGet runtime asset.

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

### Draw review marks into page content

```csharp
using Atelier.Drawing;
using Atelier.Intake;

var marks = new[]
{
    new PdfReviewPage(0, new PdfDrawing(612, 792,
    [
        new PdfTextBox([72, 80, 220, 72], "APPROVED\nReviewed by the quality team")
        {
            Bold = true,
            Color = 0x172239,
            Border = 0x284638,
            Fill = 0xEDF5EF,
        },
    ])),
};

byte[] result = await intake.ApplyReviewAsync(sourceBytes, marks, manifestBytes, cancellationToken);
```

Coordinates are in points from the top left of the **displayed crop**, with
rotation already accounted for. Get the displayed page width and height from
`InspectReviewPagesAsync` without opening the upload in-process. The commands support measured, selectable text with embedded
fonts, separate text, border and fill colors, clipped polylines and polygons,
and positioned PNGs. Text that cannot fit its box is rejected. A source page
takes one drawing with its commands in painting order. A manifest can contain
multiple pages. `PdfComposer.Draw` creates a new, precisely sized page using
the same commands, and `ApplyReview` provides an in-process version for
trusted documents.

Worker review uses the same intake limits and rejects encrypted sources or
manifests before decryption. Signed sources and manifests are rejected. The
source, commands and manifest share the 32 MiB request cap. The worker returns
completed PDF bytes only when the whole operation succeeds. Wait for success
before committing a document version and its audit event in the same pyroERP
transaction. The wrapper has no database or audit side effects.

### Word conversion and generated reports

```csharp
using Atelier.Conversion;

var converted = PdfConversion.FromWord(File.ReadAllBytes("report.docx"));
File.WriteAllBytes("report.pdf", converted.Bytes);
foreach (var warning in converted.Warnings)
    Console.WriteLine(warning);

var chart = PdfConversion.FromPng(File.ReadAllBytes("production.png"),
    792, 612, x: 36, y: 36, imageWidth: 720, imageHeight: 540,
    title: "Production KPI chart");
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

### pyroERP compatibility harness

The supplied `AtelierSourceDir` reference can still point to
`dotnet/src/Atelier.Net/Atelier.Net.csproj`. Add `using Atelier.Rendering;`
for `GetPage(...).Render(...)`. A rendering-only harness can reference
`dotnet/src/Atelier.Net.Rendering/Atelier.Net.Rendering.csproj` or the
Rendering package. Build its native DLL first and use a separate build output
directory if the running API owns the usual one.

The shipment packing list and trace record remain the first cutover candidate
for `PdfComposer.MergeBytes`. The tests use synthetic fixtures. Actual pyroERP
packets, production template parity, and CUI deployment approval remain pending.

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
