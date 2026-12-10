using Atelier.Interop;
using Atelier.Drawing;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Atelier.Editing;

/// <summary>Creates, combines, and stamps PDF documents.</summary>
public static unsafe class PdfComposer
{
    /// <summary>Creates a PDF page with positioned text, paths, and PNGs.</summary>
    public static PdfDocument Draw(PdfDrawing drawing)
    {
        ArgumentNullException.ThrowIfNull(drawing);
        var bytes = DrawingJson.Encode(drawing);
        fixed (byte* input = bytes)
        {
            AtelierBytes output = default;
            var status = NativeMethods.atelier_draw_pdf(input, (nuint)bytes.Length, &output);
            return PdfDocument.Open(Native.TakeBytes(status, output));
        }
    }

    /// <summary>Draws review marks into page content and optionally appends a separate manifest.</summary>
    public static PdfDocument ApplyReview(this PdfDocument source, PdfReviewPage[] pages, PdfDocument? manifest = null)
    {
        ArgumentNullException.ThrowIfNull(source);
        ArgumentNullException.ThrowIfNull(pages);
        var bytes = DrawingJson.Encode(pages);
        using var document = source.Acquire();
        using var appendix = manifest is null ? default : manifest.Acquire();
        fixed (byte* input = bytes)
        {
            AtelierDocument* output = null;
            var status = NativeMethods.atelier_apply_review(document.Ptr, input, (nuint)bytes.Length,
                appendix.Ptr, &output);
            return PdfDocument.TakeDocument(status, output);
        }
    }
    /// <summary>Appends a manifest's pages to a copy that retains the base document's settings and security.</summary>
    public static PdfDocument AppendPages(this PdfDocument document, PdfDocument manifest)
    {
        ArgumentNullException.ThrowIfNull(document);
        ArgumentNullException.ThrowIfNull(manifest);
        using var source = document.Acquire();
        using var pages = manifest.Acquire();
        AtelierDocument* result = null;
        var status = NativeMethods.atelier_document_append(source.Ptr, pages.Ptr, &result);
        return PdfDocument.TakeDocument(status, result);
    }

    /// <summary>
    /// Draws a vector overlay clipped to a rectangle, in unrotated PDF points. Supply x/y pairs.
    /// A positive stroke width draws a polyline. Zero closes and fills a polygon.
    /// </summary>
    public static PdfDocument WithClippedOverlay(this PdfDocument document, int pageIndex,
        PdfClip clip, ReadOnlySpan<double> coordinates, uint rgb = 0, double strokeWidth = 0)
    {
        ArgumentNullException.ThrowIfNull(document);
        ArgumentOutOfRangeException.ThrowIfNegative(pageIndex);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(pageIndex, document.PageCount);
        var bounds = new AtelierClip { x = clip.X, y = clip.Y, width = clip.Width, height = clip.Height };
        using var source = document.Acquire();
        fixed (double* points = coordinates)
        {
            AtelierDocument* result = null;
            var status = NativeMethods.atelier_document_overlay(source.Ptr, (uint)pageIndex, bounds,
                points, (nuint)coordinates.Length, rgb, strokeWidth, &result);
            return PdfDocument.TakeDocument(status, result);
        }
    }

    /// <summary>Draws a clipped path using fractions of the visible, rotated page from its top left.</summary>
    public static PdfDocument WithNormalizedOverlay(this PdfDocument document, int pageIndex,
        PdfClip clip, ReadOnlySpan<double> coordinates, uint rgb = 0, double strokeWidth = 0)
    {
        ArgumentNullException.ThrowIfNull(document);
        var page = document.GetPage(pageIndex);
        var bounds = PdfBounds(page, clip);
        if ((coordinates.Length & 1) != 0 || coordinates.Length > 200_000)
            throw new ArgumentException("Supply at most 100,000 x/y pairs.", nameof(coordinates));
        var points = new double[coordinates.Length];
        for (int i = 0; i < points.Length; i += 2)
            (points[i], points[i + 1]) = page.Geometry.FromNormalizedTopLeft(coordinates[i], coordinates[i + 1]);
        return document.WithClippedOverlay(pageIndex, bounds, points, rgb, strokeWidth);
    }

    /// <summary>Adds a clipped 45-degree hatch inside a normalized top-left rectangle.</summary>
    public static PdfDocument WithHatchedBand(this PdfDocument document, int pageIndex,
        PdfClip band, double spacingPoints = 6, double strokeWidthPoints = 1, uint rgb = 0xff0000)
    {
        ArgumentNullException.ThrowIfNull(document);
        var page = document.GetPage(pageIndex);
        _ = PdfBounds(page, band);
        if (!double.IsFinite(spacingPoints) || spacingPoints < 0.5 ||
            !double.IsFinite(strokeWidthPoints) || strokeWidthPoints <= 0)
            throw new ArgumentOutOfRangeException(nameof(spacingPoints), "Hatch spacing and stroke width must be positive.");
        double width = band.Width * page.Width;
        double height = band.Height * page.Height;
        double margin = strokeWidthPoints * 2;
        double count = Math.Ceiling((width + height) / spacingPoints) + 1;
        if (!double.IsFinite(count) || count > 50_000)
            throw new ArgumentOutOfRangeException(nameof(spacingPoints), "Too many hatch lines.");
        var points = new double[(int)count * 4];
        for (int i = 0; i < (int)count; i++)
        {
            double x = band.X + (i * spacingPoints - height) / page.Width;
            int a = i * 4 + (i % 2 == 0 ? 0 : 2);
            int b = i * 4 + (i % 2 == 0 ? 2 : 0);
            // Connect alternate lines outside the clip so only the hatch is visible.
            points[a] = x - margin / page.Width;
            points[a + 1] = band.Y - margin / page.Height;
            points[b] = x + (height + margin) / page.Width;
            points[b + 1] = band.Y + band.Height + margin / page.Height;
        }
        return document.WithNormalizedOverlay(pageIndex, band, points, rgb, strokeWidthPoints);
    }

    /// <summary>Stamps upright review text at a normalized top-left position on the visible page.</summary>
    public static PdfDocument WithReviewStamp(this PdfDocument document, int pageIndex,
        string text, PdfClip rectangle, uint rgb = 0)
    {
        ArgumentNullException.ThrowIfNull(document);
        ArgumentNullException.ThrowIfNull(text);
        var bounds = PdfBounds(document.GetPage(pageIndex), rectangle);
        var box = new AtelierClip { x = bounds.X, y = bounds.Y, width = bounds.Width, height = bounds.Height };
        var bytes = Encoding.UTF8.GetBytes(text);
        using var source = document.Acquire();
        fixed (byte* input = bytes)
        {
            AtelierDocument* result = null;
            var status = NativeMethods.atelier_document_review_stamp(source.Ptr, (uint)pageIndex,
                box, rgb, input, (nuint)bytes.Length, &result);
            return PdfDocument.TakeDocument(status, result);
        }
    }

    private static PdfClip PdfBounds(PdfPage page, PdfClip normalized)
    {
        double right = normalized.X + normalized.Width;
        double bottom = normalized.Y + normalized.Height;
        if (!(normalized.X >= 0 && normalized.Y >= 0 && right <= 1 && bottom <= 1 &&
            normalized.Width > 0 && normalized.Height > 0))
            throw new ArgumentOutOfRangeException(nameof(normalized), "The rectangle must lie in the visible page's unit square.");
        var a = page.Geometry.FromNormalizedTopLeft(normalized.X, normalized.Y);
        var b = page.Geometry.FromNormalizedTopLeft(right, bottom);
        return new PdfClip(Math.Min(a.X, b.X), Math.Min(a.Y, b.Y),
            Math.Abs(a.X - b.X), Math.Abs(a.Y - b.Y));
    }

    /// <summary>
    /// Returns a copy with a text or image watermark in visible page coordinates.
    /// Page indices are zero-based. Omit them to watermark every page.
    /// </summary>
    public static PdfDocument WithWatermark(this PdfDocument document, PdfWatermark watermark,
        IReadOnlyList<int>? pageIndices = null)
    {
        ArgumentNullException.ThrowIfNull(document);
        ArgumentNullException.ThrowIfNull(watermark);
        var indices = pageIndices?.ToArray();
        if (indices is not null)
        {
            ArgumentOutOfRangeException.ThrowIfZero(indices.Length, nameof(pageIndices));
            int count = document.PageCount;
            foreach (int index in indices)
            {
                ArgumentOutOfRangeException.ThrowIfNegative(index, nameof(pageIndices));
                ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(index, count, nameof(pageIndices));
            }
        }
        var request = new WatermarkRequest(watermark, indices);
        var bytes = JsonSerializer.SerializeToUtf8Bytes(request, EditingJsonContext.Default.WatermarkRequest);
        using var source = document.Acquire();
        fixed (byte* input = bytes)
        {
            AtelierDocument* result = null;
            var status = NativeMethods.atelier_document_watermark(source.Ptr, input, (nuint)bytes.Length, &result);
            return PdfDocument.TakeDocument(status, result);
        }
    }

    /// <summary>Creates a new single-page PDF. Dimensions are in points.</summary>
    public static PdfDocument Create(double width = 612, double height = 792)
    {
        AtelierBytes bytes = default;
        var status = NativeMethods.atelier_document_create(width, height, &bytes);
        return PdfDocument.Open(Native.TakeBytes(status, bytes));
    }

    /// <summary>
    /// Copies pages into a new PDF in input order. Document-level metadata,
    /// outlines, and interactive form behavior are outside this page merge.
    /// Export encrypted inputs as unencrypted copies before merging.
    /// </summary>
    public static PdfDocument Merge(params PdfDocument[] documents) => PdfDocument.Open(MergeDocuments(documents));

    /// <summary>Merges PDF byte arrays into a new PDF byte array in the given order.</summary>
    public static byte[] MergeBytes(params byte[][] inputs)
    {
        ArgumentNullException.ThrowIfNull(inputs);
        var documents = new PdfDocument[inputs.Length];
        try
        {
            for (int i = 0; i < inputs.Length; i++)
            {
                var input = inputs[i];
                ArgumentNullException.ThrowIfNull(input);
                documents[i] = PdfDocument.Open(input);
            }
            return MergeDocuments(documents);
        }
        finally
        {
            foreach (var document in documents)
                document?.Dispose();
        }
    }

    private static byte[] MergeDocuments(PdfDocument[] documents)
    {
        ArgumentNullException.ThrowIfNull(documents);
        ArgumentOutOfRangeException.ThrowIfZero(documents.Length);
        var handles = new DocumentHandle[documents.Length];
        var pointers = new nint[documents.Length];
        try
        {
            for (var i = 0; i < documents.Length; i++)
            {
                var document = documents[i];
                ArgumentNullException.ThrowIfNull(document);
                var handle = document.Handle;
                bool acquired = false;
                handle.DangerousAddRef(ref acquired);
                handles[i] = handle;
                pointers[i] = handle.DangerousGetHandle();
            }
            fixed (nint* list = pointers)
            {
                AtelierBytes bytes = default;
                var status = NativeMethods.atelier_document_merge((AtelierDocument**)list, (nuint)pointers.Length, &bytes);
                return Native.TakeBytes(status, bytes);
            }
        }
        finally
        {
            foreach (var handle in handles)
                handle?.DangerousRelease();
        }
    }

    /// <summary>
    /// Returns a copy with a printable text annotation. The bounds use unrotated PDF
    /// coordinates in points with the origin at bottom left. RGB is 0xRRGGBB.
    /// </summary>
    public static PdfDocument WithTextStamp(this PdfDocument document, int pageIndex, string text, double x, double y,
        double width, double height, uint rgb = 0)
    {
        ArgumentNullException.ThrowIfNull(document);
        ArgumentOutOfRangeException.ThrowIfNegative(pageIndex);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(pageIndex, document.PageCount);
        ArgumentNullException.ThrowIfNull(text);
        var bytes = Encoding.UTF8.GetBytes(text);
        using var doc = document.Acquire();
        fixed (byte* p = bytes)
        {
            AtelierDocument* stamped = null;
            var status = NativeMethods.atelier_document_stamp_text(
                doc.Ptr, (uint)pageIndex, x, y, width, height, rgb, p, (nuint)bytes.Length, &stamped);
            return PdfDocument.TakeDocument(status, stamped);
        }
    }
}

internal sealed record WatermarkRequest(PdfWatermark Watermark, int[]? PageIndices);

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase)]
[JsonSerializable(typeof(WatermarkRequest))]
internal partial class EditingJsonContext : JsonSerializerContext { }
