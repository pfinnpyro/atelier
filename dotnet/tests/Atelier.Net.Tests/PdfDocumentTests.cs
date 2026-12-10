using Atelier.Editing;
using Atelier.Drawing;
using Atelier.Conversion;
using Atelier.Export;
using Atelier.Rendering;
using Atelier.Security;
using Atelier.Intake;

namespace Atelier.Tests;

public class PdfDocumentTests
{
    private static PdfReviewPage[] ReviewDrawing() =>
    [
        new(1, new PdfDrawing(120, 190,
        [
            new PdfTextBox([12, 20, 90, 65], "APPROVED\nA measured reviewer comment")
            {
                Bold = true, Border = 0xB00000, Fill = 0xFFDF90, Color = 0x102030
            },
            new PdfDrawPath([[0, 100], [100, 100]])
            {
                Stroke = 0x0000FF, StrokeWidth = 4, Clip = [15, 95, 35, 10],
            },
        ])),
    ];

    [Fact]
    public void ReviewDrawsIntoRotatedPageContentAndAppendsMultiPageManifest()
    {
        var sourceBytes = SamplePdf.TwoPages(cropped: true);
        using var source = PdfDocument.Open(sourceBytes);
        using var manifest = PdfDocument.Open(SamplePdf.TwoPages());
        using var updated = source.ApplyReview(ReviewDrawing(), manifest);
        AssertReview(source, manifest, updated);
        Assert.Equal(sourceBytes, source.Export());
        Assert.DoesNotContain("/FreeText", System.Text.Encoding.ASCII.GetString(updated.Export()));
    }

    [Fact]
    public async Task IntakeAppliesReviewAndRejectsInvalidOrEncryptedInputs()
    {
        var worker = Environment.GetEnvironmentVariable("ATELIER_INTAKE_TEST_WORKER");
        if (string.IsNullOrEmpty(worker))
            return;
        var sourceBytes = SamplePdf.TwoPages(cropped: true);
        var manifestBytes = SamplePdf.TwoPages();
        var intake = new PdfIntake(worker);
        var geometry = await intake.InspectReviewPagesAsync(sourceBytes);
        Assert.Equal(new PdfReviewGeometry(1, 120, 190), geometry[1]);
        using var source = PdfDocument.Open(sourceBytes);
        using var manifest = PdfDocument.Open(manifestBytes);
        using var updated = PdfDocument.Open(await intake.ApplyReviewAsync(sourceBytes, ReviewDrawing(), manifestBytes));
        AssertReview(source, manifest, updated);
        await Assert.ThrowsAsync<InvalidDataException>(() =>
            intake.ApplyReviewAsync(sourceBytes, [new PdfReviewPage(99, ReviewDrawing()[0].Drawing)], manifestBytes));
        var encrypted = source.ExportEncrypted("", "owner");
        var failure = await Assert.ThrowsAsync<InvalidDataException>(() =>
            intake.ApplyReviewAsync(sourceBytes, ReviewDrawing(), encrypted));
        Assert.Contains("refuses encrypted", failure.Message);
        Assert.Equal(sourceBytes, source.Export());
    }

    private static void AssertReview(PdfDocument source, PdfDocument manifest, PdfDocument updated)
    {
        var options = new RenderOptions { Dpi = 72, Format = PdfPixelFormat.Rgba8 };
        Assert.Equal(4, updated.PageCount);
        Assert.Equal(source.GetPage(0).Render(options).Pixels, updated.GetPage(0).Render(options).Pixels);
        Assert.Equal(source.GetPage(1).Geometry, updated.GetPage(1).Geometry);
        var review = updated.GetPage(1).Render(options);
        Assert.Equal(new byte[] { 255, 223, 144, 255 }, Pixel(review, 92, 74));
        Assert.True(Pixel(review, 12, 70)[0] > Pixel(review, 12, 70)[1]);
        Assert.Equal(new byte[] { 0, 0, 255, 255 }, Pixel(review, 30, 100));
        Assert.Equal(new byte[] { 255, 255, 255, 255 }, Pixel(review, 75, 100));
        for (int page = 0; page < manifest.PageCount; page++)
            Assert.Equal(manifest.GetPage(page).Render(options).Pixels, updated.GetPage(page + 2).Render(options).Pixels);
    }

    [Fact]
    public void ReportsEngineVersion() => Assert.Matches(@"^\d+\.\d+\.\d+", PdfDocument.EngineVersion);

    [Fact]
    public void ReportsNativeAbi() => Assert.Equal(1u, PdfDocument.EngineAbiVersion);

    [Fact]
    public void MergeBytesKeepsInheritedGeometryAndReviewStampsRespectTheRotatedCrop()
    {
        byte[] original = SamplePdf.TwoPages(cropped: true);
        using var source = PdfDocument.Open(original);
        using var zeros = PdfComposer.Create(80, 60);
        using var packet = PdfDocument.Open(PdfComposer.MergeBytes(zeros.Export(), original));
        Assert.Equal(3, packet.PageCount);
        var page = packet.GetPage(2);
        Assert.Equal((120.0, 190.0), (page.Width, page.Height));
        Assert.Equal(new PdfPageBox(10, 20, 220, 140), page.Geometry.MediaBox);
        Assert.Equal(new PdfPageBox(20, 30, 190, 120), page.Geometry.CropBox);
        Assert.Equal(450, page.Geometry.RawRotation);
        Assert.Equal(90, page.Geometry.Rotation);
        Assert.Equal((20.0, 30.0), page.Geometry.FromNormalizedTopLeft(0, 0));
        Assert.Equal((210.0, 150.0), page.Geometry.FromNormalizedTopLeft(1, 1));
        var dpi = new RenderOptions { Dpi = 72, Format = PdfPixelFormat.Rgba8 };
        Assert.Equal(source.GetPage(1).Render(dpi).Pixels, page.Render(dpi).Pixels);
        var before = packet.Export();
        using var stamped = packet.WithReviewStamp(2, "APPROVED", new PdfClip(.15, .20, .72, .24));
        using var reopened = PdfDocument.Open(stamped.Export());
        Assert.Equal(before, packet.Export());
        Assert.Equal(packet.GetPage(1).Render(dpi).Pixels, reopened.GetPage(1).Render(dpi).Pixels);
        var rendered = reopened.GetPage(2).Render(dpi);
        var marked = new List<(int X, int Y)>();
        for (int y = 0; y < rendered.Height; y++)
        for (int x = 0; x < rendered.Width; x++)
            if (rendered.Pixels[y * rendered.Stride + x * 4] < 100)
                marked.Add((x, y));
        Assert.NotEmpty(marked);
        Assert.All(marked, p => { Assert.InRange(p.X, 17, 106); Assert.InRange(p.Y, 37, 84); });
        Assert.True(marked.Max(p => p.X) - marked.Min(p => p.X) > 3 * (marked.Max(p => p.Y) - marked.Min(p => p.Y)));

        using var hatched = stamped.WithHatchedBand(2, new PdfClip(0, 0, .12, 1));
        var hatch = hatched.GetPage(2).Render(dpi);
        Assert.Equal(Pixel(rendered, 50, 40), Pixel(hatch, 50, 40));
        Assert.Contains(Enumerable.Range(0, 190), y => Pixel(hatch, 5, y)[1] < 100);
        Assert.Equal(original, source.Export());
    }

    [Fact]
    public void AppendsManifestAndClipsVectorOverlay()
    {
        using var baseDoc = PdfComposer.Create(100, 100);
        using var manifest = PdfDocument.Open(SamplePdf.TwoPages());
        using var appended = baseDoc.AppendPages(manifest);
        Assert.Equal(3, appended.PageCount);
        using var labelled = appended.WithClippedOverlay(0, new PdfClip(25, 25, 50, 50),
            [0, 0, 100, 0, 100, 100, 0, 100], 0xFF0000);
        using var saved = PdfDocument.Open(labelled.Export());
        var settings = new RenderOptions { Dpi = 72, Format = PdfPixelFormat.Rgba8 };
        var page = saved.GetPage(0).Render(settings);
        Assert.Equal(new byte[] { 255, 0, 0, 255 }, Pixel(page, 50, 50));
        Assert.Equal(new byte[] { 255, 255, 255, 255 }, Pixel(page, 10, 10));
        Assert.Equal(manifest.GetPage(0).Render(settings).Pixels, saved.GetPage(1).Render(settings).Pixels);
    }

    [Fact]
    public void ConvertsWordAndProducesPaginatedReportsAndPngPages()
    {
        var converted = PdfConversion.FromWord("{\\rtf1\\ansi Shipment manifest}"u8);
        using var word = PdfDocument.Open(converted.Bytes);
        Assert.Equal(word.PageCount, converted.PageCount);
        Assert.NotNull(converted.Warnings);
        var failed = Assert.Throws<AtelierException>(() => PdfConversion.FromWord("invalid office file"u8));
        Assert.Equal(AtelierError.Unsupported, failed.Error);
        Assert.Equal(AtelierError.ConversionFailed,
            Assert.Throws<AtelierException>(() => PdfConversion.FromWord("PK invalid ZIP"u8)).Error);

        var report = PdfConversion.FromReport(new PdfReport {
            Title = "Shipment",
            Header = "Shipment report",
            Footer = "Internal shipping copy",
            Font = "Arial",
            Paragraphs = ["Manifest details"],
            Columns = ["Item", "Quantity"],
            Rows = Enumerable.Range(1, 120).Select(i => new[] { $"Item {i}", "2" }).ToArray(),
            Sections = [new PdfReportSection { Paragraphs = ["Appendix"] }],
        });
        using var reportPdf = PdfDocument.Open(report.Bytes);
        Assert.True(report.PageCount > 1);
        Assert.Equal(report.PageCount, reportPdf.PageCount);
        var settings = new RenderOptions { Dpi = 72 };
        var first = reportPdf.GetPage(0).Render(settings);
        var second = reportPdf.GetPage(1).Render(settings);
        var header = new Range(first.Stride * 27, first.Stride * 61);
        Assert.Equal(first.Pixels[header], second.Pixels[header]);
        Assert.Contains(first.Pixels[header], value => value < 240);
        var footer = new Range(first.Stride * 740, first.Stride * 775);
        Assert.Equal(first.Pixels[footer], second.Pixels[footer]);
        Assert.Contains(first.Pixels[footer], value => value < 240);
        var measured = PdfConversion.MeasureText("Shipment", "Arial", 12);
        Assert.True(measured.Width > 0);
        var bold = PdfConversion.MeasureText("Shipment", "Arial", 12, bold: true, italic: false);
        Assert.True(bold.Width > measured.Width);
        Assert.Equal(measured.Width * 4, PdfConversion.MeasureText("Shipment", "Arial", 48).Width, 6);
        Assert.Throws<AtelierException>(() => PdfConversion.MeasureText("x", "Arial", 49));

        var png = Convert.FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a5fkAAAAASUVORK5CYII=");
        var chart = PdfConversion.FromPng(png, 96, 72);
        using var chartPdf = PdfDocument.Open(chart.Bytes);
        Assert.Equal(1, chart.PageCount);
        Assert.Equal((96.0, 72.0), (chartPdf.GetPage(0).Width, chartPdf.GetPage(0).Height));
        Assert.Equal((96, 72), chartPdf.GetPage(0).GetPixelSize(72));
    }

    [Fact]
    public void PlacesTransparentChartOnLandscapeLetter()
    {
        var png = Convert.FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAHUlEQVR4AQESAO3/AAAAAAD/AAD/AAAAAAD/AAD/G/YD/fRG0+8AAAAASUVORK5CYII=");
        var chart = PdfConversion.FromPng(png, 792, 612, 72, 60, 200, 200, "Production KPI chart");
        Assert.Contains("/Title (Production KPI chart)", System.Text.Encoding.ASCII.GetString(chart.Bytes));
        using var pdf = PdfDocument.Open(chart.Bytes);
        var page = pdf.GetPage(0);
        Assert.Equal((792.0, 612.0), (page.Width, page.Height));
        var rendered = page.Render(new RenderOptions { Dpi = 72, BackgroundArgb = 0, Format = PdfPixelFormat.Rgba8 });
        Assert.Equal(0, Pixel(rendered, 20, 20)[3]);
        Assert.Equal(0, Pixel(rendered, 100, 90)[3]);
        Assert.Equal(new byte[] { 255, 0, 0, 255 }, Pixel(rendered, 240, 90));
        using var drawing = PdfComposer.Draw(new PdfDrawing(120, 120, [new PdfDrawPng([10, 10, 40, 40], png)]));
        var drawn = drawing.GetPage(0).Render(new RenderOptions { Dpi = 72, BackgroundArgb = 0, Format = PdfPixelFormat.Rgba8 });
        Assert.Equal(0, Pixel(drawn, 15, 20)[3]);
        Assert.Equal(new byte[] { 255, 0, 0, 255 }, Pixel(drawn, 45, 20));
    }

    [Fact]
    public async Task IntakeHidesWorkerPathWhenStartupFails()
    {
        var missing = Path.Combine(Path.GetTempPath(), Guid.NewGuid() + ".exe");
        var failure = await Assert.ThrowsAsync<IOException>(() => new PdfIntake(missing).InspectAsync(SamplePdf.TwoPages()));
        Assert.DoesNotContain(missing, failure.Message);
    }

    [Fact]
    public async Task TimedOutIntakeWorkerIsTerminated()
    {
        var worker = Environment.GetEnvironmentVariable("ATELIER_INTAKE_STALL_WORKER");
        if (string.IsNullOrEmpty(worker))
            return;
        var pidPath = Path.Combine(Path.GetTempPath(), $"atelier-worker-{Guid.NewGuid():N}.pid");
        Environment.SetEnvironmentVariable("ATELIER_INTAKE_STALL_PID", pidPath);
        try
        {
            await Assert.ThrowsAsync<TimeoutException>(() =>
                new PdfIntake(worker, TimeSpan.FromSeconds(2)).ApplyReviewAsync(SamplePdf.TwoPages(), ReviewDrawing()));
            int pid = int.Parse(await File.ReadAllTextAsync(pidPath), System.Globalization.CultureInfo.InvariantCulture);
            try
            {
                using var process = System.Diagnostics.Process.GetProcessById(pid);
                Assert.True(process.WaitForExit(5000), "timed-out intake worker remained alive");
            }
            catch (ArgumentException)
            {
                // The process is already gone.
            }
        }
        finally
        {
            Environment.SetEnvironmentVariable("ATELIER_INTAKE_STALL_PID", null);
            File.Delete(pidPath);
        }
    }

    [Fact]
    public async Task IntakeWorkerRejectsEvenEmptyOpeningPasswordAndRendersPlainUploads()
    {
        var workerPath = Environment.GetEnvironmentVariable("ATELIER_INTAKE_TEST_WORKER");
        if (string.IsNullOrEmpty(workerPath))
            return;
        var intake = new PdfIntake(workerPath);
        var plain = SamplePdf.TwoPages();
        Assert.Equal(2, await intake.InspectAsync(plain));
        Assert.Equal(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }, (await intake.RenderAsync(plain, 0))[..8]);
        var conversion = await intake.ConvertWordAsync("{\\rtf1\\ansi Isolated conversion}"u8.ToArray());
        Assert.Equal(1, conversion.PageCount);
        Assert.Equal(conversion.PageCount, await intake.InspectAsync(conversion.Bytes));
        using var doc = PdfDocument.Open(plain);
        var encrypted = doc.ExportEncrypted("", "owner");
        using var opensNormally = PdfDocument.Open(encrypted);
        Assert.True(opensNormally.IsEncrypted);
        var rejected = await Assert.ThrowsAsync<InvalidDataException>(() => intake.InspectAsync(encrypted));
        Assert.Contains("refuses encrypted", rejected.Message);
        var active = await Assert.ThrowsAsync<InvalidDataException>(() => intake.InspectAsync(SamplePdf.TwoPages(active: true)));
        Assert.Equal("The intake worker could not process the uploaded PDF.", active.Message);
        using var cancelled = new CancellationTokenSource();
        cancelled.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => intake.InspectAsync(plain, cancelled.Token));
    }

    [Fact]
    public void CreatesStampsMergesAndExportsRenderablePages()
    {
        using var blank = PdfComposer.Create(240, 180);
        var options = new RenderOptions { Dpi = 72 };
        Assert.Equal((240.0, 180.0), (blank.Pages[0].Width, blank.Pages[0].Height));
        using var stamped = blank.WithTextStamp(0, "APPROVED", 25, 55, 120, 35);
        using var input = PdfDocument.Open(SamplePdf.TwoPages());
        using var merged = PdfComposer.Merge(stamped, input, stamped);
        using var output = new MemoryStream();
        merged.Export(output);
        output.Position = 0;
        using var reopened = PdfDocument.Open(output);
        Assert.Equal(4, reopened.PageCount);
        Assert.Equal((100.0, 200.0), (reopened.Pages[2].Width, reopened.Pages[2].Height));
        var before = blank.GetPage(0).Render(options);
        var after = reopened.GetPage(0).Render(options);
        Assert.False(before.Pixels.SequenceEqual(after.Pixels));
        Assert.True(after.Pixels.SequenceEqual(reopened.GetPage(3).Render(options).Pixels));
        Assert.True(input.GetPage(0).Render(options).Pixels.SequenceEqual(reopened.GetPage(1).Render(options).Pixels));
        Assert.False(reopened.WasRepaired);
    }

    [Fact]
    public void PasswordAndPermissionsSurviveStampingAndCanBeRemovedOrReplaced()
    {
        using var source = PdfDocument.Open(SamplePdf.TwoPages());
        var encrypted = source.ExportEncrypted("reader", "owner", PdfPermissions.Print);
        Assert.Equal(AtelierError.Encrypted, Assert.Throws<AtelierException>(() => PdfDocument.Open(encrypted)).Error);
        Assert.Equal(AtelierError.Encrypted, Assert.Throws<AtelierException>(() => PdfSecurity.Open(encrypted, "wrong")).Error);
        using var reader = PdfSecurity.Open(encrypted, "reader");
        using var owner = PdfSecurity.Open(encrypted, "owner");
        Assert.True(reader.IsEncrypted);
        Assert.Equal(PdfPasswordAccess.User, reader.GetSecurity().Access);
        Assert.Equal(PdfPasswordAccess.Owner, owner.GetSecurity().Access);
        Assert.Equal(PdfPermissions.Print | PdfPermissions.Accessibility, reader.GetSecurity().Permissions);
        Assert.Equal(encrypted, reader.Export());
        Assert.Equal(AtelierError.Unsupported, Assert.Throws<AtelierException>(() => PdfComposer.Merge(source, owner)).Error);

        using var stamped = owner.WithTextStamp(0, "PAID", 45, 5, 50, 21);
        Assert.True(stamped.IsEncrypted);
        using var reopened = PdfSecurity.Open(stamped.Export(), "owner");
        Assert.True(reopened.IsEncrypted);
        using var plain = PdfDocument.Open(stamped.ExportUnencrypted());
        Assert.Equal(PdfPasswordAccess.Unencrypted, plain.GetSecurity().Access);
        Assert.False(plain.IsEncrypted);
        Assert.True(stamped.GetPage(0).Render().Pixels.SequenceEqual(plain.GetPage(0).Render().Pixels));

        using var permissionsOnly = PdfDocument.Open(owner.ExportEncrypted("", "new-owner", PdfPermissions.Copy));
        Assert.True(permissionsOnly.IsEncrypted);
        Assert.Equal(PdfPasswordAccess.User, permissionsOnly.GetSecurity().Access);
        Assert.True(permissionsOnly.GetSecurity().Permissions.HasFlag(PdfPermissions.Copy));
        Assert.False(permissionsOnly.GetSecurity().Permissions.HasFlag(PdfPermissions.Print));
    }

    [Fact]
    public void ReadsDocumentFacts()
    {
        using var doc = PdfDocument.Open(SamplePdf.TwoPages());
        Assert.Equal(2, doc.PageCount);
        Assert.Equal("1.7", doc.Version);
        Assert.False(doc.IsEncrypted);
        Assert.False(doc.WasRepaired);
    }

    [Fact]
    public void PageSizesAccountForRotation()
    {
        using var doc = PdfDocument.Open(SamplePdf.TwoPages());
        Assert.Equal((100.0, 50.0), (doc.Pages[0].Width, doc.Pages[0].Height));
        Assert.Equal((100.0, 200.0), (doc.Pages[1].Width, doc.Pages[1].Height));
        Assert.Equal((200, 100), doc.GetPage(0).GetPixelSize(144));
    }

    [Theory]
    [InlineData(PdfPixelFormat.Rgba8, new byte[] { 255, 0, 0, 255 })]
    [InlineData(PdfPixelFormat.Rgba8Premultiplied, new byte[] { 255, 0, 0, 255 })]
    [InlineData(PdfPixelFormat.Bgra8Premultiplied, new byte[] { 0, 0, 255, 255 })]
    public void RendersPixels(PdfPixelFormat format, byte[] red)
    {
        using var doc = PdfDocument.Open(SamplePdf.TwoPages());
        var page = doc.GetPage(0).Render(new RenderOptions { Dpi = 72, Format = format });
        Assert.Equal((100, 50, 400), (page.Width, page.Height, page.Stride));
        Assert.Equal(red, Pixel(page, 10, 10));
        Assert.Equal(new byte[] { 255, 255, 255, 255 }, Pixel(page, 60, 40));
    }

    [Fact]
    public void RendersIntoPaddedBuffer()
    {
        using var doc = PdfDocument.Open(SamplePdf.TwoPages());
        const int stride = 416;
        var buffer = new byte[stride * 50];
        doc.GetPage(0).RenderInto(buffer, stride, new RenderOptions { Dpi = 72, BackgroundArgb = 0 });
        Assert.Equal(0, buffer[40 * stride + 60 * 4 + 3]);
        Assert.Equal(255, buffer[10 * stride + 10 * 4 + 3]);
    }

    [Fact]
    public void RendersPagesInParallel()
    {
        using var doc = PdfDocument.Open(SamplePdf.TwoPages());
        var sizes = Enumerable.Range(0, 16).AsParallel()
            .Select(i => doc.GetPage(i % 2).Render().Width)
            .ToArray();
        Assert.All(sizes, w => Assert.True(w > 0));
    }

    [Fact]
    public void RejectsNonPdf()
    {
        var ex = Assert.Throws<AtelierException>(() => PdfDocument.Open("hello"u8));
        Assert.NotEqual(AtelierError.Internal, ex.Error);
        Assert.NotEmpty(ex.Message);
        Assert.Throws<AtelierException>(() => PdfDocument.Open(ReadOnlySpan<byte>.Empty));
    }

    [Fact]
    public void ReportsBadArguments()
    {
        using var doc = PdfDocument.Open(SamplePdf.TwoPages());
        var page = doc.GetPage(0);
        Assert.Equal(AtelierError.InvalidArgument,
            Assert.Throws<AtelierException>(() => page.Render(new RenderOptions { Dpi = 0 })).Error);
        Assert.Equal(AtelierError.BufferTooSmall,
            Assert.Throws<AtelierException>(() => page.RenderInto(new byte[10], 400)).Error);
        Assert.Throws<ArgumentOutOfRangeException>(() => doc.GetPage(2));
    }

    [Fact]
    public void ThrowsAfterDispose()
    {
        var doc = PdfDocument.Open(SamplePdf.TwoPages());
        var page = doc.GetPage(0);
        doc.Dispose();
        doc.Dispose();
        Assert.Throws<ObjectDisposedException>(() => page.Render());
    }

    [Fact]
    public void OpensStreamsAndFiles()
    {
        using (var doc = PdfDocument.Open(new MemoryStream(SamplePdf.TwoPages())))
        {
            Assert.Equal(2, doc.PageCount);
        }
        string path = Path.GetTempFileName();
        try
        {
            File.WriteAllBytes(path, SamplePdf.TwoPages());
            using var doc = PdfDocument.Open(path);
            Assert.Equal(2, doc.PageCount);
        }
        finally
        {
            File.Delete(path);
        }
    }

    private static byte[] Pixel(RenderedPage page, int x, int y) =>
        page.Pixels.AsSpan(y * page.Stride + x * 4, 4).ToArray();
}
