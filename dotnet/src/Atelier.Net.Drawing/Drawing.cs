using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.Json.Serialization;

[assembly: InternalsVisibleTo("Atelier.Net.Editing")]
[assembly: InternalsVisibleTo("Atelier.Net.Intake")]

namespace Atelier.Drawing;

/// <summary>A page of caller-positioned drawing commands in displayed top-left points.</summary>
/// <param name="Width">Displayed page width.</param>
/// <param name="Height">Displayed page height.</param>
/// <param name="Commands">Commands in painting order.</param>
public sealed record PdfDrawing(double Width, double Height, IReadOnlyList<PdfDrawingCommand> Commands)
{
    /// <summary>An optional title when the drawing is made into a new PDF.</summary>
    public string Title { get; init; } = "";
}

/// <summary>The drawing for one zero-based page of a review.</summary>
/// <param name="Page">Zero-based source page index.</param>
/// <param name="Drawing">Drawing with the source page's displayed width and height.</param>
public sealed record PdfReviewPage(int Page, PdfDrawing Drawing);

/// <summary>The displayed geometry used when positioning a review drawing.</summary>
/// <param name="Page">Zero-based source page index.</param>
/// <param name="Width">Displayed crop width in points.</param>
/// <param name="Height">Displayed crop height in points.</param>
public sealed record PdfReviewGeometry(int Page, double Width, double Height);

/// <summary>A selectable text box, clipped path, or positioned PNG.</summary>
[JsonPolymorphic(TypeDiscriminatorPropertyName = "kind")]
[JsonDerivedType(typeof(PdfTextBox), "textBox")]
[JsonDerivedType(typeof(PdfDrawPath), "path")]
[JsonDerivedType(typeof(PdfDrawPng), "png")]
public abstract record PdfDrawingCommand;

/// <summary>A measured, wrapped text box. Color values are 0xRRGGBB.</summary>
/// <param name="Bounds">Left, top, width, and height in points.</param>
/// <param name="Text">Selectable text. Long text wraps to fit the width.</param>
public sealed record PdfTextBox(double[] Bounds, string Text) : PdfDrawingCommand
{
    /// <summary>Font family to resolve and embed.</summary>
    public string Font { get; init; } = "Arial";
    /// <summary>Font size in points.</summary>
    public double FontSize { get; init; } = 10;
    /// <summary>Use a bold face.</summary>
    public bool Bold { get; init; }
    /// <summary>Text color.</summary>
    public uint Color { get; init; }
    /// <summary>Optional background color.</summary>
    public uint? Fill { get; init; }
    /// <summary>Optional border color.</summary>
    public uint? Border { get; init; }
    /// <summary>Border width in points.</summary>
    public double BorderWidth { get; init; } = 1;
    /// <summary>Inset from the box's edges in points.</summary>
    public double Padding { get; init; } = 4;
}

/// <summary>A styled polyline or polygon with an optional rectangular clip.</summary>
/// <param name="Points">Top-left x/y pairs in points.</param>
public sealed record PdfDrawPath(double[][] Points) : PdfDrawingCommand
{
    /// <summary>Close the path before painting.</summary>
    public bool Closed { get; init; }
    /// <summary>Optional polygon fill in 0xRRGGBB.</summary>
    public uint? Fill { get; init; }
    /// <summary>Optional stroke in 0xRRGGBB.</summary>
    public uint? Stroke { get; init; }
    /// <summary>Stroke width in points.</summary>
    public double StrokeWidth { get; init; } = 1;
    /// <summary>Optional left, top, width, and height in points.</summary>
    public double[]? Clip { get; init; }
}

/// <summary>A positioned, transparent PNG.</summary>
/// <param name="Bounds">Left, top, width, and height in points.</param>
/// <param name="Bytes">PNG file bytes.</param>
public sealed record PdfDrawPng(double[] Bounds, IReadOnlyList<byte> Bytes) : PdfDrawingCommand;

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase)]
[JsonSerializable(typeof(PdfDrawing))]
[JsonSerializable(typeof(PdfReviewPage[]))]
[JsonSerializable(typeof(PdfReviewGeometry[]))]
internal partial class DrawingJson : JsonSerializerContext
{
    internal const int Limit = 4 * 1024 * 1024;

    internal static byte[] Encode(PdfDrawing page) =>
        CheckLength(JsonSerializer.SerializeToUtf8Bytes(page, Default.PdfDrawing));

    internal static byte[] Encode(PdfReviewPage[] pages) =>
        CheckLength(JsonSerializer.SerializeToUtf8Bytes(pages, Default.PdfReviewPageArray));

    private static byte[] CheckLength(byte[] bytes)
    {
        if (bytes.Length > Limit)
            throw new ArgumentException("Drawing instructions exceed 4 MiB.");
        return bytes;
    }
}
