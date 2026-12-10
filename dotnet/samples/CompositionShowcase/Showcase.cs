using Atelier;
using Atelier.Conversion;

internal static class Showcase
{
    private const uint Ink = 0x132E3A;
    private const uint Accent = 0x1B796D;
    private static readonly int[] ChartHeights = [27, 43, 37, 61, 51, 82, 69, 94];

    public static AtelierDocument Create()
    {
        byte[] illustration = Png.Draw(960, 144, ChartPixel);
        byte[] mark = Png.Draw(120, 120, (x, y) =>
        {
            int radius = (x - 60) * (x - 60) + (y - 60) * (y - 60);
            return radius is >= 1580 and <= 3150 && (x > y - 36 || x + y < 87) ? 0x1B796DFFu : 0u;
        });
        byte[] signature = Png.Draw(280, 70, SignaturePixel);
        return new AtelierDocument
        {
            Title = "Warehouse release packet",
            Font = "Arial",
            FontSize = 10,
            Margins = new(48, 54, 46, 54),
            Watermark = new() { Text = "DRAFT", Color = 0x33847B, Rotation = -30, Opacity = 0.11 },
            Sections =
            [
                new()
                {
                    Header = Label("WAREHOUSE OPERATIONS / RELEASE PACKET"),
                    Footer = Label("FACILITY 04  /  PRE-RELEASE REVIEW"),
                    Blocks =
                    [
                        Headline("Warehouse release packet"),
                        new PdfImage(illustration, 504, 76),
                        Heading("Indentation"),
                        Indent("Regular indent. ", "Both lines share the same left edge.\nThis is the continuation line.", 22, 0),
                        Indent("First-line indent. ", "The first line begins further in.\nThe continuation returns to the left edge.", 22, 16),
                        Indent("Hanging indent. ", "The first line starts to the left of the continuation.\nThe continuation begins at the regular left indent.", 38, -16),
                        Heading("Nested release checks"),
                        DeepList(),
                    ],
                },
                new()
                {
                    Margins = new(52, 70, 42, 50),
                    Header = Label("WAREHOUSE OPERATIONS / INSPECTION REGISTER"),
                    Footer = Label("FACILITY 04  /  INSPECTION REGISTER"),
                    Blocks =
                    [
                        Headline("Inspection register"),
                        new PdfParagraph("Review the disposition for each monitored location before releasing the shipment.")
                            { Format = new() { SpaceAfter = 12 } },
                        Register(mark),
                    ],
                },
                new()
                {
                    Header = Label("WAREHOUSE OPERATIONS / APPROVAL"),
                    Footer = Label("FACILITY 04  /  APPROVAL RECORD"),
                    Watermark = new() { Image = mark, Bounds = new(.20, .23, .60, .61), Foreground = false, Opacity = .09 },
                    Blocks =
                    [
                        Headline("Release approval"),
                        Heading("Printable acknowledgment"),
                        new PdfSignatureBlock
                        {
                            Caption = new PdfParagraph("Jordan Lee | Warehouse inspector") { Format = new() { SpaceAfter = 14 } },
                            Image = new PdfImage(signature, 155, 38),
                            Width = 244, Height = 52,
                        },
                        Heading("Electronic approval"),
                        new PdfSignatureBlock
                        {
                            Caption = new("Release manager | Sign in a PDF viewer"),
                            FieldName = "ReleaseManager", Width = 244, Height = 60,
                        },
                    ],
                },
            ],
        };
    }

    private static PdfParagraph Label(string text) => new()
    {
        Runs = [new(text) { Bold = true, FontSize = 8, Color = Accent }],
        Format = new() { SpaceAfter = 0 },
    };

    private static PdfParagraph Headline(string text) => new()
    {
        Runs = [new(text) { Bold = true, FontSize = 29, Color = Ink }],
        Format = new() { SpaceAfter = 13 },
    };

    private static PdfParagraph Heading(string text) => new()
    {
        Runs = [new(text) { Bold = true, FontSize = 14, Color = Ink }],
        Format = new() { SpaceBefore = 12, SpaceAfter = 6 },
    };

    private static PdfParagraph Indent(string label, string description, double left, double first) => new()
    {
        Runs = [new(label) { Bold = true, Color = Accent }, new(description)],
        Format = new() { LeftIndent = left, FirstLineIndent = first, SpaceAfter = 8, LineSpacing = 1.14 },
    };

    private static PdfList DeepList()
    {
        string[] levels = ["Release authorization", "Receiving record", "Shipment manifest", "Pallet inspection",
            "Container integrity", "Seal verification", "Temperature log", "Sensor assignment", "Calibration record",
            "Certificate reference", "Measurement trace", "Exception review", "Corrective action", "Evidence capture",
            "Reviewer confirmation", "Archive acknowledgment"];
        return new PdfList
        {
            LevelIndent = 14,
            Levels =
            [
                new() { Marker = PdfListMarker.Decimal },
                new() { Marker = PdfListMarker.UpperLetter },
                new() { Marker = PdfListMarker.LowerRoman },
                new() { Marker = PdfListMarker.Bullet, Bullet = "–" },
            ],
            Items =
            [
                .. levels.Select((name, index) => new PdfListItem(index, new PdfParagraph(name)
                {
                    Format = new() { LeftIndent = 3, SpaceAfter = 3 },
                })),
                new(0, new("Release packet complete")),
            ],
        };
    }

    private static PdfTable Register(byte[] mark)
    {
        const uint shade = 0xEDF4F3;
        PdfTableCell Cell(string text, uint background, bool header = false, uint? highlight = null) => new()
        {
            Shading = background,
            Padding = new(4, 8, 4, 8),
            Borders = new() { Bottom = new(.55, 0xCFDEDB) },
            Blocks = [new PdfParagraph
            {
                Runs = [new(text) { Bold = header, Color = header ? 0xFFFFFF : Ink, Highlight = highlight }],
                Format = new() { SpaceAfter = 0 },
            }],
        };
        var rows = new List<PdfTableRow>
        {
            new([
                Cell("MONITORED LOCATION", 0x153F46, true),
                Cell("STATUS", 0x153F46, true),
                Cell("UNITS", 0x153F46, true),
            ]),
            new([new()
            {
                ColumnSpan = 3,
                Shading = 0xDDEDE8,
                Padding = new(7, 8, 7, 8),
                Blocks = [Label("AMBIENT STORAGE  /  LOADING LANES")],
            }]),
        };
        for (int i = 1; i <= 47; i++)
        {
            uint background = i % 2 == 0 ? shade : 0xFFFFFF;
            var description = i == 12
                ? new PdfTableCell
                {
                    Shading = background, Padding = new(4, 8, 4, 8),
                    Blocks = [new PdfParagraph("Lane 12 / Seal image captured") { Format = new() { SpaceAfter = 2 } },
                        new PdfImage(mark, 20, 20)],
                }
                : Cell($"Lane {i:D2} / Pallet {i + 100}", background);
            rows.Add(new([
                description,
                Cell(i % 9 == 0 ? "Follow up" : "Verified", background, highlight: i % 9 == 0 ? 0xFBE29F : null),
                Cell((18 + i * 3).ToString(System.Globalization.CultureInfo.InvariantCulture), background),
            ]));
        }
        return new PdfTable
        {
            ColumnCount = 3,
            ColumnWeights = [5, 2, 1.2],
            ColumnAlignments = [PdfAlignment.Left, PdfAlignment.Center, PdfAlignment.Right],
            HeaderRows = 1,
            Rows = rows.ToArray(),
        };
    }

    private static uint ChartPixel(int x, int y)
    {
        // A synthetic inspection dashboard used as a raster placement fixture.
        if (x < 16 || x >= 944 || y < 15 || y >= 129)
            return 0x102F3AFF;
        if (y is 41 or 66 or 91 or 116)
            return 0x406068FF;
        int band = (x - 33) / 114;
        int bar = (x - 33) % 114;
        return band >= 0 && band < ChartHeights.Length && bar is >= 0 and < 69 && y <= 116 && y > 116 - ChartHeights[band]
            ? (band == 7 ? 0xE6BB69FF : 0x64AF9CFF) : 0x183D48FF;
    }

    private static uint SignaturePixel(int x, int y)
    {
        if (x < 12 || x > 268)
            return 0;
        // Abstract ink strokes for the sample signature.
        double sweep = 35 + 16 * Math.Sin(x / 8.5) * Math.Exp(-x / 94.0) + 8 * Math.Sin(x / 28.0);
        double underline = 57 - Math.Sin(x / 40.0) * 4 - x * .045;
        return Math.Abs(y - sweep) < 1.55 || (x > 37 && Math.Abs(y - underline) < 1.1) ? 0x193B6EFFu : 0u;
    }
}
