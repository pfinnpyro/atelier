using Atelier;
using Atelier.Conversion;
using Atelier.Editing;
using Atelier.Export;
using Atelier.Rendering;

var png = Convert.FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAHUlEQVR4AQESAO3/AAAAAAD/AAD/AAAAAAD/AAD/G/YD/fRG0+8AAAAASUVORK5CYII=");
var chart = PdfConversion.FromPng(png, 792, 612, 72, 60, 200, 200, "Production KPI chart");
using var blank = PdfComposer.Create();
using var packet = PdfDocument.Open(PdfComposer.MergeBytes(blank.Export(), chart.Bytes));
if (packet.PageCount != 2 || packet.Pages[1].Width != 792 || packet.Pages[1].Height != 612)
    throw new InvalidOperationException("Unexpected chart geometry after merging the packed-library output.");
var image = packet.GetPage(1).Render(new RenderOptions { Dpi = 72, Format = PdfPixelFormat.Rgba8 });
var pixel = image.Pixels.AsSpan(90 * image.Stride + 240 * 4, 4);
if (!pixel.SequenceEqual(new byte[] { 255, 0, 0, 255 }))
    throw new InvalidOperationException("The packaged renderer did not draw the merged PNG.");
