using System.Text;
using Atelier.Conversion;
using Atelier.Rendering;

namespace Atelier.Tests;

public class AtelierConversionEngineTests
{
    [Fact]
    public void ConvertsBetweenSourceFormatsThroughTheSameDocument()
    {
        var engine = AtelierConversionEngine.Default;
        var source = new AtelierDocument
        {
            Metadata = new() { Title = "Equipment inspection", Revision = "B" },
            Sections = [new() { Blocks = [new PdfCheckbox { FieldName = "Inspected", Checked = true }] }],
        };

        var json = engine.Export("json", source);
        var xml = engine.Convert(".JSON", json.Bytes, ".xml");
        var restored = engine.Convert("xml", xml.Bytes, "json");
        Assert.Equal("application/xml", xml.ContentType);
        Assert.Equal(json.Bytes, restored.Bytes);

        var pdf = engine.Convert("xml", xml.Bytes, "pdf");
        Assert.Equal("application/pdf", pdf.ContentType);
        Assert.Contains("/FT /Btn", Encoding.Latin1.GetString(pdf.Bytes));
    }

    [Fact]
    public void RegistersAnImportWithoutReplacingTheBuiltInExport()
    {
        var engine = new AtelierConversionEngine([new TextAsDocument("docx")]);
        Assert.Equal(AtelierFormatCapabilities.Import | AtelierFormatCapabilities.Export, engine.GetCapabilities(".DOCX"));
        Assert.Equal(AtelierFormatCapabilities.Export, AtelierConversionEngine.Default.GetCapabilities("docx"));

        var result = engine.Convert("docx", "Text imported by an extension contract"u8.ToArray(), "docx");
        Assert.Equal("application/vnd.openxmlformats-officedocument.wordprocessingml.document", result.ContentType);
        Assert.Equal(["Imported by the test contract."], result.Warnings);
        Assert.True(result.Bytes.AsSpan().StartsWith("PK"u8));
    }

    [Fact]
    public void RejectsUnsupportedDirectionsAndDuplicateExtensions()
    {
        var engine = AtelierConversionEngine.Default;
        Assert.Throws<NotSupportedException>(() => engine.Import("pdf", ReadOnlyMemory<byte>.Empty));
        Assert.Throws<NotSupportedException>(() => engine.Convert("json", ReadOnlyMemory<byte>.Empty, "unknown"));
        Assert.Throws<ArgumentException>(() =>
            new AtelierConversionEngine([new TextAsDocument("txt"), new TextAsDocument(".TXT")]));
    }

    [Fact]
    public void ConvertsAnImageThroughAtelierAndPreservesItsTransparency()
    {
        byte[] png = Convert.FromBase64String(
            "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAHUlEQVR4AQESAO3/AAAAAAD/AAD/AAAAAAD/AAD/G/YD/fRG0+8AAAAASUVORK5CYII=");
        var engine = AtelierConversionEngine.Default;
        var imported = engine.Import("png", png);
        var canvas = Assert.IsType<PdfCanvas>(Assert.Single(Assert.Single(imported.Document.Sections).Blocks));
        Assert.Equal(png, Assert.IsType<PdfCanvasImage>(Assert.Single(canvas.Operations)).Data);

        var result = engine.Convert("png", png, "pdf");
        using var pdf = PdfDocument.Open(result.Bytes);
        var rendered = pdf.GetPage(0).Render(new() { Dpi = 144, Format = PdfPixelFormat.Rgba8, BackgroundArgb = 0 });
        Assert.Equal(0, rendered.Pixels[3]);
        Assert.Contains(rendered.Pixels.Where((_, i) => i % 4 == 3), alpha => alpha > 0);
        Assert.Equal("image/png", engine.Export("png", imported.Document).ContentType);
    }

    [Fact]
    public void WritesAndReadsPngPrintResolution()
    {
        var engine = AtelierConversionEngine.Default;
        var document = new AtelierDocument
        {
            Margins = new(0),
            Sections = [new() { Width = 144, Height = 72 }],
        };
        var png = engine.Export("png", document).Bytes;
        Assert.Equal(192, PdfImageInfo.Probe(png).Width);
        Assert.Equal(96, PdfImageInfo.Probe(png).Height);
        var section = Assert.Single(engine.Import("png", png).Document.Sections);
        var image = Assert.IsType<PdfCanvasImage>(Assert.Single(
            Assert.IsType<PdfCanvas>(Assert.Single(section.Blocks)).Operations));
        // PNG stores whole pixels per metre, so 96 DPI rounds to 3780 px/m.
        Assert.InRange(image.Width, 143.98, 144.02);
        Assert.InRange(image.Height, 71.98, 72.02);
    }

    private sealed class TextAsDocument(string extension) : IAtelierFormatContract
    {
        public string Extension => extension;
        public AtelierFormatCapabilities Capabilities => AtelierFormatCapabilities.Import;

        public AtelierImportResult Import(ReadOnlyMemory<byte> source) => new(
            new AtelierDocument
            {
                Sections = [new() { Blocks = [new PdfParagraph(Encoding.UTF8.GetString(source.Span))] }],
            },
            ["Imported by the test contract."]);
    }
}
