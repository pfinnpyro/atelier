using System.Text.Json.Serialization;

namespace Atelier;

/// <summary>A rectangle expressed as fractions of the visible page from its top left.</summary>
/// <param name="X">Left edge.</param>
/// <param name="Y">Top edge.</param>
/// <param name="Width">Width.</param>
/// <param name="Height">Height.</param>
public readonly record struct PdfWatermarkBounds(double X, double Y, double Width, double Height);

/// <summary>A text or image watermark that fits inside a rectangle on the visible page.</summary>
public sealed class PdfWatermark
{
    /// <summary>Single-line text, when this is a text watermark.</summary>
    public string? Text { get; init; }

    /// <summary>PNG or JPEG bytes, when this is an image watermark.</summary>
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public byte[]? Image { get; init; }

    /// <summary>Font family for text watermarks.</summary>
    public string Font { get; init; } = "Arial";

    /// <summary>Font size in points.</summary>
    public double FontSize { get; init; } = 32;

    /// <summary>Use bold, italic, or underlined text.</summary>
    public bool Bold { get; init; }
    /// <summary>Use an italic font face.</summary>
    public bool Italic { get; init; }
    /// <summary>Underline the text.</summary>
    public bool Underline { get; init; }

    /// <summary>Text color as 0xRRGGBB.</summary>
    public uint Color { get; init; } = 0x404040;

    /// <summary>Draw borders on the selected edges of the watermark tile.</summary>
    public bool BorderTop { get; init; }
    /// <summary>Draw a bottom border.</summary>
    public bool BorderBottom { get; init; }
    /// <summary>Draw a left border.</summary>
    public bool BorderLeft { get; init; }
    /// <summary>Draw a right border.</summary>
    public bool BorderRight { get; init; }
    /// <summary>Border color as 0xRRGGBB.</summary>
    public uint BorderColor { get; init; } = 0x404040;
    /// <summary>Stroke the complete watermark outline.</summary>
    public bool Stroke { get; init; }
    /// <summary>Stroke color as 0xRRGGBB.</summary>
    public uint StrokeColor { get; init; } = 0x404040;
    /// <summary>Border and outline width in points.</summary>
    public double StrokeWidth { get; init; } = 1;
    /// <summary>Fill the watermark tile background.</summary>
    public bool Background { get; init; }
    /// <summary>Background color as 0xRRGGBB.</summary>
    public uint BackgroundColor { get; init; } = 0xffffff;

    /// <summary>Number of repeated watermark marks across and down the tile.</summary>
    public int RepeatHorizontal { get; init; } = 1;
    /// <summary>Number of repeated watermark marks down the tile.</summary>
    public int RepeatVertical { get; init; } = 1;
    /// <summary>Horizontal spacing between repeated marks in points.</summary>
    public double HorizontalStep { get; init; }
    /// <summary>Vertical spacing between repeated marks in points.</summary>
    public double VerticalStep { get; init; }

    /// <summary>Append page metadata to the watermark text.</summary>
    public bool IncludePageNumber { get; init; }
    /// <summary>Append the document page count.</summary>
    public bool IncludePageCount { get; init; }
    /// <summary>Append the generation timestamp.</summary>
    public bool IncludeTimestamp { get; init; }

    /// <summary>Rectangle within which to center and fit the rotated watermark.</summary>
    public PdfWatermarkBounds Bounds { get; init; } = new(0.1, 0.2, 0.8, 0.6);

    /// <summary>Alpha multiplier from zero (transparent) to one (opaque).</summary>
    public double Opacity { get; init; } = 0.25;

    /// <summary>Clockwise rotation in degrees relative to the visible page.</summary>
    public double Rotation { get; init; }

    /// <summary>Draw above page content when true, or below it when false.</summary>
    public bool Foreground { get; init; } = true;
}
