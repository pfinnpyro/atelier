using Atelier.Interop;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Atelier.Conversion;

/// <summary>The resulting PDF bytes, its page count, and converter warnings.</summary>
/// <param name="Bytes">PDF document bytes.</param>
/// <param name="PageCount">Number of generated pages.</param>
/// <param name="Warnings">Any conversion or layout warnings.</param>
public sealed record PdfConversionResult(byte[] Bytes, int PageCount, IReadOnlyList<string> Warnings);

/// <summary>The advance of a line measured in points, with any font warnings.</summary>
/// <param name="Width">The line's advance in points.</param>
/// <param name="Warnings">Font substitution or missing-character warnings.</param>
public sealed record PdfTextMeasurement(double Width, IReadOnlyList<string> Warnings);

/// <summary>Converts source documents and creates PDFs from PNGs or flowing reports.</summary>
public static unsafe class PdfConversion
{
    /// <summary>Converts DOCX, DOC, RTF, or ODT bytes supplied in memory.</summary>
    public static PdfConversionResult FromWord(ReadOnlySpan<byte> document) => Convert(0, document);

    /// <summary>Places a PNG on a page sized to the given width and height in points.</summary>
    public static PdfConversionResult FromPng(ReadOnlySpan<byte> png, double width, double height) =>
        Convert(2, png, width, height);

    /// <summary>Places a transparent PNG inside a page, with all dimensions in top-left points.</summary>
    public static PdfConversionResult FromPng(ReadOnlySpan<byte> png, double pageWidth, double pageHeight,
        double x, double y, double imageWidth, double imageHeight)
    {
        var placement = new AtelierClip { x = x, y = y, width = imageWidth, height = imageHeight };
        fixed (byte* input = png)
        {
            AtelierBytes pdf = default;
            var status = NativeMethods.atelier_convert_positioned_png(
                input, (nuint)png.Length, pageWidth, pageHeight, placement, &pdf);
            return new PdfConversionResult(Native.TakeBytes(status, pdf), 1, Array.Empty<string>());
        }
    }

    /// <summary>Measures a single line at the given font and size using the report renderer's glyph advances.</summary>
    public static PdfTextMeasurement MeasureText(string text, string font, double size) =>
        MeasureText(text, font, size, bold: false, italic: false);

    /// <summary>
    /// Measures a single line, 6 to 48 points, in the face composition uses for the same run style.
    /// The width is the sum of glyph advances, without kerning.
    /// </summary>
    public static PdfTextMeasurement MeasureText(string text, string font, double size, bool bold, bool italic)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(font);
        var content = Encoding.UTF8.GetBytes(text);
        var family = Encoding.UTF8.GetBytes(font);
        fixed (byte* chars = content)
        fixed (byte* name = family)
        {
            double advance = 0;
            AtelierBytes messages = default;
            var status = NativeMethods.atelier_measure_text_styled(chars, (nuint)content.Length, name,
                (nuint)family.Length, size, (bold ? 1u : 0u) | (italic ? 2u : 0u), &advance, &messages);
            var json = Native.TakeBytes(status, messages);
            return new PdfTextMeasurement(advance, JsonSerializer.Deserialize(json,
                ConversionJsonContext.Default.StringArray) ?? []);
        }
    }

    /// <summary>Lays out a report with text, a repeated header, and a paginating table.</summary>
    public static PdfConversionResult FromReport(PdfReport report)
    {
        ArgumentNullException.ThrowIfNull(report);
        return Convert(1, JsonSerializer.SerializeToUtf8Bytes(report, ConversionJsonContext.Default.PdfReport));
    }

    /// <summary>Composes a PDF from typed flowing content and page settings.</summary>
    public static PdfConversionResult Compose(PdfComposition composition)
    {
        ArgumentNullException.ThrowIfNull(composition);
        return Convert(3, JsonSerializer.SerializeToUtf8Bytes(composition, ConversionJsonContext.Default.PdfComposition));
    }

    private static PdfConversionResult Convert(int mode, ReadOnlySpan<byte> data, double width = 0, double height = 0)
    {
        fixed (byte* input = data)
        {
            AtelierBytes pdf = default, warnings = default;
            uint pages = 0;
            var status = NativeMethods.atelier_convert_pdf(mode, input, (nuint)data.Length,
                width, height, &pdf, &pages, &warnings);
            try
            {
                Native.Check(status);
                var messages = JsonSerializer.Deserialize(
                    new ReadOnlySpan<byte>(warnings.data, checked((int)warnings.len)),
                    ConversionJsonContext.Default.StringArray) ?? [];
                return new PdfConversionResult(
                    new ReadOnlySpan<byte>(pdf.data, checked((int)pdf.len)).ToArray(),
                    checked((int)pages), messages);
            }
            finally
            {
                NativeMethods.atelier_bytes_free(warnings.data, warnings.len);
                NativeMethods.atelier_bytes_free(pdf.data, pdf.len);
            }
        }
    }
}

/// <summary>Content for a US Letter report laid out automatically across pages.</summary>
public sealed class PdfReport
{
    /// <summary>PDF document title.</summary>
    public string Title { get; init; } = "";
    /// <summary>Text at the top of each page.</summary>
    public string Header { get; init; } = "";
    /// <summary>Text at the bottom of each page.</summary>
    public string Footer { get; init; } = "";
    /// <summary>Requested font family. The result includes substitution warnings.</summary>
    public string Font { get; init; } = "Times New Roman";
    /// <summary>Font size in points, from 6 to 36.</summary>
    public double FontSize { get; init; } = 10;
    /// <summary>Paragraphs in order before the optional table.</summary>
    public string[] Paragraphs { get; init; } = [];
    /// <summary>Column headings, repeated when the table continues.</summary>
    public string[] Columns { get; init; } = [];
    /// <summary>Table cells, one array per row.</summary>
    public string[][] Rows { get; init; } = [];
    /// <summary>Additional sections, each starting a new page and sharing the header and footer.</summary>
    public PdfReportSection[] Sections { get; init; } = [];
}

/// <summary>A report section with paragraphs and an optional paginating table.</summary>
public sealed class PdfReportSection
{
    /// <summary>Paragraphs in order before the optional table.</summary>
    public string[] Paragraphs { get; init; } = [];
    /// <summary>Column headings, repeated when the table continues.</summary>
    public string[] Columns { get; init; } = [];
    /// <summary>Table cells, one array per row.</summary>
    public string[][] Rows { get; init; } = [];
}

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase)]
[JsonSerializable(typeof(PdfReport))]
[JsonSerializable(typeof(PdfComposition))]
[JsonSerializable(typeof(string[]))]
internal partial class ConversionJsonContext : JsonSerializerContext { }
