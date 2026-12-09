using Atelier;
using Atelier.Conversion;
using Atelier.Export;
using Atelier.Rendering;

bool singlePage = args.Length > 0 && args[0] == "--single-page";
if (singlePage)
    args = args[1..];
if (args.Length is 0 or > 2)
{
    Console.Error.WriteLine("Usage: CompositionShowcase [--single-page] <output-directory> [absolute-soffice-path]");
    return 1;
}
string output = Path.GetFullPath(args[0]);
Directory.CreateDirectory(output);
var composition = singlePage ? OnePage.Create() : Showcase.Create();
string name = singlePage ? "weekly-operations-brief" : "composition-showcase";
var result = PdfConversion.Compose(composition);
using var document = PdfDocument.Open(result.Bytes);
if (singlePage && document.PageCount != 1)
    throw new InvalidOperationException($"The layout proof produced {document.PageCount} pages.");
document.Save(Path.Combine(output, name + ".pdf"));
for (int index = 0; index < document.PageCount; index++)
{
    var page = document.GetPage(index).Render(new RenderOptions { Dpi = 144, Format = PdfPixelFormat.Rgba8 });
    File.WriteAllBytes(Path.Combine(output, $"page-{index + 1:D2}.png"),
        Png.Encode(page.Width, page.Height, page.Stride, page.Pixels));
}
var docx = WordExport.ToDocx(composition);
File.WriteAllBytes(Path.Combine(output, name + ".docx"), docx.Bytes);
if (args.Length == 2)
{
    var doc = await WordExport.ToDocAsync(composition, args[1]);
    File.WriteAllBytes(Path.Combine(output, name + ".doc"), doc.Bytes);
    foreach (var warning in doc.Warnings)
        Console.WriteLine(warning);
}
foreach (var warning in result.Warnings.Concat(docx.Warnings).Distinct())
    Console.WriteLine(warning);
Console.WriteLine($"Rendered {document.PageCount} pages to {output}");
return 0;
