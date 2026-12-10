using System.Buffers.Binary;
using System.IO.Compression;
using System.Text;
using System.Text.Json;
using Atelier.Conversion;
using Atelier.Rendering;

namespace Atelier.Tests;

public class AtelierDocumentTests
{
    [Fact]
    public void SourceFormatsPreserveDocumentAndProduceTheSameLayout()
    {
        const string label = "  Revision & approval\r\n\tCafé  ";
        var image = Convert.FromBase64String(
            "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAHUlEQVR4AQESAO3/AAAAAAD/AAD/AAAAAAD/AAD/G/YD/fRG0+8AAAAASUVORK5CYII=");
        var source = new AtelierDocument
        {
            Title = "Approval",
            Margins = new(24, 30, 36, 42),
            Sections =
            [
                new()
                {
                    Width = 240, Height = 170,
                    Blocks =
                    [
                        new PdfParagraph(label),
                        new PdfTable
                        {
                            ColumnCount = 1,
                            HeaderRows = 1,
                            Rows = [new([new() { Blocks = [new PdfParagraph("Item")] }])],
                        },
                    ],
                    Frames =
                    [
                        new()
                        {
                            Coordinates = PdfFrameCoordinates.ContentFraction,
                            X = 0.5, Y = 0.5, Width = 0.5, Height = 0.5, Fill = 0x00FF00,
                        },
                    ],
                },
                new()
                {
                    Width = 200, Height = 140, MarginOverride = new(20),
                    Blocks =
                    [
                        new PdfCanvas
                        {
                            Width = 40, Height = 40,
                            Operations = [new PdfCanvasRectangle { Width = 40, Height = 40, Fill = 0x0000FF }],
                        },
                        new PdfImage(image, 10, 10),
                    ],
                },
            ],
        };

        byte[] json = AtelierDocumentFormat.ToJson(source);
        using var xml = new MemoryStream(AtelierDocumentFormat.ToXml(source));
        foreach (var restored in new[] { AtelierDocumentFormat.FromJson(json), AtelierDocumentFormat.FromXml(xml) })
        {
            Assert.Equal(json, AtelierDocumentFormat.ToJson(restored));
            Assert.Equal(label, Assert.IsType<PdfParagraph>(restored.Sections[0].Blocks[0]).Runs[0].Text);
            Assert.Null(restored.Sections[0].MarginOverride);
            Assert.Equal(new PdfThickness(20), restored.Sections[1].MarginOverride);

            var result = restored.ToPdf();
            Assert.Equal(2, result.PageCount);
            using var pdf = result.OpenPdf();
            Assert.False(pdf.WasRepaired);
            Assert.Equal(result.PageCount, pdf.PageCount);
            var page = pdf.GetPage(0);
            var bitmap = page.Render(new RenderOptions { Dpi = 72, Format = PdfPixelFormat.Rgba8 });
            int expectedFramePixel = 90 * bitmap.Stride + 120 * 4;
            Assert.Equal(new byte[] { 0, 255, 0, 255 }, bitmap.Pixels[expectedFramePixel..(expectedFramePixel + 4)]);

            var png = page.RenderPng(72);
            Assert.Equal(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }, png[..8]);
            Assert.Equal(bitmap.Width, BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(16, 4)));
            Assert.Equal(bitmap.Height, BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(20, 4)));
        }
    }

    [Fact]
    public void WordExportUsesAtelierBannersPageFieldsAndLineSpacing()
    {
        var model = new AtelierDocument
        {
            Sections =
            [
                new()
                {
                    HeaderDistance = 30,
                    Headers = new() { Default = [new PdfParagraph("Invoice")], EvenPages = [] },
                    Footer = new() { Runs = [PdfTextRun.PageNumber(), new(" / "), PdfTextRun.PageCount()] },
                    Frames = [new() { X = 10, Y = 10, Width = 10, Height = 10, Fill = 0 }],
                    Blocks =
                    [
                        new PdfParagraph("Terms")
                        {
                            Format = new() { LineSpacing = 15, LineSpacingRule = PdfLineSpacingRule.Exactly },
                        },
                    ],
                },
            ],
        };

        var docx = model.ToDocx();
        Assert.Contains(docx.Warnings, message => message.Contains("Positioned frames"));
        Assert.Contains(docx.Warnings, message => message.Contains("even-page"));
        using var archive = new ZipArchive(new MemoryStream(docx.Bytes));
        Assert.Contains("Invoice", Read("word/header1.xml"));
        Assert.Contains("w:instr=\"PAGE\"", Read("word/footer1.xml"));
        Assert.Contains("w:instr=\"NUMPAGES\"", Read("word/footer1.xml"));
        string body = Read("word/document.xml");
        Assert.Contains("w:line=\"300\"", body);
        Assert.Contains("w:lineRule=\"exact\"", body);
        Assert.Contains("w:header=\"600\"", body);

        string Read(string part)
        {
            using var reader = new StreamReader(archive.GetEntry(part)!.Open());
            return reader.ReadToEnd();
        }
    }

    [Fact]
    public void SourceFormatRejectsAnUnsupportedVersion()
    {
        var json = Encoding.UTF8.GetBytes("""{"schemaVersion":2,"document":{}}""");
        Assert.Throws<InvalidDataException>(() => AtelierDocumentFormat.FromJson(json));
    }

    [Fact]
    public void SourceFormatRejectsUnknownLayoutSettings()
    {
        var json = Encoding.UTF8.GetBytes("""{"schemaVersion":1,"document":{"sections":[{"widh":300}]}}""");
        Assert.Throws<JsonException>(() => AtelierDocumentFormat.FromJson(json));
    }
}
