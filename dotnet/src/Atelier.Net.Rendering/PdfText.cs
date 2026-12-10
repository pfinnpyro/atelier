using System.Text.Json;
using System.Text.Json.Serialization;
using Atelier.Interop;

namespace Atelier.Rendering;

/// <summary>A page's text, for search, indexing and layout comparison.</summary>
/// <param name="Text">Plain text, one line per line of the page, in content order.</param>
/// <param name="Lines">The same lines with positions.</param>
public sealed record PdfPageText(string Text, PdfTextLine[] Lines);

/// <summary>One line of page text. Positions are unrotated PDF points with the origin at the bottom left.</summary>
/// <param name="Text">The line's text.</param>
/// <param name="X">Left edge of the first glyph.</param>
/// <param name="Y">Baseline of the first glyph.</param>
/// <param name="Width">From the first glyph's left edge to the last glyph's right edge.</param>
/// <param name="Size">Font size of the first glyph in points.</param>
/// <param name="Font">Font name of the first glyph, as the PDF names it.</param>
public sealed record PdfTextLine(string Text, double X, double Y, double Width, double Size, string Font);

/// <summary>Reads text from PDF pages.</summary>
public static unsafe class PdfTextExtraction
{
    /// <summary>Extracts the page's text and the position of each line.</summary>
    /// <exception cref="AtelierException">The engine could not read the page's content.</exception>
    public static PdfPageText ExtractText(this PdfPage page)
    {
        ArgumentNullException.ThrowIfNull(page);
        using var doc = page.Document.Acquire();
        AtelierBytes bytes = default;
        var status = NativeMethods.atelier_page_text(doc.Ptr, (uint)page.Index, &bytes);
        var json = Native.TakeBytes(status, bytes);
        return JsonSerializer.Deserialize(json, TextJsonContext.Default.PdfPageText)
            ?? throw new InvalidOperationException("The engine returned no page text.");
    }
}

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase)]
[JsonSerializable(typeof(PdfPageText))]
internal partial class TextJsonContext : JsonSerializerContext { }
