using Atelier.Conversion;
using Atelier.Editing;
using Atelier.Export;
using Atelier.Rendering;
using Atelier.Security;

namespace Atelier.Tests;

public class PdfCompositionTests
{
    // Transparent 2x2 PNG with only its bottom right pixel opaque red.
    private static readonly byte[] Image = Convert.FromBase64String(
        "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAHUlEQVR4AQESAO3/AAAAAAD/AAD/AAAAAAD/AAD/G/YD/fRG0+8AAAAASUVORK5CYII=");

    private static readonly RenderOptions Pixels = new() { Dpi = 72, Format = PdfPixelFormat.Rgba8 };

    [Fact]
    public void ComposesAndRendersDeepListsRichTablesAndSignatureBlocks()
    {
        var list = new PdfList
        {
            Levels = [new() { Marker = PdfListMarker.Decimal, Start = 98 }, new() { Marker = PdfListMarker.LowerRoman }],
            Items = Enumerable.Range(0, 32).Select(level => new PdfListItem(level, new PdfParagraph
            {
                Runs = [new($"Level {level + 1}"), new(" with continuation text") { Italic = true }],
                Format = new() { LeftIndent = 8, FirstLineIndent = level % 2 == 0 ? -5 : 5 },
            })).ToArray(),
        };
        var header = new PdfTableRow([new()
        {
            ColumnSpan = 2, Shading = 0xC0E0FF,
            Blocks = [new PdfParagraph("Repeating table heading")],
        }]);
        var table = new PdfTable
        {
            ColumnCount = 2,
            ColumnWeights = [2, 1],
            HeaderRows = 1,
            Rows = [header, .. Enumerable.Range(0, 26).Select(i => new PdfTableRow(
            [
                new()
                {
                    Blocks = [new PdfParagraph { Runs = [new($"Row {i + 1}") { Bold = true, Highlight = 0xFFFF00 }] }],
                    Borders = new() { Bottom = new(2, 0x008000) },
                },
                new() { Blocks = [new PdfImage(Image, 18, 18)] },
            ]))],
        };
        var composed = PdfConversion.Compose(new()
        {
            Title = "Composition integration",
            Sections =
            [
                new()
                {
                    Height = 410, Margins = new(36),
                    Header = new("Report header"), Footer = new("Report footer"),
                    Blocks =
                    [
                        list, table,
                        new PdfSignatureBlock { Caption = new("Printed name"), Image = new(Image, 28, 28) },
                        new PdfSignatureBlock { Caption = new("Approval"), FieldName = "Approver" },
                    ],
                },
            ],
        });

        using var doc = PdfDocument.Open(composed.Bytes);
        Assert.Equal(composed.PageCount, doc.PageCount);
        Assert.True(doc.PageCount >= 4);
        var body = Enumerable.Range(0, doc.PageCount).Select(i => doc.GetPage(i).Render(Pixels)).ToArray();
        Assert.True(body.Count(page => HasColor(page, 0xC0, 0xE0, 0xFF)) >= 2);
        Assert.Contains(body, page => HasColor(page, 255, 255, 0));
        Assert.Contains(body, page => HasColor(page, 0, 128, 0));
        Assert.Contains(body, page => HasColor(page, 255, 0, 0));
        byte[] exported = doc.Export();
        Assert.Contains("/FT /Sig", System.Text.Encoding.Latin1.GetString(exported));
        using var reopened = PdfDocument.Open(exported);
        Assert.Equal(body[^1].Pixels, reopened.GetPage(reopened.PageCount - 1).Render(Pixels).Pixels);
    }

    [Fact]
    public void FlowingImageFitsItsBoxAndKeepsTransparency()
    {
        var composed = PdfConversion.Compose(new()
        {
            Sections = [new() { Width = 180, Height = 180, Margins = new(20), Blocks = [new PdfImage(Image, 80, 40)] }],
        });
        using var doc = PdfDocument.Open(composed.Bytes);
        var page = doc.GetPage(0).Render(new RenderOptions { Dpi = 72, BackgroundArgb = 0, Format = PdfPixelFormat.Rgba8 });
        Assert.Equal(0, Pixel(page, 30, 30)[3]);
        Assert.Equal(new byte[] { 255, 0, 0, 255 }, Pixel(page, 55, 55));
        Assert.Equal(0, Pixel(page, 65, 55)[3]);
    }

    [Fact]
    public void WatermarksSelectedRotatedPagesAndRespectsLayerAndOpacity()
    {
        byte[] original = SamplePdf.TwoPages(cropped: true);
        using var source = PdfDocument.Open(original);
        var mark = new PdfWatermark { Image = Image, Bounds = new(.25, .25, .5, .5), Opacity = .5 };
        using var stamped = source.WithWatermark(mark, [1, 1]);
        Assert.Equal(original, source.Export());
        Assert.Equal(source.GetPage(0).Render(Pixels).Pixels, stamped.GetPage(0).Render(Pixels).Pixels);
        var rotated = stamped.GetPage(1).Render(Pixels);
        Assert.Equal((120, 190), (rotated.Width, rotated.Height));
        Assert.Equal(new byte[] { 255, 255, 255, 255 }, Pixel(rotated, 45, 80));
        var red = Pixel(rotated, 75, 110);
        Assert.Equal(255, red[0]);
        Assert.InRange(red[1], 125, 130);
        Assert.Equal(red[1], red[2]);

        using var blank = PdfComposer.Create(100, 100);
        using var blue = blank.WithClippedOverlay(0, new(0, 0, 100, 100), [0, 0, 100, 0, 100, 100, 0, 100], 0x0000FF);
        using var behind = blue.WithWatermark(new() { Image = Image, Foreground = false });
        using var above = blue.WithWatermark(new() { Image = Image, Opacity = .5 });
        Assert.Equal(blue.GetPage(0).Render(Pixels).Pixels, behind.GetPage(0).Render(Pixels).Pixels);
        var blend = Pixel(above.GetPage(0).Render(Pixels), 60, 60);
        Assert.InRange(blend[0], 125, 130);
        Assert.Equal(0, blend[1]);
        Assert.InRange(blend[2], 125, 130);
    }

    [Fact]
    public void ComposesSectionWatermarkOverridesAndPreservesEncryptionOnExistingFiles()
    {
        var composed = PdfConversion.Compose(new()
        {
            Watermark = new() { Text = "DRAFT", Rotation = -30, Color = 0x000000, Opacity = 1 },
            Sections =
            [
                new() { Width = 180, Height = 180 },
                new() { Width = 180, Height = 180, Watermark = new() { Image = Image, Opacity = 1 } },
                new() { Width = 180, Height = 180, SuppressWatermark = true },
            ],
        });
        using var doc = PdfDocument.Open(composed.Bytes);
        Assert.True(HasColor(doc.GetPage(0).Render(Pixels), 0, 0, 0));
        Assert.True(HasColor(doc.GetPage(1).Render(Pixels), 255, 0, 0));
        Assert.All(doc.GetPage(2).Render(Pixels).Pixels, value => Assert.Equal(255, value));

        var bytes = doc.ExportEncrypted("reader", "owner", PdfPermissions.Print);
        using var reader = PdfSecurity.Open(bytes, "reader");
        Assert.Equal(AtelierError.Unsupported,
            Assert.Throws<AtelierException>(() => reader.WithWatermark(new() { Text = "REJECT" })).Error);
        using var owner = PdfSecurity.Open(bytes, "owner");
        using var marked = owner.WithWatermark(new() { Image = Image, Opacity = 1 }, [2]);
        using var reopened = PdfSecurity.Open(marked.Export(), "reader");
        Assert.True(reopened.IsEncrypted);
        Assert.True(HasColor(reopened.GetPage(2).Render(Pixels), 255, 0, 0));
    }

    [Fact]
    public void ReportsInvalidBlocksAtTheirLocation()
    {
        var badImage = Assert.Throws<AtelierException>(() => ComposeBlock(new PdfImage([1, 2], 10, 10)));
        Assert.Contains("section 1, block 1", badImage.Message);
        Assert.Throws<AtelierException>(() => ComposeBlock(new PdfList { Items = [new(1, new("Bad level"))] }));
        Assert.Throws<AtelierException>(() => ComposeBlock(new PdfTable
        {
            ColumnCount = 1, Rows = [new([new() { ColumnSpan = 2 }])],
        }));
        Assert.Throws<AtelierException>(() => ComposeBlock(new PdfSignatureBlock { Height = 1000 }));
        Assert.Throws<AtelierException>(() => ComposeBlock(new PdfParagraph("Too narrow")
        {
            Format = new() { RightIndent = 467 },
        }));
        Assert.Throws<AtelierException>(() => PdfConversion.Compose(new()
        {
            Sections = [new() { Blocks = [new PdfSignatureBlock { FieldName = "Same" }, new PdfSignatureBlock { FieldName = "Same" }] }],
        }));
    }

    private static PdfConversionResult ComposeBlock(PdfBlock block) =>
        PdfConversion.Compose(new() { Sections = [new() { Blocks = [block] }] });

    private static byte[] Pixel(RenderedPage page, int x, int y) =>
        page.Pixels.AsSpan(y * page.Stride + x * 4, 4).ToArray();

    private static bool HasColor(RenderedPage page, byte r, byte g, byte b)
    {
        for (int i = 0; i < page.Pixels.Length; i += 4)
        {
            if (page.Pixels[i] == r && page.Pixels[i + 1] == g && page.Pixels[i + 2] == b)
                return true;
        }
        return false;
    }
}
