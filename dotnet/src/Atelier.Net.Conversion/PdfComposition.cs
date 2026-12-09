using System.Text.Json.Serialization;

namespace Atelier.Conversion;

/// <summary>An ordered document specification for <see cref="PdfConversion.Compose"/>.</summary>
public sealed class PdfComposition
{
    /// <summary>Document metadata title.</summary>
    public string Title { get; init; } = "";

    /// <summary>Default font family. The result reports substitutions.</summary>
    public string Font { get; init; } = "Times New Roman";

    /// <summary>Default font size in points.</summary>
    public double FontSize { get; init; } = 10;

    /// <summary>Default page margins in points, used when a section supplies no override.</summary>
    public PdfThickness Margins { get; init; } = new(72);

    /// <summary>Sections in document order. Each starts on a new page.</summary>
    public PdfSection[] Sections { get; init; } = [new()];

    /// <summary>Default watermark for every generated page.</summary>
    public PdfWatermark? Watermark { get; init; }
}

/// <summary>A section with independent page geometry and repeating content.</summary>
public sealed class PdfSection
{
    /// <summary>Page width in points.</summary>
    public double Width { get; init; } = 612;

    /// <summary>Page height in points.</summary>
    public double Height { get; init; } = 792;

    /// <summary>Page margin override in points. Omit to inherit the document margins.</summary>
    [JsonIgnore]
    public PdfThickness Margins
    {
        get => MarginOverride ?? new PdfThickness(72);
        init => MarginOverride = value;
    }

    [JsonInclude]
    [JsonPropertyName("margins")]
    internal PdfThickness? MarginOverride { get; init; }

    /// <summary>Paragraph repeated above the body of each page.</summary>
    public PdfParagraph? Header { get; init; }

    /// <summary>Paragraph repeated below the body of each page.</summary>
    public PdfParagraph? Footer { get; init; }

    /// <summary>Blocks in reading order.</summary>
    public PdfBlock[] Blocks { get; init; } = [];

    /// <summary>Optional replacement for the document watermark on this section's pages.</summary>
    public PdfWatermark? Watermark { get; init; }

    /// <summary>Suppress the watermark on all pages of this section.</summary>
    public bool SuppressWatermark { get; init; }
}

/// <summary>Four edge distances in points.</summary>
/// <param name="Top">Top distance.</param>
/// <param name="Left">Left distance.</param>
/// <param name="Bottom">Bottom distance.</param>
/// <param name="Right">Right distance.</param>
public readonly record struct PdfThickness(double Top, double Left, double Bottom, double Right)
{
    /// <summary>Uses the same distance on every edge.</summary>
    public PdfThickness(double uniform) : this(uniform, uniform, uniform, uniform) { }
}

/// <summary>A block of flowing content.</summary>
[JsonPolymorphic(TypeDiscriminatorPropertyName = "kind")]
[JsonDerivedType(typeof(PdfParagraph), "paragraph")]
[JsonDerivedType(typeof(PdfImage), "image")]
[JsonDerivedType(typeof(PdfList), "list")]
[JsonDerivedType(typeof(PdfTable), "table")]
[JsonDerivedType(typeof(PdfSignatureBlock), "signature")]
public abstract class PdfBlock
{
    private protected PdfBlock() { }
}

/// <summary>A flowing paragraph of individually styled runs.</summary>
public sealed class PdfParagraph : PdfBlock
{
    /// <summary>Creates an empty paragraph or a paragraph initialized through its properties.</summary>
    public PdfParagraph() { }

    /// <summary>Creates a paragraph with one run in the document's default style.</summary>
    public PdfParagraph(string text) => Runs = [new(text)];

    /// <summary>Text runs in reading order.</summary>
    public PdfTextRun[] Runs { get; init; } = [];

    /// <summary>Indentation and spacing for the paragraph.</summary>
    public PdfParagraphFormat Format { get; init; } = new();
}

/// <summary>Text that shares a font and visual style.</summary>
/// <param name="Text">Text, with newlines for explicit line breaks.</param>
public sealed record PdfTextRun(string Text)
{
    /// <summary>Font family override.</summary>
    public string? Font { get; init; }

    /// <summary>Font size override in points.</summary>
    public double? FontSize { get; init; }

    /// <summary>Use a bold face.</summary>
    public bool Bold { get; init; }

    /// <summary>Use an italic face.</summary>
    public bool Italic { get; init; }

    /// <summary>Draw an underline.</summary>
    public bool Underline { get; init; }

    /// <summary>Text color as 0xRRGGBB.</summary>
    public uint? Color { get; init; }

    /// <summary>Highlight behind this run as 0xRRGGBB.</summary>
    public uint? Highlight { get; init; }

    /// <summary>Optional absolute HTTP, HTTPS, FTP, mailto, or telephone hyperlink.</summary>
    public string? Hyperlink { get; init; }
}

/// <summary>Indentation and spacing shared by paragraphs and list items.</summary>
public sealed class PdfParagraphFormat
{
    /// <summary>Text alignment. Omit to inherit the cell or column alignment, or left-align body text.</summary>
    public PdfAlignment? Alignment { get; init; }

    /// <summary>Left indent in points.</summary>
    public double LeftIndent { get; init; }

    /// <summary>Right indent in points.</summary>
    public double RightIndent { get; init; }

    /// <summary>First-line offset from the continuation indent. A negative value creates a hanging indent.</summary>
    public double FirstLineIndent { get; init; }

    /// <summary>Space before the paragraph in points.</summary>
    public double SpaceBefore { get; init; }

    /// <summary>Space after the paragraph in points.</summary>
    public double SpaceAfter { get; init; } = 6;

    /// <summary>Multiplier of natural line height. One is single spacing.</summary>
    public double LineSpacing { get; init; } = 1;
}

/// <summary>A flowing PNG or JPEG that preserves its aspect ratio.</summary>
public sealed class PdfImage : PdfBlock
{
    /// <summary>Fits an image within the specified point dimensions and available width.</summary>
    public PdfImage(byte[] data, double width, double height)
    {
        ArgumentNullException.ThrowIfNull(data);
        Data = data;
        Width = width;
        Height = height;
    }

    /// <summary>Encoded PNG or JPEG bytes.</summary>
    public byte[] Data { get; }

    /// <summary>Maximum image width in points.</summary>
    public double Width { get; }

    /// <summary>Maximum image height in points.</summary>
    public double Height { get; }
}

/// <summary>A list with up to 32 levels of indentation and independent counters.</summary>
public sealed class PdfList : PdfBlock
{
    /// <summary>Items in reading order, starting at level zero and deepening one level at a time.</summary>
    public PdfListItem[] Items { get; init; } = [];

    /// <summary>Marker formats by level. Unspecified levels use bullets.</summary>
    public PdfListLevel[] Levels { get; init; } = [];

    /// <summary>Additional left inset per level in points.</summary>
    public double LevelIndent { get; init; } = 12;
}

/// <summary>A paragraph and its zero-based list level.</summary>
/// <param name="Level">Level from 0 to 31.</param>
/// <param name="Paragraph">Item text, formatting, and spacing.</param>
public sealed record PdfListItem(int Level, PdfParagraph Paragraph);

/// <summary>A marker format for a list level.</summary>
public sealed class PdfListLevel
{
    /// <summary>Ordered or unordered marker format.</summary>
    public PdfListMarker Marker { get; init; }

    /// <summary>First number at this level for each new parent.</summary>
    public uint Start { get; init; } = 1;

    /// <summary>Marker text for a bulleted level.</summary>
    public string Bullet { get; init; } = "•";
}

/// <summary>List marker styles.</summary>
public enum PdfListMarker
{
    /// <summary>Customizable bullet text.</summary>
    Bullet,
    /// <summary>Decimal numbers.</summary>
    Decimal,
    /// <summary>Uppercase Roman numerals.</summary>
    UpperRoman,
    /// <summary>Lowercase Roman numerals.</summary>
    LowerRoman,
    /// <summary>Uppercase letters.</summary>
    UpperLetter,
    /// <summary>Lowercase letters.</summary>
    LowerLetter,
}

/// <summary>Horizontal alignment in the available width.</summary>
public enum PdfAlignment
{
    /// <summary>Align to the left edge.</summary>
    Left,
    /// <summary>Center the content.</summary>
    Center,
    /// <summary>Align to the right edge.</summary>
    Right,
    /// <summary>Justify wrapped lines of text.</summary>
    Justify,
}

/// <summary>A paginating table with rich cells.</summary>
public sealed class PdfTable : PdfBlock
{
    /// <summary>Number of columns each row covers.</summary>
    public required int ColumnCount { get; init; }

    /// <summary>Relative column widths. Omit for equal widths.</summary>
    public double[]? ColumnWeights { get; init; }

    /// <summary>Default alignment per column. A spanning cell uses its starting column.</summary>
    public PdfAlignment[]? ColumnAlignments { get; init; }

    /// <summary>Rows in order, including the header rows.</summary>
    public required PdfTableRow[] Rows { get; init; }

    /// <summary>Number of leading rows to repeat on continuation pages.</summary>
    public int HeaderRows { get; init; }
}

/// <summary>Cells covering one table row.</summary>
/// <param name="Cells">Cells in left-to-right order.</param>
public sealed record PdfTableRow(PdfTableCell[] Cells);

/// <summary>A table cell containing paragraphs, lists, images, or a nested table with no further tables.</summary>
public sealed class PdfTableCell
{
    /// <summary>Optional override of the starting column alignment.</summary>
    public PdfAlignment? Alignment { get; init; }

    /// <summary>Cell content in reading order.</summary>
    public PdfBlock[] Blocks { get; init; } = [];

    /// <summary>Number of consecutive columns occupied by the cell.</summary>
    public int ColumnSpan { get; init; } = 1;

    /// <summary>Number of consecutive rows occupied by the cell. Omit the covered cells from later rows.</summary>
    public int RowSpan { get; init; } = 1;

    /// <summary>Cell background color as 0xRRGGBB.</summary>
    public uint? Shading { get; init; }

    /// <summary>Space between the cell edge and its content in points.</summary>
    public PdfThickness Padding { get; init; } = new(4);

    /// <summary>Independently configurable edges.</summary>
    public PdfCellBorders Borders { get; init; } = new();
}

/// <summary>Border controls for the four edges of a table cell.</summary>
public sealed class PdfCellBorders
{
    /// <summary>Top border.</summary>
    public PdfCellBorder? Top { get; init; }

    /// <summary>Left border.</summary>
    public PdfCellBorder? Left { get; init; }

    /// <summary>Bottom border.</summary>
    public PdfCellBorder? Bottom { get; init; }

    /// <summary>Right border.</summary>
    public PdfCellBorder? Right { get; init; }
}

/// <summary>A solid border edge.</summary>
/// <param name="Width">Line width in points.</param>
/// <param name="Color">Color as 0xRRGGBB.</param>
public sealed record PdfCellBorder(double Width, uint Color = 0);

/// <summary>A printable signature block with an optional unsigned AcroForm signature field.</summary>
public sealed class PdfSignatureBlock : PdfBlock
{
    /// <summary>Optional signer text above the signature area.</summary>
    public PdfParagraph? Caption { get; init; }

    /// <summary>Optional image fitted above the signature line.</summary>
    public PdfImage? Image { get; init; }

    /// <summary>Optional unique field name for signing in a PDF viewer.</summary>
    public string? FieldName { get; init; }

    /// <summary>Width of the line and signing area in points.</summary>
    public double Width { get; init; } = 180;

    /// <summary>Height reserved above the line in points.</summary>
    public double Height { get; init; } = 42;
}
