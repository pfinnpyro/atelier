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

    /// <summary>Text color as 0xRRGGBB.</summary>
    public uint Color { get; init; } = 0x404040;

    /// <summary>Rectangle within which to center and fit the rotated watermark.</summary>
    public PdfWatermarkBounds Bounds { get; init; } = new(0.1, 0.2, 0.8, 0.6);

    /// <summary>Alpha multiplier from zero (transparent) to one (opaque).</summary>
    public double Opacity { get; init; } = 0.25;

    /// <summary>Clockwise rotation in degrees relative to the visible page.</summary>
    public double Rotation { get; init; }

    /// <summary>Draw above page content when true, or below it when false.</summary>
    public bool Foreground { get; init; } = true;
}
