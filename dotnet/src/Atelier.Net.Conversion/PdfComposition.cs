using System.Text.Json.Serialization;

namespace Atelier.Conversion;

/// <summary>The compatibility type for callers of the original composition API.</summary>
public sealed class PdfComposition : AtelierDocument;

/// <summary>A section with independent page geometry and repeating content.</summary>
public sealed class PdfSection
{
    /// <summary>Page width in points.</summary>
    public double Width { get; init; } = 612;

    /// <summary>Page height in points.</summary>
    public double Height { get; init; } = 792;

    /// <summary>Sets a page margin override in points. The getter returns 72 points per edge when no override is set.</summary>
    /// <remarks>Use <see cref="MarginOverride"/> to determine whether this section inherits.</remarks>
    // Keep the ignored compatibility property distinct from the serialized margin override.
    [JsonIgnore]
    [JsonPropertyName("legacyMargins")]
    public PdfThickness Margins
    {
        get => MarginOverride ?? new PdfThickness(72);
        init => MarginOverride = value;
    }

    /// <summary>The explicitly authored margins. Null inherits the document margins.</summary>
    [JsonPropertyName("margins")]
    public PdfThickness? MarginOverride { get; init; }

    /// <summary>Paragraph repeated above the body of each page.</summary>
    public PdfParagraph? Header { get; init; }

    /// <summary>Paragraph repeated below the body of each page.</summary>
    public PdfParagraph? Footer { get; init; }

    /// <summary>
    /// Header block lists for the default, first and even pages. A header taller than the top margin
    /// pushes the body down on that page only. Do not combine <see cref="PdfHeaderFooter.Default"/> with <see cref="Header"/>.
    /// </summary>
    public PdfHeaderFooter? Headers { get; init; }

    /// <summary>Footer block lists for the default, first and even pages. Do not combine with <see cref="Footer"/>.</summary>
    public PdfHeaderFooter? Footers { get; init; }

    /// <summary>Distance from the page top to the header in points. Omit for half the top margin.</summary>
    public double? HeaderDistance { get; init; }

    /// <summary>Distance from the page bottom to the footer in points. Omit for half the bottom margin.</summary>
    public double? FooterDistance { get; init; }

    /// <summary>Content placed at fixed spots on the page, drawn behind the body, such as a designer header canvas.</summary>
    public PdfFrame[] Frames { get; init; } = [];

    /// <summary>Blocks in reading order.</summary>
    public PdfBlock[] Blocks { get; init; } = [];

    /// <summary>Optional replacement for the document watermark on this section's pages.</summary>
    public PdfWatermark? Watermark { get; init; }

    /// <summary>Suppress the watermark on all pages of this section.</summary>
    public bool SuppressWatermark { get; init; }
}

/// <summary>
/// Blocks, a fill and a border at a fixed place on the page.
/// Paragraphs inside may hold page fields. Content taller than the frame is an error, not clipped.
/// </summary>
public sealed class PdfFrame
{
    /// <summary>Which pages of the section show the frame.</summary>
    public PdfFramePages Pages { get; init; }

    /// <summary>The coordinate system used by the four frame dimensions.</summary>
    public PdfFrameCoordinates Coordinates { get; init; }

    /// <summary>Left edge from the chosen coordinate system's origin.</summary>
    public double X { get; init; }

    /// <summary>Top edge from the chosen coordinate system's origin.</summary>
    public double Y { get; init; }

    /// <summary>Width in the chosen coordinate system.</summary>
    public double Width { get; init; }

    /// <summary>Height in the chosen coordinate system.</summary>
    public double Height { get; init; }

    /// <summary>Content laid out from the frame's top left at its width.</summary>
    public PdfBlock[] Blocks { get; init; } = [];

    /// <summary>Background colour as 0xRRGGBB.</summary>
    public uint? Fill { get; init; }

    /// <summary>Box drawn inside the frame's edges.</summary>
    public PdfCellBorder? Border { get; init; }
}

/// <summary>Coordinates for a positioned frame, measured from the top left.</summary>
public enum PdfFrameCoordinates
{
    /// <summary>PDF points measured from the page origin.</summary>
    PagePoints,
    /// <summary>Fractions of the full page, in the range zero to one.</summary>
    PageFraction,
    /// <summary>Fractions of the rectangle inside the section's effective margins.</summary>
    ContentFraction,
}

/// <summary>Pages of a section that show a frame.</summary>
public enum PdfFramePages
{
    /// <summary>Every page.</summary>
    All,
    /// <summary>The section's first page only.</summary>
    FirstPage,
    /// <summary>Every page after the first.</summary>
    LaterPages,
}

/// <summary>Header or footer content that can differ on the first and even pages.</summary>
public sealed class PdfHeaderFooter
{
    /// <summary>Blocks used on every page that has no more specific variant.</summary>
    public PdfBlock[]? Default { get; init; }

    /// <summary>Blocks used on the first page of the section. Supply an empty array for a blank first page.</summary>
    public PdfBlock[]? FirstPage { get; init; }

    /// <summary>Blocks used on even-numbered pages. Setting this switches the document to odd/even headers.</summary>
    public PdfBlock[]? EvenPages { get; init; }
}

/// <summary>Four edge distances in points.</summary>
/// <param name="Top">Top distance.</param>
/// <param name="Left">Left distance.</param>
/// <param name="Bottom">Bottom distance.</param>
/// <param name="Right">Right distance.</param>
[method: JsonConstructor]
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
[JsonDerivedType(typeof(PdfCheckbox), "checkbox")]
[JsonDerivedType(typeof(PdfCanvas), "canvas")]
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

    /// <summary>A name that <see cref="PdfTextRun.PageReference"/> runs can point at, such as a heading's bookmark.</summary>
    public string? Anchor { get; init; }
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

    /// <summary>Draw a line through the text.</summary>
    public bool Strikethrough { get; init; }

    /// <summary>Extra space added after each character in points. Negative values condense.</summary>
    public double CharacterSpacing { get; init; }

    /// <summary>A field resolved at layout time. When set, <see cref="Text"/> is ignored.</summary>
    public PdfField? Field { get; init; }

    /// <summary>A run showing the current page number.</summary>
    public static PdfTextRun PageNumber() => new("") { Field = PdfField.Page };

    /// <summary>A run showing the total number of pages.</summary>
    public static PdfTextRun PageCount() => new("") { Field = PdfField.PageCount };

    /// <summary>The anchor a <see cref="PdfField.PageReference"/> field points at.</summary>
    public string? Reference { get; init; }

    /// <summary>A run showing the page number of the paragraph with this <see cref="PdfParagraph.Anchor"/>.</summary>
    public static PdfTextRun PageReference(string anchor) => new("") { Field = PdfField.PageReference, Reference = anchor };
}

/// <summary>Fields that are resolved when pages are laid out.</summary>
public enum PdfField
{
    /// <summary>The current page number.</summary>
    Page,
    /// <summary>The total page count.</summary>
    PageCount,
    /// <summary>The page of the paragraph named by <see cref="PdfTextRun.Reference"/>. An unknown name is an error.</summary>
    PageReference,
}

/// <summary>How <see cref="PdfParagraphFormat.LineSpacing"/> is read.</summary>
public enum PdfLineSpacingRule
{
    /// <summary>A multiple of single spacing.</summary>
    Multiple,
    /// <summary>Exactly this many points per line.</summary>
    Exactly,
    /// <summary>At least this many points per line.</summary>
    AtLeast,
}

/// <summary>Tab stop alignment.</summary>
public enum PdfTabAlignment
{
    /// <summary>Text starts at the stop.</summary>
    Left,
    /// <summary>Text is centred on the stop.</summary>
    Center,
    /// <summary>Text ends at the stop.</summary>
    Right,
    /// <summary>The decimal point sits on the stop.</summary>
    Decimal,
}

/// <summary>Characters that fill the space before a tab stop.</summary>
public enum PdfTabLeader
{
    /// <summary>Blank space.</summary>
    None,
    /// <summary>Dots.</summary>
    Dots,
    /// <summary>Dashes.</summary>
    Dashes,
    /// <summary>A solid underline.</summary>
    Underline,
}

/// <summary>A tab stop. Use a tab character in a run's text to move to the next stop.</summary>
/// <param name="Position">Distance from the paragraph's left edge in points.</param>
/// <param name="Alignment">How text aligns on the stop.</param>
/// <param name="Leader">Fill before the stop.</param>
public sealed record PdfTabStop(double Position, PdfTabAlignment Alignment = PdfTabAlignment.Left,
    PdfTabLeader Leader = PdfTabLeader.None);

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

    /// <summary>Multiplier of natural line height, or points when <see cref="LineSpacingRule"/> is not Multiple.</summary>
    public double LineSpacing { get; init; } = 1;

    /// <summary>How <see cref="LineSpacing"/> is read.</summary>
    public PdfLineSpacingRule LineSpacingRule { get; init; }

    /// <summary>Keep this paragraph on the same page as the next block.</summary>
    public bool KeepWithNext { get; init; }

    /// <summary>Do not split the paragraph's lines across pages.</summary>
    public bool KeepLinesTogether { get; init; }

    /// <summary>Start the paragraph on a new page.</summary>
    public bool PageBreakBefore { get; init; }

    /// <summary>Custom tab stops. Without them, tabs advance to default stops.</summary>
    public PdfTabStop[] TabStops { get; init; } = [];

    /// <summary>Rule drawn above the paragraph.</summary>
    public PdfCellBorder? TopBorder { get; init; }

    /// <summary>Rule drawn below the paragraph, such as a header rule.</summary>
    public PdfCellBorder? BottomBorder { get; init; }

    /// <summary>Gap between the text and its top or bottom rule in points.</summary>
    public double BorderSpacing { get; init; }

    /// <summary>Paragraph background colour as 0xRRGGBB.</summary>
    public uint? Shading { get; init; }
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

    /// <summary>Absolute column widths in points, in place of <see cref="ColumnWeights"/>. With the indent they must fit the available width.</summary>
    public double[]? ColumnWidths { get; init; }

    /// <summary>Offset of the table's left edge from the margin in points. Negative values pull the table left.</summary>
    public double Indent { get; init; }

    /// <summary>Default alignment per column. A spanning cell uses its starting column.</summary>
    public PdfAlignment[]? ColumnAlignments { get; init; }

    /// <summary>Rows in order, including the header rows.</summary>
    public required PdfTableRow[] Rows { get; init; }

    /// <summary>Number of leading rows to repeat on continuation pages.</summary>
    public int HeaderRows { get; init; }
}

/// <summary>Cells covering one table row.</summary>
/// <param name="Cells">Cells in left-to-right order.</param>
public sealed record PdfTableRow(PdfTableCell[] Cells)
{
    /// <summary>Row height in points, read according to <see cref="HeightRule"/>.</summary>
    public double Height { get; init; }

    /// <summary>How <see cref="Height"/> applies.</summary>
    public PdfRowHeightRule HeightRule { get; init; }

    /// <summary>Do not split this row across pages.</summary>
    public bool KeepTogether { get; init; }

    /// <summary>Keep this row on the same page as this many following rows, like MigraDoc's <c>KeepWith</c>.</summary>
    public int KeepWithNext { get; init; }
}

/// <summary>How a table row's height is set.</summary>
public enum PdfRowHeightRule
{
    /// <summary>Fit the content.</summary>
    Auto,
    /// <summary>Fit the content, but no shorter than the height.</summary>
    AtLeast,
    /// <summary>Exactly the height, clipping the content.</summary>
    Exactly,
}

/// <summary>Vertical placement of content within a cell.</summary>
public enum PdfVerticalAlignment
{
    /// <summary>Top of the cell.</summary>
    Top,
    /// <summary>Middle of the cell.</summary>
    Middle,
    /// <summary>Bottom of the cell.</summary>
    Bottom,
}

/// <summary>A table cell containing paragraphs, lists, images, checkboxes, or a nested table with no further tables.</summary>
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

    /// <summary>Vertical placement of the cell content.</summary>
    public PdfVerticalAlignment VerticalAlignment { get; init; }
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

    /// <summary>Line from the top left to the bottom right corner, such as a cross-out.</summary>
    public PdfCellBorder? DiagonalDown { get; init; }

    /// <summary>Line from the bottom left to the top right corner.</summary>
    public PdfCellBorder? DiagonalUp { get; init; }
}

/// <summary>How a border line is drawn.</summary>
public enum PdfBorderStyle
{
    /// <summary>A continuous line.</summary>
    Solid,
    /// <summary>Dashes three times the line width long.</summary>
    Dashed,
    /// <summary>Square dots one line width long.</summary>
    Dotted,
}

/// <summary>A border edge or rule.</summary>
/// <param name="Width">Line width in points.</param>
/// <param name="Color">Color as 0xRRGGBB.</param>
/// <param name="Style">Solid, dashed or dotted. Diagonals are always solid.</param>
public sealed record PdfCellBorder(double Width, uint Color = 0, PdfBorderStyle Style = PdfBorderStyle.Solid);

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


/// <summary>A square, printable PDF form checkbox with an optional flowing label.</summary>
public sealed class PdfCheckbox : PdfBlock
{
    /// <summary>Unique AcroForm name. Use a nonempty name without periods or extra whitespace.</summary>
    public required string FieldName { get; init; }

    /// <summary>Optional text displayed to the right of the checkbox.</summary>
    public string Label { get; init; } = "";

    /// <summary>Accessible description. Defaults to the visible label when supplied.</summary>
    public string? Tooltip { get; init; }

    /// <summary>Width and height of the square, in points. The box keeps this size as the row grows.</summary>
    public double Size { get; init; } = 10;

    /// <summary>Distance from the checkbox to its label, in points.</summary>
    public double Gap { get; init; } = 5;

    /// <summary>Whether the PDF opens with the checkbox selected.</summary>
    public bool Checked { get; init; }
}
