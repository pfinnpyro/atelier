namespace Atelier;

/// <summary>One page of a <see cref="PdfDocument"/>.</summary>
public sealed unsafe class PdfPage
{
    private readonly PdfDocument _document;

    internal PdfPage(PdfDocument document, int index, PdfPageGeometry geometry)
    {
        _document = document;
        Index = index;
        Geometry = geometry;
        bool sideways = geometry.Rotation is 90 or 270;
        Width = sideways ? geometry.VisibleBox.Height : geometry.VisibleBox.Width;
        Height = sideways ? geometry.VisibleBox.Width : geometry.VisibleBox.Height;
    }

    /// <summary>Page number, starting at 0.</summary>
    public int Index { get; }

    /// <summary>Page boxes and rotation used to place content precisely.</summary>
    public PdfPageGeometry Geometry { get; }

    /// <summary>Visible width in points (1/72 inch), after crop box and rotation.</summary>
    public double Width { get; }

    /// <summary>Visible height in points (1/72 inch), after crop box and rotation.</summary>
    public double Height { get; }

    internal PdfDocument Document => _document;
}
