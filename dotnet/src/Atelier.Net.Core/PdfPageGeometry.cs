namespace Atelier;

/// <summary>A page rectangle in original PDF user-space points.</summary>
/// <param name="X">Left edge.</param>
/// <param name="Y">Bottom edge.</param>
/// <param name="Width">Width in points.</param>
/// <param name="Height">Height in points.</param>
public readonly record struct PdfPageBox(double X, double Y, double Width, double Height);

/// <summary>Inherited boxes and rotation, plus the visible box used for rendering.</summary>
/// <param name="MediaBox">Effective media box in PDF user space.</param>
/// <param name="CropBox">Declared or inherited crop box, if present.</param>
/// <param name="VisibleBox">Crop box clipped to the media box.</param>
/// <param name="RawRotation">Inherited or declared rotation before normalization.</param>
/// <param name="Rotation">Clockwise display rotation in degrees.</param>
public readonly record struct PdfPageGeometry(PdfPageBox MediaBox, PdfPageBox? CropBox,
    PdfPageBox VisibleBox, long RawRotation, int Rotation)
{
    /// <summary>Maps a point from the displayed top-left unit square to original PDF user space.</summary>
    public (double X, double Y) FromNormalizedTopLeft(double x, double y)
    {
        if (!double.IsFinite(x) || !double.IsFinite(y))
            throw new ArgumentException("Page coordinates must be finite.");
        var box = VisibleBox;
        var (u, v) = Rotation switch
        {
            90 => (y, x),
            180 => (1 - x, y),
            270 => (1 - y, 1 - x),
            _ => (x, 1 - y),
        };
        return (box.X + u * box.Width, box.Y + v * box.Height);
    }
}
