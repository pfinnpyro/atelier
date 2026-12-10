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
    public void FirstPageLetterheadFieldsAndParagraphRulesReachTheEngine()
    {
        var letterhead = new PdfTable
        {
            ColumnCount = 2, ColumnWidths = [200, 100], Indent = -4,
            Rows =
            [
                new([
                    new() { Blocks = [new PdfParagraph("Letterhead")], Shading = 0x00FF00 },
                    new() { Blocks = [new PdfParagraph("Logo")], VerticalAlignment = PdfVerticalAlignment.Middle },
                ]) { Height = 60, HeightRule = PdfRowHeightRule.Exactly, KeepTogether = true },
            ],
        };
        var composed = PdfConversion.Compose(new()
        {
            Sections =
            [
                new()
                {
                    Width = 400, Height = 400, Margins = new(30), HeaderDistance = 8,
                    Headers = new() { FirstPage = [letterhead], Default = [new PdfParagraph("Running head")] },
                    Footers = new()
                    {
                        Default =
                        [
                            new PdfParagraph
                            {
                                Runs = [new("Page "), PdfTextRun.PageNumber(), new(" of "), PdfTextRun.PageCount()],
                                Format = new() { Alignment = PdfAlignment.Right },
                            },
                        ],
                    },
                    Blocks =
                    [
                        new PdfParagraph
                        {
                            Runs = [new("Item	Price"), new("Old") { Strikethrough = true, CharacterSpacing = 0.5 }],
                            Format = new()
                            {
                                KeepWithNext = true, Shading = 0xFF0000,
                                TabStops = [new(250, PdfTabAlignment.Right, PdfTabLeader.Dots)],
                                BottomBorder = new(4, 0x0000FF), BorderSpacing = 2,
                                LineSpacingRule = PdfLineSpacingRule.Exactly, LineSpacing = 16,
                            },
                        },
                        new PdfParagraph { Runs = [new("Next")], Format = new() { PageBreakBefore = true } },
                    ],
                },
            ],
        });

        using var doc = PdfDocument.Open(composed.Bytes);
        Assert.Equal(2, doc.PageCount);
        var pages = Enumerable.Range(0, 2).Select(i => doc.GetPage(i).Render(Pixels)).ToArray();
        Assert.True(HasColor(pages[0], 0, 255, 0));
        Assert.False(HasColor(pages[1], 0, 255, 0));
        Assert.True(HasColor(pages[0], 255, 0, 0));
        Assert.True(HasColor(pages[0], 0, 0, 255));

        var first = doc.GetPage(0).ExtractText();
        var second = doc.GetPage(1).ExtractText();
        Assert.Contains("Letterhead", first.Text);
        Assert.DoesNotContain("Running head", first.Text);
        Assert.Contains("Running head", second.Text);
        var footer = Assert.Single(first.Lines, line => line.Text == "Page 1 of 2");
        Assert.Equal("Page 2 of 2", Assert.Single(second.Lines, line => line.Text.StartsWith("Page ")).Text);
        Assert.InRange(footer.X + footer.Width, 360, 370.5); // right-aligned to the 30 pt margin
        Assert.True(footer.Y < 30);
        var headLine = Assert.Single(first.Lines, line => line.Text == "Letterhead");
        Assert.InRange(headLine.X, 29, 31.5); // the -4 pt indent cancels the 4 pt cell padding, as MigraDoc does
    }

    [Fact]
    public void StrictFontsEmbedEveryAllowedFamilyAndRefuseSubstitution()
    {
        PdfComposition Make(string font, bool strict) => new()
        {
            Font = font, StrictFonts = strict,
            Sections =
            [
                new()
                {
                    Blocks =
                    [
                        new PdfParagraph
                        {
                            Runs =
                            [
                                new("Regular "), new("Bold ") { Bold = true }, new("Italic ") { Italic = true },
                                new("Both") { Bold = true, Italic = true },
                            ],
                        },
                    ],
                },
            ],
        };
        if (OperatingSystem.IsWindows())
        {
            string[] allowed =
            [
                "Arial", "Times New Roman", "Courier New", "Georgia", "Verdana", "Tahoma", "Calibri", "Cambria",
                "Trebuchet MS", "Segoe UI",
            ];
            foreach (var family in allowed)
                Assert.Empty(PdfConversion.Compose(Make(family, strict: true)).Warnings);
        }
        Assert.NotEmpty(PdfConversion.Compose(Make("No Such Font", strict: false)).Warnings);
        var error = Assert.Throws<AtelierException>(() => PdfConversion.Compose(Make("No Such Font", strict: true)));
        Assert.Contains("No Such Font", error.Message);
    }

    [Fact]
    public void FramesPlaceTextRulesAndBoxesOnChosenPages()
    {
        PdfComposition Make(double frameHeight) => new()
        {
            Sections =
            [
                new()
                {
                    Width = 400, Height = 400, Margins = new(30),
                    Frames =
                    [
                        new()
                        {
                            X = 250, Y = 10, Width = 120, Height = frameHeight, Fill = 0x00FF00,
                            Border = new(3, 0x0000FF),
                            Blocks = [new PdfParagraph { Runs = [new("Canvas "), PdfTextRun.PageNumber()] }],
                        },
                        new() { Pages = PdfFramePages.FirstPage, X = 10, Y = 380, Width = 380, Height = 4, Fill = 0xFF0000 },
                    ],
                    Blocks = [new PdfParagraph("One"), new PdfParagraph { Runs = [new("Two")], Format = new() { PageBreakBefore = true } }],
                },
            ],
        };
        using var doc = PdfDocument.Open(PdfConversion.Compose(Make(30)).Bytes);
        Assert.Equal(2, doc.PageCount);
        for (int i = 0; i < 2; i++)
        {
            var line = Assert.Single(doc.GetPage(i).ExtractText().Lines, l => l.Text.StartsWith("Canvas"));
            Assert.Equal($"Canvas {i + 1}", line.Text);
            Assert.InRange(line.X, 249.5, 252);
            Assert.InRange(400 - line.Y, 10, 30); // baseline inside the frame, measured from the top
        }
        var pages = Enumerable.Range(0, 2).Select(i => doc.GetPage(i).Render(Pixels)).ToArray();
        Assert.All(pages, page => Assert.True(HasColor(page, 0, 255, 0) && HasColor(page, 0, 0, 255)));
        Assert.True(HasColor(pages[0], 255, 0, 0));
        Assert.False(HasColor(pages[1], 255, 0, 0));
        Assert.Throws<AtelierException>(() => PdfConversion.Compose(Make(4)));
    }

    [Fact]
    public void ZeroWidthCellDiagonalsLeaveTheCheckboxEmpty()
    {
        Assert.Equal(Compose(null), Compose(new PdfCellBorder(0, 0x999999)));

        static byte[] Compose(PdfCellBorder? diagonal)
        {
            var document = new AtelierDocument
            {
                Sections =
                [
                    new()
                    {
                        Blocks =
                        [
                            new PdfTable
                            {
                                ColumnCount = 1,
                                ColumnWidths = [24],
                                Rows = [new([new()
                                {
                                    Borders = new()
                                    {
                                        Top = new(1), Bottom = new(1), Left = new(1), Right = new(1),
                                        DiagonalDown = diagonal, DiagonalUp = diagonal,
                                    },
                                }])],
                            },
                        ],
                    },
                ],
            };
            return document.ToPdf().Bytes;
        }
    }

    [Fact]
    public void DrawsDashedRulesAndDiagonalCrossOuts()
    {
        var composed = PdfConversion.Compose(new()
        {
            Sections =
            [
                new()
                {
                    Width = 200, Height = 200, Margins = new(20),
                    Blocks =
                    [
                        new PdfParagraph
                        {
                            Runs = [new("Rule")],
                            Format = new() { BottomBorder = new(4, 0xFF0000, PdfBorderStyle.Dashed) },
                        },
                        new PdfTable
                        {
                            ColumnCount = 1,
                            Rows =
                            [
                                new([new() { Borders = new() { DiagonalDown = new(4, 0x0000FF) } }])
                                    { Height = 100, HeightRule = PdfRowHeightRule.Exactly },
                            ],
                        },
                    ],
                },
            ],
        });
        using var doc = PdfDocument.Open(composed.Bytes);
        var page = doc.GetPage(0).Render(Pixels);
        int rule = Enumerable.Range(0, page.Height).First(y => Row(page, y).Any(p => p == (255, 0, 0)));
        var red = Row(page, rule + 1).Select(p => p == (255, 0, 0)).ToArray();
        int runs = red.Zip(red.Skip(1)).Count(pair => pair.First && !pair.Second);
        Assert.True(runs >= 5, $"expected separate dashes, found {runs}"); // 160 pt at 12 pt per dash
        int middle = Enumerable.Range(0, page.Height).Last(y => Row(page, y).Any(p => p == (0, 0, 255)));
        var top = Enumerable.Range(0, page.Height).First(y => Row(page, y).Any(p => p == (0, 0, 255)));
        var left = Row(page, top + 2).ToList().FindIndex(p => p == (0, 0, 255));
        var right = Row(page, middle - 2).ToList().FindIndex(p => p == (0, 0, 255));
        Assert.True(right - left > 120, "the diagonal runs from the cell's top left to its bottom right");
    }

    private static List<(int X, int Y)> Points(RenderedPage page, byte r, byte g, byte b)
    {
        var found = new List<(int, int)>();
        for (int y = 0; y < page.Height; y++)
            for (int x = 0; x < page.Width; x++)
            {
                int i = y * page.Stride + x * 4;
                if (page.Pixels[i] == r && page.Pixels[i + 1] == g && page.Pixels[i + 2] == b)
                    found.Add((x, y));
            }
        return found;
    }

    private static IEnumerable<(byte, byte, byte)> Row(RenderedPage page, int y) =>
        Enumerable.Range(0, page.Width).Select(x =>
        {
            int i = y * page.Stride + x * 4;
            return (page.Pixels[i], page.Pixels[i + 1], page.Pixels[i + 2]);
        });

    [Fact]
    public void TableOfContentsShowsTheAnchoredPages()
    {
        PdfParagraph Entry(string title, string anchor) => new()
        {
            Runs = [new(title + "	"), PdfTextRun.PageReference(anchor)],
            Format = new() { TabStops = [new(400, PdfTabAlignment.Right, PdfTabLeader.Dots)] },
        };
        PdfParagraph Heading(string title, string anchor) => new()
        {
            Anchor = anchor, Runs = [new(title)], Format = new() { PageBreakBefore = true },
        };
        PdfComposition Make(string target) => new()
        {
            Sections =
            [
                new()
                {
                    Blocks =
                    [
                        Entry("Purpose", "purpose"), Entry("Scope", target),
                        Heading("Purpose", "purpose"), new PdfParagraph("Body"),
                        Heading("Scope", "scope"),
                    ],
                },
            ],
        };
        using var doc = PdfDocument.Open(PdfConversion.Compose(Make("scope")).Bytes);
        Assert.Equal(3, doc.PageCount);
        var toc = doc.GetPage(0).ExtractText().Lines;
        Assert.EndsWith("2", Assert.Single(toc, l => l.Text.StartsWith("Purpose")).Text);
        Assert.EndsWith("3", Assert.Single(toc, l => l.Text.StartsWith("Scope")).Text);
        var error = Assert.Throws<AtelierException>(() => PdfConversion.Compose(Make("missing")));
        Assert.Contains("missing", error.Message);
    }

    [Fact]
    public void CanvasDrawsShapesTextAndImagesInTheFlow()
    {
        var composed = PdfConversion.Compose(new()
        {
            Sections =
            [
                new()
                {
                    Width = 300, Height = 300, Margins = new(20),
                    Blocks =
                    [
                        new PdfParagraph("Above"),
                        new PdfCanvas
                        {
                            Width = 200, Height = 120, Alignment = PdfAlignment.Center,
                            Operations =
                            [
                                new PdfCanvasRectangle { X = 0, Y = 0, Width = 200, Height = 120, Radius = 10, Stroke = 0x000000 },
                                new PdfCanvasPie { X = 10, Y = 10, Width = 80, Height = 80, StartAngle = 0, SweepAngle = 90, Fill = 0xFF0000 },
                                new PdfCanvasEllipse { X = 110, Y = 10, Width = 40, Height = 40, Fill = 0x00FF00 },
                                new PdfCanvasPolygon { Points = [160, 10, 190, 10, 175, 40], Fill = 0x0000FF },
                                new PdfCanvasLine { X1 = 0, Y1 = 100, X2 = 200, Y2 = 100, Stroke = 0x000000, StrokeWidth = 2 },
                                new PdfCanvasText { X = 100, Y = 115, Text = "Chart title", Align = PdfAlignment.Center, Baseline = PdfCanvasBaseline.Bottom },
                                new PdfCanvasText { X = 195, Y = 60, Text = "Axis", Angle = 90 },
                                new PdfCanvasImage { Data = Image, X = 120, Y = 60, Width = 20, Height = 20 },
                            ],
                        },
                        new PdfParagraph("Below"),
                    ],
                },
            ],
        });
        using var doc = PdfDocument.Open(composed.Bytes);
        var page = doc.GetPage(0);
        var lines = page.ExtractText().Lines;
        var above = Assert.Single(lines, l => l.Text == "Above");
        var below = Assert.Single(lines, l => l.Text == "Below");
        Assert.True(above.Y - below.Y > 120, "the canvas reserves its height in the flow");
        var title = Assert.Single(lines, l => l.Text == "Chart title");
        Assert.InRange(title.X + title.Width / 2, 148, 152); // centred canvas, centred text
        var pixels = page.Render(Pixels);
        Assert.True(HasColor(pixels, 255, 0, 0) && HasColor(pixels, 0, 255, 0) && HasColor(pixels, 0, 0, 255));
        // The pie's quarter runs clockwise from three o'clock, so it fills the lower right of its box:
        // its top is level with the box centre (canvas y 50), 40 pt below the green ellipse's top (canvas y 10),
        // and its left edge is at the box centre (canvas x 50), 50 pt left of the ellipse (canvas x 110).
        var green = Points(pixels, 0, 255, 0);
        var red = Points(pixels, 255, 0, 0).Where(p => p.X < green.Min(q => q.X)).ToList(); // not the image
        Assert.InRange(red.Min(p => p.Y) - green.Min(p => p.Y), 38, 42);
        Assert.InRange(green.Min(p => p.X) - red.Min(p => p.X), 58, 62);
        Assert.InRange(red.Max(p => p.X) - red.Min(p => p.X), 38, 41);
        Assert.Throws<AtelierException>(() => PdfConversion.Compose(new()
        {
            Sections = [new() { Blocks = [new PdfCanvas { Width = 100, Height = 50, Operations = [new PdfCanvasLine { X2 = 10 }] }] }],
        }));
    }

    [Fact]
    public void FitsCanvasTextToItsBox()
    {
        var composition = new PdfComposition
        {
            Sections =
            [
                new()
                {
                    Width = 200,
                    Height = 200,
                    Margins = new(0),
                    Blocks =
                    [
                        new PdfCanvas
                        {
                            Width = 200,
                            Height = 100,
                            Operations =
                            [
                                new PdfCanvasRectangle { Width = 100, Height = 30, Fill = 0xFFFFFF, Stroke = 0x000000 },
                                new PdfCanvasText
                                {
                                    X = 0,
                                    Y = 0,
                                    BoxWidth = 100,
                                    BoxHeight = 30,
                                    Fit = PdfCanvasTextFit.ShrinkAndWrap,
                                    Text = "A long label that wraps",
                                    Size = 20,
                                    Align = PdfAlignment.Center,
                                    Baseline = PdfCanvasBaseline.Baseline,
                                },
                            ],
                        },
                    ],
                },
            ],
        };
        using var doc = PdfDocument.Open(PdfConversion.Compose(composition).Bytes);
        var lines = doc.GetPage(0).ExtractText().Lines;
        Assert.NotEmpty(lines);
        Assert.Contains(lines, line => line.Text.Contains("A") || line.Text.Contains("long") || line.Text.Contains("label"));
        Assert.Throws<AtelierException>(() => PdfConversion.Compose(new PdfComposition
        {
            Sections = [new() { Blocks = [new PdfCanvas { Width = 100, Height = 50, Operations = [new PdfCanvasText { Text = "bad", Size = 10, BoxWidth = 0, Fit = PdfCanvasTextFit.Shrink }] }] }],
        }));
    }

    [Fact]
    public void CanvasStateClipsRotatesDashesAndBlends()
    {
        PdfComposition Make(params PdfCanvasOperation[] ops) => new()
        {
            Sections = [new() { Width = 200, Height = 200, Margins = new(0), Blocks = [new PdfCanvas { Width = 200, Height = 180, Operations = ops }] }],
        };
        RenderedPage Draw(params PdfCanvasOperation[] ops)
        {
            using var doc = PdfDocument.Open(PdfConversion.Compose(Make(ops)).Bytes);
            return doc.GetPage(0).Render(Pixels);
        }
        (byte, byte, byte) At(RenderedPage p, int x, int y)
        {
            int i = y * p.Stride + x * 4;
            return (p.Pixels[i], p.Pixels[i + 1], p.Pixels[i + 2]);
        }

        // A clip keeps a big fill inside 50..150, and restore lifts it again.
        var clipped = Draw(
            new PdfCanvasSave(), new PdfCanvasClip { X = 50, Y = 50, Width = 100, Height = 100 },
            new PdfCanvasRectangle { Width = 200, Height = 200, Fill = 0xFF0000 }, new PdfCanvasRestore(),
            new PdfCanvasRectangle { X = 0, Y = 165, Width = 10, Height = 10, Fill = 0x0000FF });
        Assert.Equal((255, 0, 0), At(clipped, 100, 100));
        Assert.Equal((255, 255, 255), At(clipped, 20, 20));
        Assert.Equal((0, 0, 255), At(clipped, 5, 170));

        // Rotating 90 degrees clockwise about (100, 100) turns a bar to the right of it into one below it.
        var rotated = Draw(
            PdfCanvasTransform.Rotate(90, 100, 100),
            new PdfCanvasRectangle { X = 120, Y = 95, Width = 60, Height = 10, Fill = 0x00FF00 });
        Assert.Equal((0, 255, 0), At(rotated, 100, 150));
        Assert.Equal((255, 255, 255), At(rotated, 150, 100));

        // Half-transparent blue over white.
        var blended = Draw(new PdfCanvasOpacity { Fill = 0.5 }, new PdfCanvasRectangle { Width = 200, Height = 200, Fill = 0x0000FF });
        var (r, g, b) = At(blended, 100, 100);
        Assert.InRange(r, 120, 135);
        Assert.InRange(g, 120, 135);
        Assert.Equal(255, b);

        // A dashed line leaves gaps.
        var dashed = Draw(
            new PdfCanvasDash { Pattern = [10, 10] },
            new PdfCanvasLine { X1 = 0, Y1 = 100, X2 = 200, Y2 = 100, Stroke = 0x000000, StrokeWidth = 4 });
        var ink = Enumerable.Range(0, dashed.Height).Where(y => Enumerable.Range(0, 200).Any(x => At(dashed, x, y) == (0, 0, 0))).ToList();
        int mid = ink[ink.Count / 2];
        var row = Enumerable.Range(0, 200).Select(x => At(dashed, x, mid) == (0, 0, 0)).ToArray();
        Assert.True(row.Zip(row.Skip(1)).Count(p => p.First && !p.Second) >= 8);

        Assert.Throws<AtelierException>(() => PdfConversion.Compose(Make(new PdfCanvasRestore())));
        Assert.Throws<AtelierException>(() => PdfConversion.Compose(Make(new PdfCanvasTransform { Matrix = [0, 0, 0, 0, 0, 0] })));
    }

    [Fact]
    public void ProbesPngAndJpegPixelSizes()
    {
        Assert.Equal(new PdfImageInfo(2, 2), PdfImageInfo.Probe(Image));
        byte[] jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC2, 0x00, 0x0B, 0x08, 0x01, 0x2C, 0x02, 0x58, 0x01, 0x01, 0x11, 0x00];
        Assert.Equal(new PdfImageInfo(600, 300), PdfImageInfo.Probe(jpeg));
        Assert.False(PdfImageInfo.TryProbe("GIF89a"u8, out _));
        Assert.False(PdfImageInfo.TryProbe(jpeg.AsSpan(0, 10), out _));
    }

    [Fact]
    public void ComposingTheSameInputTwiceGivesIdenticalBytes()
    {
        PdfComposition Make() => new()
        {
            Title = "Repeatable",
            Sections = [new() { Footer = new PdfParagraph { Runs = [PdfTextRun.PageNumber()] }, Blocks = [new PdfParagraph("Same")] }],
        };
        Assert.Equal(PdfConversion.Compose(Make()).Bytes, PdfConversion.Compose(Make()).Bytes);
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
