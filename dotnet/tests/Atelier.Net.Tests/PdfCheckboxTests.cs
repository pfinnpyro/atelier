using System.Text;
using Atelier.Conversion;
using Atelier.Rendering;

namespace Atelier.Tests;

public class PdfCheckboxTests
{
    [Fact]
    public void ComposesNamedCheckboxWithASeparateLabelInsideATallTableRow()
    {
        var source = new AtelierDocument
        {
            Font = "Arial",
            Margins = new(20),
            Sections =
            [
                new()
                {
                    Blocks =
                    [
                        new PdfTable
                        {
                            ColumnCount = 1,
                            ColumnWidths = [200],
                            Rows = [new(
                            [
                                new() { Blocks = [new PdfCheckbox
                                {
                                    FieldName = "Inspection complete",
                                    Label = "Done",
                                    Checked = true,
                                    Size = 10,
                                    Gap = 5,
                                }], Padding = new(0), VerticalAlignment = PdfVerticalAlignment.Middle },
                            ]) { Height = 32, HeightRule = PdfRowHeightRule.AtLeast }],
                        },
                    ],
                },
            ],
        };

        var restored = AtelierDocumentFormat.FromJson(AtelierDocumentFormat.ToJson(source));
        var result = restored.ToPdf();
        string pdfText = Encoding.Latin1.GetString(result.Bytes);
        Assert.Contains("/Subtype /Widget", pdfText);
        Assert.Contains("/FT /Btn", pdfText);

        using var pdf = result.OpenPdf();
        var page = pdf.GetPage(0);
        var label = Assert.Single(page.ExtractText().Lines, line => line.Text == "Done");
        Assert.InRange(label.X, 35, 36);
        var bitmap = page.Render(new RenderOptions { Dpi = 144, Format = PdfPixelFormat.Rgba8 });
        var dark = new List<(int X, int Y)>();
        for (int row = 40; row < 104; row++)
        {
            for (int column = 40; column < 68; column++)
            {
                if (bitmap.Pixels[row * bitmap.Stride + column * 4] < 128)
                    dark.Add((column, row));
            }
        }
        Assert.InRange(dark.Max(p => p.X) - dark.Min(p => p.X) + 1, 19, 20);
        Assert.InRange(dark.Max(p => p.Y) - dark.Min(p => p.Y) + 1, 19, 20);
    }

    [Fact]
    public void RejectsDuplicateCheckboxNames()
    {
        var source = new AtelierDocument
        {
            Sections = [new() { Blocks = [new PdfCheckbox { FieldName = "Done" }, new PdfCheckbox { FieldName = "Done" }] }],
        };
        var error = Assert.Throws<AtelierException>(() => source.ToPdf());
        Assert.Contains("field names must be unique", error.Message);
    }
}
