using System.IO.Compression;
using System.Xml.Linq;
using Atelier.Conversion;
using Atelier.Rendering;

namespace Atelier.Tests;

public class WordExportTests
{
    private static readonly XNamespace W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    private static readonly XNamespace V = "urn:schemas-microsoft-com:vml";

    private static PdfComposition Composition() => new()
    {
        Margins = new(30, 40, 30, 40),
        Watermark = new() { Text = "DRAFT", Rotation = -30 },
        Sections =
        [
            new()
            {
                Width = 300, Height = 300,
                Blocks =
                [
                    new PdfTable
                    {
                        ColumnCount = 3,
                        ColumnAlignments = [PdfAlignment.Left, PdfAlignment.Center, PdfAlignment.Right],
                        HeaderRows = 1,
                        Rows = [new([
                            new() { Blocks = [Tagged("Left")], Shading = 0xCFE0FF },
                            new() { Blocks = [Tagged("Center")] },
                            new() { Blocks = [Tagged("Right")], Borders = new() { Bottom = new(2, 0x004080) } },
                        ])],
                    },
                    new PdfList
                    {
                        Levels = [new() { Marker = PdfListMarker.Decimal, Start = 3 }],
                        Items = Enumerable.Range(0, 32)
                            .Select(i => new PdfListItem(i, new PdfParagraph($"Level {i}"))).ToArray(),
                        LevelIndent = 5,
                    },
                    new PdfSignatureBlock { Width = 100, Caption = new("Approver"), FieldName = "Approver" },
                ],
            },
            new() { Margins = new(48), SuppressWatermark = true, Blocks = [new PdfParagraph("Appendix")] },
        ],
    };

    [Fact]
    public void ExportsEditableSectionsTablesListsWatermarksAndSignatureLines()
    {
        var result = WordExport.ToDocx(Composition());
        using var zip = new ZipArchive(new MemoryStream(result.Bytes));
        var doc = Read(zip, "word/document.xml");
        var pageMargins = doc.Descendants(W + "pgMar").Select(m => m.Attribute(W + "left")!.Value).ToArray();
        Assert.Equal(["800", "960"], pageMargins);
        Assert.Equal(["left", "center", "right"], doc.Descendants(W + "jc").Select(j => j.Attribute(W + "val")!.Value));
        Assert.Equal(32, doc.Descendants(W + "numPr").Count());
        Assert.Single(doc.Descendants(W + "tblHeader"));
        Assert.Contains(doc.Descendants(W + "shd"), node => (string?)node.Attribute(W + "fill") == "CFE0FF");
        Assert.Contains(doc.Descendants(W + "bottom"), node => (string?)node.Attribute(W + "color") == "004080");
        Assert.Single(doc.Descendants(W + "pBdr"));
        Assert.Single(Read(zip, "word/header1.xml").Descendants(V + "textpath"));
        Assert.Empty(Read(zip, "word/header2.xml").Descendants(V + "textpath"));
        Assert.Single(result.Warnings);
    }

    [Fact]
    public void PreservesExplicitTableGeometryInTheWordGrid()
    {
        var table = new PdfTable
        {
            ColumnCount = 2,
            ColumnWidths = [120, 60],
            Indent = 15,
            HeaderRows = 1,
            Rows =
            [
                new([new() { VerticalAlignment = PdfVerticalAlignment.Middle }, new()])
                    { Height = 25, HeightRule = PdfRowHeightRule.Exactly },
                new([new(), new() { VerticalAlignment = PdfVerticalAlignment.Bottom }])
                    { Height = 36, HeightRule = PdfRowHeightRule.AtLeast, KeepTogether = true },
            ],
        };
        var source = new AtelierDocument { Sections = [new() { Blocks = [table] }] };
        using var zip = new ZipArchive(new MemoryStream(source.ToDocx().Bytes));
        var doc = Read(zip, "word/document.xml");
        Assert.Equal(["2400", "1200"], doc.Descendants(W + "gridCol").Select(x => (string?)x.Attribute(W + "w")));
        Assert.Equal("3600", (string?)Assert.Single(doc.Descendants(W + "tblW")).Attribute(W + "w"));
        Assert.Equal("300", (string?)Assert.Single(doc.Descendants(W + "tblInd")).Attribute(W + "w"));
        Assert.Equal([("500", "exact"), ("720", "atLeast")], doc.Descendants(W + "trHeight")
            .Select(x => ((string?)x.Attribute(W + "val"), (string?)x.Attribute(W + "hRule"))));
        Assert.Equal(["center", "bottom"], doc.Descendants(W + "vAlign").Select(x => (string?)x.Attribute(W + "val")));
        Assert.Equal(2, doc.Descendants(W + "cantSplit").Count());
    }

    [Fact]
    public void ExportsCanvasBlocksAsInlineWordImages()
    {
        var composition = new PdfComposition
        {
            Sections =
            [
                new()
                {
                    Width = 300,
                    Height = 200,
                    Margins = new(20),
                    Blocks =
                    [
                        new PdfCanvas
                        {
                            Width = 120,
                            Height = 80,
                            Alignment = PdfAlignment.Center,
                            Operations =
                            [
                                new PdfCanvasRectangle { Width = 120, Height = 80, Fill = 0xFFEECC },
                                new PdfCanvasText
                                {
                                    X = 60,
                                    Y = 40,
                                    Text = "Canvas",
                                    Align = PdfAlignment.Center,
                                    Baseline = PdfCanvasBaseline.Baseline,
                                },
                            ],
                        },
                    ],
                },
            ],
        };
        using var package = new ZipArchive(new MemoryStream(WordExport.ToDocx(composition).Bytes));
        var xml = Read(package, "word/document.xml");
        Assert.Single(xml.Descendants(W + "drawing"));
        Assert.Contains(package.Entries, entry => entry.FullName.StartsWith("word/media/image") && entry.FullName.EndsWith(".png"));
    }

    [Fact]
    public void RendersColumnAlignmentsWithInheritedMargins()
    {
        var result = PdfConversion.Compose(Composition());
        using var pdf = PdfDocument.Open(result.Bytes);
        var page = pdf.GetPage(0).Render(new RenderOptions { Dpi = 72, Format = PdfPixelFormat.Rgba8 });
        Assert.Equal(300, page.Width);
        Assert.Equal(300, page.Height);
        var highlights = new List<int>();
        for (int y = 32; y < 50; y++)
        for (int x = 0; x < page.Width; x++)
        {
            int offset = y * page.Stride + x * 4;
            if (page.Pixels[offset] == 255 && page.Pixels[offset + 1] == 230 && page.Pixels[offset + 2] == 0)
                highlights.Add(x);
        }
        Assert.Contains(highlights, x => x >= 44 && x < 57);
        Assert.Contains(highlights, x => x >= 133 && x < 145);
        Assert.Contains(highlights, x => x >= 245 && x < 256);
        Assert.DoesNotContain(highlights, x => x < 40 || x >= 260);
    }

    [Fact]
    public void ExportsRowSpansAsOneFlatEditableTable()
    {
        var composition = new PdfComposition
        {
            Sections = [new()
            {
                Blocks = [new PdfTable
                {
                    ColumnCount = 2,
                    Rows =
                    [
                        new([new() { Blocks = [new PdfParagraph("Actual")] },
                            new() { RowSpan = 2, Shading = 0xCFE0FF, Blocks = [new PdfParagraph("Chart")] }]),
                        new([new() { Blocks = [new PdfParagraph("62")] }]),
                    ],
                }],
            }],
        };
        using var package = new ZipArchive(new MemoryStream(WordExport.ToDocx(composition).Bytes));
        var xml = Read(package, "word/document.xml");
        Assert.Single(xml.Descendants(W + "tbl"));
        Assert.Equal([2, 2], xml.Descendants(W + "tr").Select(row => row.Elements(W + "tc").Count()));
        Assert.Equal(["restart", "continue"], xml.Descendants(W + "vMerge").Select(m => m.Attribute(W + "val")!.Value));
        using var pdf = PdfDocument.Open(PdfConversion.Compose(composition).Bytes);
        Assert.Equal(1, pdf.PageCount);
        var bitmap = pdf.GetPage(0).Render(new RenderOptions { Dpi = 72, Format = PdfPixelFormat.Rgba8 });
        int offset = 108 * bitmap.Stride + 400 * 4;
        Assert.Equal(new byte[] { 0xCF, 0xE0, 0xFF, 0xFF }, bitmap.Pixels.AsSpan(offset, 4).ToArray());
    }

    [Fact]
    public void PreservesTablePaddingAndHyperlinkTargets()
    {
        const string destination = "https://example.com/brief?section=1&mode=print";
        var composition = new PdfComposition
        {
            Sections = [new()
            {
                Blocks = [new PdfTable
                {
                    ColumnCount = 1,
                    Rows = [new([new()
                    {
                        Padding = new(8, 16, 6, 12),
                        Blocks = [new PdfParagraph { Runs = [new("Read the brief") { Hyperlink = destination }] }],
                    }])],
                }],
            }],
        };
        using var package = new ZipArchive(new MemoryStream(WordExport.ToDocx(composition).Bytes));
        var xml = Read(package, "word/document.xml");
        var paragraphs = xml.Descendants(W + "pPr").ToArray();
        Assert.Equal("160", paragraphs[0].Element(W + "spacing")?.Attribute(W + "line")?.Value);
        Assert.Equal("320", paragraphs[1].Element(W + "ind")?.Attribute(W + "left")?.Value);
        Assert.Equal("120", paragraphs[2].Element(W + "spacing")?.Attribute(W + "line")?.Value);
        Assert.Single(xml.Descendants(W + "hyperlink"));
        var rels = Read(package, "word/_rels/document.xml.rels");
        Assert.Contains(rels.Root!.Elements(), rel =>
            (string?)rel.Attribute("TargetMode") == "External" && (string?)rel.Attribute("Target") == destination);
        var pdf = PdfConversion.Compose(composition);
        Assert.Contains(destination, System.Text.Encoding.Latin1.GetString(pdf.Bytes));
    }

    [Fact]
    public async Task ExportsBinaryWordWhenLibreOfficeIsAvailable()
    {
        var executable = Environment.GetEnvironmentVariable("ATELIER_TEST_SOFFICE");
        if (string.IsNullOrEmpty(executable))
            return;
        var result = await WordExport.ToDocAsync(Composition(), executable);
        Assert.Equal(new byte[] { 0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1 }, result.Bytes[..8]);
        using var reopened = PdfDocument.Open(PdfConversion.FromWord(result.Bytes).Bytes);
        Assert.True(reopened.PageCount >= 2);
    }

    private static PdfParagraph Tagged(string text) => new()
    {
        Runs = [new(text) { Highlight = 0xFFE600 }],
        Format = new() { SpaceAfter = 0 },
    };

    private static XDocument Read(ZipArchive zip, string path)
    {
        using var entry = zip.GetEntry(path)!.Open();
        return XDocument.Load(entry);
    }
}
