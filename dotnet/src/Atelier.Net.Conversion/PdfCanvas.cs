using System.Text.Json.Serialization;

namespace Atelier.Conversion;

/// <summary>
/// A vector drawing that takes its own width and height in the flow, like an image, for charts, labels and
/// form graphics. Operations use points from the canvas's top left with y running down, and draw in order.
/// Word export embeds canvases as raster images.
/// </summary>
public sealed class PdfCanvas : PdfBlock
{
    /// <summary>Width in points. It must fit the available width.</summary>
    public required double Width { get; init; }

    /// <summary>Height in points.</summary>
    public required double Height { get; init; }

    /// <summary>Horizontal placement in the available width. Omit to inherit the cell alignment or align left.</summary>
    public PdfAlignment? Alignment { get; init; }

    /// <summary>Operations drawn in order, later ones on top.</summary>
    public PdfCanvasOperation[] Operations { get; init; } = [];
}

/// <summary>One drawing operation on a <see cref="PdfCanvas"/>.</summary>
[JsonPolymorphic(TypeDiscriminatorPropertyName = "kind")]
[JsonDerivedType(typeof(PdfCanvasLine), "line")]
[JsonDerivedType(typeof(PdfCanvasRectangle), "rectangle")]
[JsonDerivedType(typeof(PdfCanvasPolygon), "polygon")]
[JsonDerivedType(typeof(PdfCanvasEllipse), "ellipse")]
[JsonDerivedType(typeof(PdfCanvasPie), "pie")]
[JsonDerivedType(typeof(PdfCanvasText), "text")]
[JsonDerivedType(typeof(PdfCanvasImage), "image")]
[JsonDerivedType(typeof(PdfCanvasSave), "save")]
[JsonDerivedType(typeof(PdfCanvasRestore), "restore")]
[JsonDerivedType(typeof(PdfCanvasTransform), "transform")]
[JsonDerivedType(typeof(PdfCanvasClip), "clip")]
[JsonDerivedType(typeof(PdfCanvasDash), "dash")]
[JsonDerivedType(typeof(PdfCanvasOpacity), "opacity")]
public abstract class PdfCanvasOperation
{
    private protected PdfCanvasOperation() { }
}

/// <summary>Fill and outline for a shape. Give a fill, a stroke or both.</summary>
public abstract class PdfCanvasShape : PdfCanvasOperation
{
    private protected PdfCanvasShape() { }

    /// <summary>Fill colour as 0xRRGGBB.</summary>
    public uint? Fill { get; init; }

    /// <summary>Outline colour as 0xRRGGBB.</summary>
    public uint? Stroke { get; init; }

    /// <summary>Outline width in points.</summary>
    public double StrokeWidth { get; init; } = 1;

    /// <summary>Fill self-overlapping shapes with the even-odd rule instead of non-zero winding.</summary>
    public bool EvenOdd { get; init; }
}

/// <summary>A straight line. Give <see cref="PdfCanvasShape.Stroke"/>; a fill is refused.</summary>
public sealed class PdfCanvasLine : PdfCanvasShape
{
    /// <summary>Start x.</summary>
    public double X1 { get; init; }
    /// <summary>Start y.</summary>
    public double Y1 { get; init; }
    /// <summary>End x.</summary>
    public double X2 { get; init; }
    /// <summary>End y.</summary>
    public double Y2 { get; init; }
}

/// <summary>A rectangle, optionally with rounded corners.</summary>
public sealed class PdfCanvasRectangle : PdfCanvasShape
{
    /// <summary>Left edge.</summary>
    public double X { get; init; }
    /// <summary>Top edge.</summary>
    public double Y { get; init; }
    /// <summary>Width.</summary>
    public double Width { get; init; }
    /// <summary>Height.</summary>
    public double Height { get; init; }
    /// <summary>Corner radius, at most half the shorter side.</summary>
    public double Radius { get; init; }
}

/// <summary>A polyline, or a polygon when closed or filled.</summary>
public sealed class PdfCanvasPolygon : PdfCanvasShape
{
    /// <summary>x/y pairs: x0, y0, x1, y1 and so on.</summary>
    public double[] Points { get; init; } = [];
    /// <summary>Join the last point to the first. Filled polygons are always closed.</summary>
    public bool Closed { get; init; }
}

/// <summary>An ellipse inside a box.</summary>
public sealed class PdfCanvasEllipse : PdfCanvasShape
{
    /// <summary>Left edge of the box.</summary>
    public double X { get; init; }
    /// <summary>Top edge of the box.</summary>
    public double Y { get; init; }
    /// <summary>Width of the box.</summary>
    public double Width { get; init; }
    /// <summary>Height of the box.</summary>
    public double Height { get; init; }
}

/// <summary>A pie slice of the ellipse inside a box, as PDFsharp's <c>DrawPie</c> takes it.</summary>
public sealed class PdfCanvasPie : PdfCanvasShape
{
    /// <summary>Left edge of the box.</summary>
    public double X { get; init; }
    /// <summary>Top edge of the box.</summary>
    public double Y { get; init; }
    /// <summary>Width of the box.</summary>
    public double Width { get; init; }
    /// <summary>Height of the box.</summary>
    public double Height { get; init; }
    /// <summary>Degrees clockwise from three o'clock.</summary>
    public double StartAngle { get; init; }
    /// <summary>Degrees clockwise, at most 360 either way.</summary>
    public double SweepAngle { get; init; }
}

/// <summary>Where a canvas text's y coordinate falls.</summary>
public enum PdfCanvasBaseline
{
    /// <summary>The top of the text.</summary>
    Top,
    /// <summary>The text's baseline.</summary>
    Baseline,
    /// <summary>The bottom of the text.</summary>
    Bottom,
}

/// <summary>A single line of text at a point.</summary>
public sealed class PdfCanvasText : PdfCanvasOperation
{
    /// <summary>Anchor x.</summary>
    public double X { get; init; }
    /// <summary>Anchor y.</summary>
    public double Y { get; init; }
    /// <summary>Text without line breaks.</summary>
    public required string Text { get; init; }
    /// <summary>Font family. Omit for the document font.</summary>
    public string? Font { get; init; }
    /// <summary>Size in points.</summary>
    public double Size { get; init; } = 10;
    /// <summary>Bold face.</summary>
    public bool Bold { get; init; }
    /// <summary>Italic face.</summary>
    public bool Italic { get; init; }
    /// <summary>Colour as 0xRRGGBB.</summary>
    public uint Color { get; init; }
    /// <summary>Rotation in degrees counterclockwise about the anchor.</summary>
    public double Angle { get; init; }
    /// <summary>Left starts at the anchor, Center centres on it, Right ends at it. Justify is refused.</summary>
    public PdfAlignment Align { get; init; }
    /// <summary>Which part of the text sits on the anchor's y.</summary>
    public PdfCanvasBaseline Baseline { get; init; }
    /// <summary>Optional box width starting at <see cref="X"/>. Used only when <see cref="Fit"/> is not None.</summary>
    public double? BoxWidth { get; init; }
    /// <summary>Optional box height starting at <see cref="Y"/>. Used only when <see cref="Fit"/> is not None.</summary>
    public double? BoxHeight { get; init; }
    /// <summary>How the text is adjusted to the optional box.</summary>
    public PdfCanvasTextFit Fit { get; init; } = PdfCanvasTextFit.None;
}

/// <summary>How canvas text is fitted into <see cref="PdfCanvasText.BoxWidth"/> and <see cref="PdfCanvasText.BoxHeight"/>.</summary>
public enum PdfCanvasTextFit
{
    /// <summary>Do not fit: the box fields are ignored.</summary>
    None,
    /// <summary>Reduce the font size as needed to keep one line inside the box.</summary>
    Shrink,
    /// <summary>Wrap at word boundaries, then reduce the font size if the wrapped block exceeds the box.</summary>
    ShrinkAndWrap,
}

/// <summary>A PNG or JPEG stretched to a box.</summary>
public sealed class PdfCanvasImage : PdfCanvasOperation
{
    /// <summary>Encoded PNG or JPEG bytes.</summary>
    public required byte[] Data { get; init; }
    /// <summary>Left edge.</summary>
    public double X { get; init; }
    /// <summary>Top edge.</summary>
    public double Y { get; init; }
    /// <summary>Width.</summary>
    public double Width { get; init; }
    /// <summary>Height.</summary>
    public double Height { get; init; }
}

/// <summary>Remembers the transform, clip, dash and opacity until the matching <see cref="PdfCanvasRestore"/>.</summary>
public sealed class PdfCanvasSave : PdfCanvasOperation;

/// <summary>Returns to the state of the matching <see cref="PdfCanvasSave"/>. Unclosed saves are restored at the end.</summary>
public sealed class PdfCanvasRestore : PdfCanvasOperation;

/// <summary>
/// Multiplies the current transform by a matrix [a b c d e f], mapping x to a·x + c·y + e and y to b·x + d·y + f,
/// in the canvas's y-down points. Applies to everything after it until restored.
/// </summary>
public sealed class PdfCanvasTransform : PdfCanvasOperation
{
    /// <summary>The six matrix values a, b, c, d, e, f.</summary>
    public required double[] Matrix { get; init; }

    /// <summary>Moves later drawing by dx, dy.</summary>
    public static PdfCanvasTransform Translate(double dx, double dy) => new() { Matrix = [1, 0, 0, 1, dx, dy] };

    /// <summary>Scales later drawing about the origin.</summary>
    public static PdfCanvasTransform Scale(double sx, double sy) => new() { Matrix = [sx, 0, 0, sy, 0, 0] };

    /// <summary>Rotates later drawing clockwise on the page, as PDFsharp's <c>RotateAtTransform</c> does, about a point.</summary>
    public static PdfCanvasTransform Rotate(double degrees, double x = 0, double y = 0)
    {
        double r = degrees * Math.PI / 180, cos = Math.Cos(r), sin = Math.Sin(r);
        return new() { Matrix = [cos, sin, -sin, cos, x - x * cos + y * sin, y - x * sin - y * cos] };
    }
}

/// <summary>Limits later drawing to a rectangle, optionally with rounded corners, until restored.</summary>
public sealed class PdfCanvasClip : PdfCanvasOperation
{
    /// <summary>Left edge.</summary>
    public double X { get; init; }
    /// <summary>Top edge.</summary>
    public double Y { get; init; }
    /// <summary>Width.</summary>
    public double Width { get; init; }
    /// <summary>Height.</summary>
    public double Height { get; init; }
    /// <summary>Corner radius.</summary>
    public double Radius { get; init; }
}

/// <summary>Dash and gap lengths in points for later strokes. Empty draws solid lines.</summary>
public sealed class PdfCanvasDash : PdfCanvasOperation
{
    /// <summary>Alternating dash and gap lengths, at most 16.</summary>
    public double[] Pattern { get; init; } = [];
}

/// <summary>Opacity for later fills and strokes, from 0 (invisible) to 1 (opaque).</summary>
public sealed class PdfCanvasOpacity : PdfCanvasOperation
{
    /// <summary>Fill opacity, which also applies to text and images.</summary>
    public double Fill { get; init; } = 1;
    /// <summary>Stroke opacity.</summary>
    public double Stroke { get; init; } = 1;
}
