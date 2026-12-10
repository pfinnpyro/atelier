using Atelier.Conversion;
using Atelier.Rendering;
using ZXing;

namespace Atelier.Tests;

public class PdfStockLabelTests
{
    private const double Left = 13.5;
    private const double Top = 36;
    private const double PitchX = 198;
    private const double SlotWidth = 189;
    private const double SlotHeight = 72;
    private const int PixelsPerPoint = 2;

    [Fact]
    public void AlignsAllThirtyStockOutlines()
    {
        var operations = new List<PdfCanvasOperation>();
        for (int slot = 0; slot < 30; slot++)
        {
            var (x, y) = SlotOrigin(slot);
            operations.Add(new PdfCanvasRectangle
            {
                X = x, Y = y, Width = SlotWidth, Height = SlotHeight, Stroke = 0, StrokeWidth = 0.75,
            });
        }

        var page = Render(operations);
        for (int slot = 0; slot < 30; slot++)
        {
            var (x, y) = SlotOrigin(slot);
            AssertInkNear(x, y + SlotHeight / 2);
            AssertInkNear(x + SlotWidth, y + SlotHeight / 2);
            AssertInkNear(x + SlotWidth / 2, y);
            AssertInkNear(x + SlotWidth / 2, y + SlotHeight);
            Assert.Equal(255, At((int)((x + SlotWidth / 2) * PixelsPerPoint),
                (int)((y + SlotHeight / 2) * PixelsPerPoint)));

            void AssertInkNear(double horizontal, double vertical)
            {
                int px = (int)(horizontal * PixelsPerPoint);
                int py = (int)(vertical * PixelsPerPoint);
                Assert.True(Enumerable.Range(py - 1, 3).Any(row =>
                    Enumerable.Range(px - 1, 3).Any(column => At(column, row) < 128)),
                    $"Slot {slot + 1} is missing its outline at ({horizontal}, {vertical}) pt.");
            }
        }

        byte At(int x, int y) => page.Pixels[y * page.Stride + x * 4];
    }

    [Fact]
    public void DecodesTheQrFromItsAssignedStockSlot()
    {
        const string payload = "STOCK-LOT-A";
        const int slot = 4; // Second row, second column.
        var (x, y) = SlotOrigin(slot);
        var code = new MultiFormatWriter().encode(payload, BarcodeFormat.QR_CODE, 0, 0);
        const double module = 2;
        double qrLeft = x + SlotWidth - code.Width * module - 5;
        double qrTop = y + 5;
        var operations = new List<PdfCanvasOperation>();
        for (int row = 0; row < code.Height; row++)
        {
            for (int column = 0; column < code.Width; column++)
            {
                if (code[column, row])
                    operations.Add(new PdfCanvasRectangle
                    {
                        X = qrLeft + column * module, Y = qrTop + row * module,
                        Width = module, Height = module, Fill = 0,
                    });
            }
        }

        var page = Render(operations);
        int left = (int)(x * PixelsPerPoint), top = (int)(y * PixelsPerPoint);
        int width = (int)(SlotWidth * PixelsPerPoint), height = (int)(SlotHeight * PixelsPerPoint);
        var gray = new byte[width * height];
        for (int row = 0; row < height; row++)
        {
            for (int column = 0; column < width; column++)
                gray[row * width + column] = page.Pixels[(top + row) * page.Stride + (left + column) * 4];
        }

        var source = new RGBLuminanceSource(gray, width, height, RGBLuminanceSource.BitmapFormat.Gray8);
        var reader = new BarcodeReaderGeneric
        {
            Options = new() { TryHarder = true, PossibleFormats = [BarcodeFormat.QR_CODE] },
        };
        Assert.Equal(payload, reader.Decode(source)?.Text);
    }

    private static (double X, double Y) SlotOrigin(int slot) =>
        (Left + PitchX * (slot % 3), Top + SlotHeight * (slot / 3));

    private static RenderedPage Render(List<PdfCanvasOperation> operations)
    {
        var document = new AtelierDocument
        {
            FontSize = 1,
            Sections =
            [
                new()
                {
                    MarginOverride = new(0),
                    Frames =
                    [
                        new()
                        {
                            Coordinates = PdfFrameCoordinates.PageFraction, Width = 1, Height = 1,
                            Blocks =
                            [
                                new PdfCanvas { Width = 612, Height = 791.75, Operations = operations.ToArray() },
                            ],
                        },
                    ],
                },
            ],
        };
        using var pdf = document.ToPdf().OpenPdf();
        return pdf.GetPage(0).Render(new() { Dpi = 72 * PixelsPerPoint, Format = PdfPixelFormat.Rgba8 });
    }
}
