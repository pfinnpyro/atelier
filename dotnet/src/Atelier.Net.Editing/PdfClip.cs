namespace Atelier.Editing;

/// <summary>A rectangle in the coordinate space specified by the editing operation.</summary>
/// <param name="X">Left edge in points.</param>
/// <param name="Y">Bottom edge in PDF space or top edge in normalized display space.</param>
/// <param name="Width">Width in points.</param>
/// <param name="Height">Height in points.</param>
public readonly record struct PdfClip(double X, double Y, double Width, double Height);
