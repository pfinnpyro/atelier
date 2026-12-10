using System.Globalization;
using Atelier.Conversion;

internal static class OnePage
{
    private const uint Navy = 0x172F43;
    private const uint Teal = 0x1A6C61;
    private const uint Muted = 0x50667A;
    private const uint Line = 0xCBD9E0;
    private const string BriefUrl = "https://example.com/warehouse/weekly-brief";
    private static readonly int[] Actual = [62, 75, 84, 96];
    private static readonly int[] Target = [60, 72, 80, 90];

    public static AtelierDocument Create() => new()
    {
        Title = "Weekly operations brief",
        Font = "Arial",
        FontSize = 10.5,
        Margins = new(38, 48, 34, 48),
        Sections =
        [
            new()
            {
                Blocks =
                [
                    Banner(),
                    SectionLabel("Summary", before: 15),
                    Text(new("Throughput increased from 62 to 96 completed orders across four checkpoints. The latest checkpoint cleared its target by six orders. The next shift will focus on the open reconciliation items.")),
                    SectionLabel("Next shift", before: 8),
                    new PdfList
                    {
                        Levels = [new() { Marker = PdfListMarker.Decimal }],
                        Items =
                        [
                            Action("Reconcile the six orders above target with the shipment log."),
                            Action("Check the staging scans before opening the next batch."),
                            Action("Record any exceptions in the shift handoff."),
                        ],
                    },
                    SectionLabel("Throughput at a glance", before: 11),
                    Comparison(),
                    SectionLabel("Handoff notes", before: 15),
                    Note(PdfAlignment.Left, 12, 3, 0,
                        new PdfTextRun("Left aligned. ") { Bold = true, Color = Teal },
                        new("Keep the morning staging zone clear until scanning is complete.")),
                    Note(PdfAlignment.Center, 14, 5, 10,
                        new PdfTextRun("Every completed order needs a traceable scan.") { Italic = true, FontSize = 13, Color = Navy }),
                    Note(PdfAlignment.Right, 14, 6, 6,
                        new PdfTextRun("Next checkpoint: Friday, 16:00") { Underline = true, FontSize = 11, Color = Teal }),
                    Note(PdfAlignment.Justify, 12, 4, 0,
                        new PdfTextRun("Justified. ") { Bold = true, Color = Teal },
                        new("If the final count differs from the shipment log, retain the original checkpoint figures in the record. "),
                        new PdfTextRun("Flag any variance") { Color = 0x865412, Bold = true },
                        new(" and attach the related scan IDs so the next reviewer can reproduce the reconciliation.")),
                    SectionLabel("Approval", before: 18),
                    new PdfSignatureBlock
                    {
                        Caption = new PdfParagraph
                        {
                            Runs = [new("Shift lead signature") { Color = Muted }],
                            Format = new() { SpaceAfter = 0 },
                        },
                        Width = 248,
                        Height = 54,
                    },
                ],
            },
        ],
    };

    private static PdfTable Banner() => new()
    {
        ColumnCount = 2,
        ColumnWeights = [432, 84],
        Rows = [new([
            new()
            {
                Shading = 0xE8F0F5,
                Padding = new(14, 16, 13, 8),
                Borders = new() { Bottom = new(2, Teal) },
                Blocks =
                [
                    Note(PdfAlignment.Left, 6, 0, 0,
                        new PdfTextRun("OPERATIONS  /  SHIFT HANDOFF") { FontSize = 8.5, Bold = true, Color = Teal }),
                    Note(PdfAlignment.Left, 5, 0, 0,
                        new PdfTextRun("Weekly operations brief") { FontSize = 30, Bold = true, Color = Navy }),
                    Note(PdfAlignment.Left, 5, 0, 0,
                        new PdfTextRun("Warehouse 04") { Bold = true, Color = Muted },
                        new PdfTextRun("  •  Fulfillment and reconciliation") { Italic = true, Color = Muted }),
                    Note(PdfAlignment.Left, 0, 0, 0,
                        new PdfTextRun("Open the online brief") { Hyperlink = BriefUrl, FontSize = 9 }),
                ],
            },
            new()
            {
                Alignment = PdfAlignment.Center,
                Shading = 0xE8F0F5,
                Padding = new(15, 7, 8, 10),
                Borders = new() { Bottom = new(2, Teal) },
                Blocks = [new PdfImage(BriefQr(), 64, 64)],
            },
        ])],
    };

    private static byte[] BriefQr()
    {
        // The supplied PNG includes its white quiet zone.
        using var png = typeof(OnePage).Assembly.GetManifestResourceStream("brief-qr.png")!;
        using var bytes = new MemoryStream();
        png.CopyTo(bytes);
        return bytes.ToArray();
    }

    private static PdfTable Comparison()
    {
        byte[] chart = Png.Draw(660, 260, ChartPixel);
        int rowSpan = Actual.Length + 2;
        var rows = new List<PdfTableRow>
        {
            new([
                DataCell("CHECKPOINT", true, 0),
                DataCell("ACTUAL", true, 0),
                DataCell("TARGET", true, 0),
                new() { RowSpan = rowSpan, Padding = new(0), Shading = 0xFFFFFF },
                new()
                {
                    RowSpan = rowSpan,
                    Shading = 0xEEF4F6,
                    Padding = new(8, 10, 8, 10),
                    Blocks =
                    [
                        Note(PdfAlignment.Left, 2, 0, 0,
                            new PdfTextRun("Orders by checkpoint") { FontSize = 10, Bold = true, Color = Navy }),
                        new PdfImage(chart, 234, 92.2),
                        Note(PdfAlignment.Center, 0, 0, 0,
                            new PdfTextRun("Green: actual") { Color = Teal, Bold = true, FontSize = 8 },
                            new PdfTextRun("   •   Blue: target") { Color = 0x476D9C, FontSize = 8 }),
                    ],
                },
            ]),
        };
        for (int i = 0; i < Actual.Length; i++)
            rows.Add(new([
                DataCell($"Checkpoint {i + 1}", false, i),
                DataCell(Actual[i].ToString(CultureInfo.InvariantCulture), false, i),
                DataCell(Target[i].ToString(CultureInfo.InvariantCulture), false, i),
            ]));
        // Let the chart finish below the data rows without stretching the final data row.
        rows.Add(new([new() { ColumnSpan = 3, Padding = new(0), Shading = 0xFFFFFF }]));
        return new PdfTable
        {
            ColumnCount = 5,
            ColumnWeights = [111, 61, 62, 14, 268],
            ColumnAlignments = [PdfAlignment.Left, PdfAlignment.Right, PdfAlignment.Right, PdfAlignment.Left, PdfAlignment.Left],
            Rows = rows.ToArray(),
        };
    }

    private static PdfTableCell DataCell(string text, bool header, int row) => new()
    {
        Padding = new(8, 8, 8, 8),
        Shading = header ? Navy : row % 2 == 0 ? 0xEFF5F7u : 0xFFFFFFu,
        Borders = new() { Bottom = new(.55, Line) },
        Blocks =
        [
            new PdfParagraph
            {
                Runs = [new(text) { Color = header ? 0xFFFFFFu : Navy, Bold = header, FontSize = header ? 8 : 9.5 }],
                Format = new() { SpaceAfter = 0 },
            },
        ],
    };

    private static uint ChartPixel(int x, int y)
    {
        if ((x == 35 && y is >= 22 and <= 230) || (y is 229 or 230 && x is >= 35 and <= 632))
            return 0x9BAFBDFF;
        if (x is >= 35 and <= 632 && y is 28 or 78 or 128 or 178)
            return 0xD3DFE5FF;
        const uint background = 0xEEF4F6FF;
        if (x < 72)
            return background;
        int group = (x - 72) / 146;
        int offset = (x - 72) % 146;
        if (group >= Actual.Length || y > 228)
            return background;
        if (offset < 42 && y > 228 - 2 * Actual[group])
            return 0x228577FF;
        if (offset is >= 47 and < 89 && y > 228 - 2 * Target[group])
            return 0x7896B8FF;
        return background;
    }

    private static PdfListItem Action(string text) => new(0, new PdfParagraph(text)
        { Format = new() { SpaceAfter = 5 } });

    private static PdfParagraph SectionLabel(string caption, double before) => Note(PdfAlignment.Left, 4, before, 0,
        new PdfTextRun(caption) { Bold = true, FontSize = 12, Color = Navy });

    private static PdfParagraph Text(PdfTextRun run) => Note(PdfAlignment.Left, 6, 0, 0, run);

    private static PdfParagraph Note(PdfAlignment alignment, double after, double before, double inset,
        params PdfTextRun[] runs) => new()
    {
        Runs = runs,
        Format = new() { Alignment = alignment, SpaceBefore = before, SpaceAfter = after,
            LeftIndent = inset, RightIndent = inset, LineSpacing = 1.13 },
    };
}
