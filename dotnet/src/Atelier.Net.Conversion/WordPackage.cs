using System.Buffers.Binary;
using System.Globalization;
using System.IO.Compression;
using System.Xml.Linq;
using Atelier;
using Atelier.Rendering;

namespace Atelier.Conversion;

internal sealed class WordPackage(AtelierDocument composition)
{
    private static readonly XNamespace W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    private static readonly XNamespace R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    private static readonly XNamespace Rel = "http://schemas.openxmlformats.org/package/2006/relationships";
    private static readonly XNamespace Ct = "http://schemas.openxmlformats.org/package/2006/content-types";
    private static readonly XNamespace Wp = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
    private static readonly XNamespace A = "http://schemas.openxmlformats.org/drawingml/2006/main";
    private static readonly XNamespace Pic = "http://schemas.openxmlformats.org/drawingml/2006/picture";
    private static readonly XNamespace V = "urn:schemas-microsoft-com:vml";
    private const string WordType = "application/vnd.openxmlformats-officedocument.wordprocessingml.";
    private static readonly XNamespace Cp = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
    private static readonly XNamespace Dc = "http://purl.org/dc/elements/1.1/";
    private static readonly XNamespace W14 = "http://schemas.microsoft.com/office/word/2010/wordml";
    private static readonly XNamespace Mc = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    private static readonly XNamespace CustomProperties = "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties";
    private static readonly XNamespace PropertyTypes = "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes";
    private readonly XElement contentTypes = new(Ct + "Types",
        new XElement(Ct + "Default", new XAttribute("Extension", "rels"), new XAttribute("ContentType", "application/vnd.openxmlformats-package.relationships+xml")),
        new XElement(Ct + "Default", new XAttribute("Extension", "xml"), new XAttribute("ContentType", "application/xml")),
        new XElement(Ct + "Default", new XAttribute("Extension", "png"), new XAttribute("ContentType", "image/png")),
        new XElement(Ct + "Default", new XAttribute("Extension", "jpg"), new XAttribute("ContentType", "image/jpeg")));
    private readonly XElement numbering = new(W + "numbering", new XAttribute(XNamespace.Xmlns + "w", W));
    private readonly List<XElement> numberInstances = [];
    private readonly HashSet<string> warnings = [];
    private ZipArchive archive = null!;
    private int mediaId;
    private int drawingId;
    private int controlId;

    private static XElement Element(string name, params object?[] children) => new(W + name, children);
    private static XElement Value(string name, object value) => Element(name, Attribute("val", value));
    private static XAttribute Attribute(string name, object value) => new(W + name, value);
    private static int Twips(double points) => Units(points, 20);
    private static int Emu(double points) => Units(points, 12700);
    private static int Units(double value, double scale) => checked((int)Math.Round(value * scale));
    private static string Hex(uint color) => color <= 0xffffff ? color.ToString("X6", CultureInfo.InvariantCulture)
        : throw new ArgumentException("Word colors must be 24-bit RGB.");

    public WordExportResult Build()
    {
        if (composition.Sections.Length == 0)
            throw new ArgumentException("Supply at least one section.");
        using var bytes = new MemoryStream();
        using (archive = new ZipArchive(bytes, ZipArchiveMode.Create, leaveOpen: true))
        {
            var document = new Part("document.xml");
            var body = Element("body");
            for (int index = 0; index < composition.Sections.Length; index++)
            {
                PdfSection section = composition.Sections[index];
                var margins = section.MarginOverride ?? composition.Margins;
                double width = section.Width - margins.Left - margins.Right;
                ValidatePage(section, margins, width);
                foreach (PdfBlock block in section.Blocks)
                    body.Add(Blocks(document, block, width));
                var sectionProperties = Section(document, section, margins, width, index);
                if (index + 1 == composition.Sections.Length)
                    body.Add(sectionProperties);
                else
                    body.Add(Element("p", Element("pPr", sectionProperties)));
            }
            if (numberInstances.Count > 0)
            {
                numbering.Add(numberInstances);
                document.Link("numbering", "numbering.xml");
                SavePart("numbering.xml", numbering, "numbering");
            }
            SavePart("document.xml", Root("document", body), "document.main");
            SaveRelationships(document);
            var properties = new XElement(Rel + "Relationships",
                Relationship("rId1", R + "officeDocument", "word/document.xml"));
            WriteProperties(properties);
            WriteXml("_rels/.rels", properties);
            WriteXml("[Content_Types].xml", contentTypes);
        }
        return new WordExportResult(bytes.ToArray(), warnings.ToArray());
    }

    private void WriteProperties(XElement relationships)
    {
        var metadata = composition.Metadata;
        WriteXml("docProps/core.xml", new XElement(Cp + "coreProperties",
            new XElement(Dc + "title", metadata?.Title ?? composition.Title),
            Property(Dc + "creator", metadata?.Author),
            Property(Dc + "subject", metadata?.Subject),
            Property(Cp + "keywords", metadata?.Keywords),
            Property(Cp + "revision", metadata?.Revision)));
        Register("docProps/core.xml", "application/vnd.openxmlformats-package.core-properties+xml");
        relationships.Add(Relationship("rId2",
            (XNamespace)"http://schemas.openxmlformats.org/package/2006/relationships/metadata" + "core-properties",
            "docProps/core.xml"));

        if (metadata is null)
            return;
        var custom = new Dictionary<string, string>(metadata.Custom, StringComparer.OrdinalIgnoreCase);
        Add("FileName", metadata.FileName);
        Add("DocumentNumber", metadata.DocumentNumber);
        Add("SubjectReference", metadata.SubjectReference);
        Add("Creator", metadata.Creator);
        if (custom.Count == 0)
            return;
        WriteXml("docProps/custom.xml", new XElement(CustomProperties + "Properties",
            custom.Select((entry, index) => new XElement(CustomProperties + "property",
                new XAttribute("fmtid", "{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"),
                new XAttribute("pid", index + 2),
                new XAttribute("name", entry.Key),
                new XElement(PropertyTypes + "lpwstr", entry.Value)))));
        Register("docProps/custom.xml", "application/vnd.openxmlformats-officedocument.custom-properties+xml");
        relationships.Add(Relationship("rId3", R + "custom-properties", "docProps/custom.xml"));

        void Add(string name, string? value)
        {
            if (value is not null)
                custom.Add(name, value);
        }

        static XElement? Property(XName name, string? value) => value is null ? null : new XElement(name, value);
    }

    private static void ValidatePage(PdfSection section, PdfThickness margins, double width)
    {
        if (new[] { margins.Top, margins.Left, margins.Bottom, margins.Right }.Any(n => !double.IsFinite(n) || n < 0)
            || !double.IsFinite(width) || width <= 0 || !double.IsFinite(section.Height)
            || section.Height <= margins.Top + margins.Bottom || section.Width > 1584 || section.Height > 1584)
            throw new ArgumentException("Invalid Word page size or margins.");
    }

    private XElement Section(Part document, PdfSection section, PdfThickness margins, double width, int index)
    {
        var watermark = section.SuppressWatermark ? null : section.Watermark ?? composition.Watermark;
        var references = new List<XElement>();
        if (section.Frames.Length != 0)
            warnings.Add("Positioned frames are omitted from Word export.");
        foreach (var (type, paragraph, banners, mark) in new[]
        {
            ("header", section.Header, section.Headers, watermark),
            ("footer", section.Footer, section.Footers, null),
        })
        {
            if (banners?.FirstPage is not null || banners?.EvenPages is not null)
                warnings.Add("First-page and even-page header and footer variants are omitted from Word export.");
            if (paragraph is not null && banners?.Default is not null)
                throw new ArgumentException($"Supply the default {type} as a paragraph or as blocks.");

            // An explicit empty part prevents Word inheriting the preceding section's content.
            var part = new Part($"{type}{index + 1}.xml");
            PdfBlock[] blocks = paragraph is null ? banners?.Default ?? [] : [paragraph];
            var content = blocks.SelectMany(block => Blocks(part, block, width)).ToList();
            if (content.Count == 0 || (mark is not null && content[0].Name != W + "p"))
                content.Insert(0, Element("p"));
            if (mark is not null)
                content[0].Add(Watermark(part, mark, section.Width, section.Height, index));
            SavePart(part.Name, Root(type == "header" ? "hdr" : "ftr", content), type);
            SaveRelationships(part);
            references.Add(Element(type + "Reference", Attribute("type", "default"), new XAttribute(R + "id", document.Link(type, part.Name))));
        }
        return Element("sectPr", references, Value("type", "nextPage"),
            Element("pgSz", Attribute("w", Twips(section.Width)), Attribute("h", Twips(section.Height)),
                section.Width > section.Height ? Attribute("orient", "landscape") : null),
            Element("pgMar", Attribute("top", Twips(margins.Top)), Attribute("left", Twips(margins.Left)),
                Attribute("bottom", Twips(margins.Bottom)), Attribute("right", Twips(margins.Right)),
                Attribute("header", Twips(section.HeaderDistance ?? margins.Top / 2)),
                Attribute("footer", Twips(section.FooterDistance ?? margins.Bottom / 2)), Attribute("gutter", 0)));
    }

    private IEnumerable<XElement> Blocks(Part part, PdfBlock block, double width, PdfAlignment? inherited = null, int depth = 0) => block switch
    {
        PdfParagraph p => [Paragraph(part, p, inherited)],
        PdfList list => List(part, list, inherited),
        PdfImage image => [ImageParagraph(part, image, width, inherited)],
        PdfTable table when depth < 2 => [Table(part, table, width, depth)],
        PdfSignatureBlock signature when depth == 0 => Signature(part, signature, width),
        PdfCanvas canvas => [CanvasParagraph(part, canvas, width, inherited)],
        PdfCheckbox checkbox => [CheckboxParagraph(part, checkbox, inherited)],
        _ => throw new ArgumentException("Unsupported Word block."),
    };

    private XElement CheckboxParagraph(Part part, PdfCheckbox checkbox, PdfAlignment? inherited)
    {
        const string symbolFont = "Segoe UI Symbol";
        var mark = Run(part, new PdfTextRun(checkbox.Checked ? "☑" : "☐")
        {
            Font = symbolFont,
            FontSize = checkbox.Size,
        });
        var paragraph = Paragraph(part, new PdfParagraph { Runs = [] }, inherited);
        paragraph.Add(Element("sdt",
            Element("sdtPr",
                Value("id", ++controlId),
                Value("tag", checkbox.FieldName),
                Value("alias", checkbox.Tooltip ?? (string.IsNullOrEmpty(checkbox.Label) ? checkbox.FieldName : checkbox.Label)),
                new XElement(W14 + "checkbox",
                    new XElement(W14 + "checked", new XAttribute(W14 + "val", checkbox.Checked ? "1" : "0")),
                    new XElement(W14 + "checkedState", new XAttribute(W14 + "val", "2611"), new XAttribute(W14 + "font", symbolFont)),
                    new XElement(W14 + "uncheckedState", new XAttribute(W14 + "val", "2610"), new XAttribute(W14 + "font", symbolFont)))),
            Element("sdtContent", mark)));
        if (checkbox.Label.Length > 0)
        {
            if (checkbox.Gap > 0)
                paragraph.Add(Element("r", Element("rPr", Value("spacing", Twips(checkbox.Gap))),
                    Element("t", new XAttribute(XNamespace.Xml + "space", "preserve"), " ")));
            paragraph.Add(Run(part, new PdfTextRun(checkbox.Label)));
        }
        return paragraph;
    }

    private XElement Paragraph(Part part, PdfParagraph paragraph, PdfAlignment? inherited = null, (int Id, double Left, double First, double Tab)? numbering = null, bool keepNext = false)
    {
        var f = paragraph.Format;
        var (line, lineRule) = f.LineSpacingRule switch
        {
            PdfLineSpacingRule.Multiple => (Units(f.LineSpacing, 240), "auto"),
            PdfLineSpacingRule.Exactly => (Twips(f.LineSpacing), "exact"),
            PdfLineSpacingRule.AtLeast => (Twips(f.LineSpacing), "atLeast"),
            _ => throw new ArgumentException("Unsupported line spacing rule."),
        };
        var align = f.Alignment ?? inherited;
        double left = numbering?.Left ?? f.LeftIndent;
        double first = numbering?.First ?? f.FirstLineIndent;
        return Element("p",
            Element("pPr", keepNext || f.KeepWithNext ? Element("keepNext") : null,
                f.KeepLinesTogether ? Element("keepLines") : null, f.PageBreakBefore ? Element("pageBreakBefore") : null,
                numbering is { } n ? Element("numPr", Value("ilvl", 0), Value("numId", n.Id)) : null,
                numbering is { } tab ? Element("tabs", Element("tab", Attribute("val", "num"), Attribute("pos", Twips(tab.Tab)))) : null,
                Element("spacing", Attribute("before", Twips(f.SpaceBefore)), Attribute("after", Twips(f.SpaceAfter)),
                    Attribute("line", line), Attribute("lineRule", lineRule)),
                Element("ind", Attribute("left", Twips(left)), Attribute("right", Twips(f.RightIndent)),
                    Attribute(first < 0 ? "hanging" : "firstLine", Twips(Math.Abs(first)))),
                align is { } selected ? Value("jc", Align(selected)) : null),
            paragraph.Runs.Select(run => Run(part, run)));
    }

    private XElement Run(Part part, PdfTextRun run)
    {
        var field = run.Field switch
        {
            PdfField.Page => "PAGE",
            PdfField.PageCount => "NUMPAGES",
            _ => null,
        };
        if (run.Field == PdfField.PageReference)
            warnings.Add("Page references to named anchors are omitted from Word export.");

        string font = run.Font ?? composition.Font;
        int size = Units(run.FontSize ?? composition.FontSize, 2);
        var text = run.Text.Replace("\r\n", "\n").Replace('\r', '\n');
        Uri? uri = null;
        if (run.Hyperlink is { } destination &&
            (!Uri.TryCreate(destination, UriKind.Absolute, out uri)
                || uri.Scheme is not ("https" or "http" or "ftp" or "mailto" or "tel")
                || destination.Any(c => char.IsWhiteSpace(c) || char.IsControl(c))))
            throw new ArgumentException("Invalid or unsupported hyperlink.");
        uint? foreground = run.Color ?? (uri is null ? null : 0x005895u);
        var element = Element("r", Element("rPr", Element("rFonts", Attribute("ascii", font), Attribute("hAnsi", font), Attribute("eastAsia", font), Attribute("cs", font)),
            run.Bold ? Element("b") : null, run.Italic ? Element("i") : null,
            run.Strikethrough ? Element("strike") : null,
            foreground is { } color ? Value("color", Hex(color)) : null,
            Value("sz", size), Value("szCs", size), run.Underline || uri is not null ? Value("u", "single") : null,
            run.Highlight is { } highlight ? Shading(highlight) : null),
            run.Field is null ? TextNodes(text) : null);
        if (run.Field is not null)
            return field is null ? element : Element("fldSimple", Attribute("instr", field), element);
        return uri is null ? element : Element("hyperlink",
            new XAttribute(R + "id", part.Link("hyperlink", uri.AbsoluteUri, external: true)), element);
    }

    private static IEnumerable<XElement> TextNodes(string text)
    {
        int start = 0;
        for (int end = 0; end <= text.Length; end++)
        {
            if (end < text.Length && text[end] is not ('\n' or '\t'))
                continue;
            if (end > start)
                yield return Element("t", new XAttribute(XNamespace.Xml + "space", "preserve"), text[start..end]);
            if (end < text.Length)
                yield return Element(text[end] == '\n' ? "br" : "tab");
            start = end + 1;
        }
    }

    private IEnumerable<XElement> List(Part part, PdfList list, PdfAlignment? inherited)
    {
        // Independent Word numbering instances preserve the full nesting depth
        // and reset a child counter whenever its parent advances.
        var ids = new int[32];
        int previous = -1;
        foreach (var item in list.Items)
        {
            int level = item.Level;
            if (level < 0 || level >= ids.Length || level > previous + 1)
                throw new ArgumentException("List levels must begin at zero and deepen one level at a time.");
            Array.Clear(ids, level + 1, ids.Length - level - 1);
            var style = level < list.Levels.Length ? list.Levels[level] : new PdfListLevel();
            if (ids[level] == 0)
                ids[level] = Numbering(style);
            double offset = level * list.LevelIndent + item.Paragraph.Format.LeftIndent;
            double first = item.Paragraph.Format.FirstLineIndent;
            double body = offset + 28 + Math.Max(0, -first);
            yield return Paragraph(part, item.Paragraph, inherited, (ids[level], body, offset - body, body + first));
            previous = level;
        }
    }

    private int Numbering(PdfListLevel level)
    {
        int id = numberInstances.Count + 1;
        string format = level.Marker switch
        {
            PdfListMarker.Bullet => "bullet",
            PdfListMarker.Decimal => "decimal",
            PdfListMarker.UpperRoman => "upperRoman",
            PdfListMarker.LowerRoman => "lowerRoman",
            PdfListMarker.UpperLetter => "upperLetter",
            PdfListMarker.LowerLetter => "lowerLetter",
            _ => throw new ArgumentException("Invalid list marker."),
        };
        numbering.Add(Element("abstractNum", Attribute("abstractNumId", id), Value("multiLevelType", "singleLevel"),
            Element("lvl", Attribute("ilvl", 0), Value("start", level.Start), Value("numFmt", format),
                Value("suff", "tab"), Value("lvlText", level.Marker == PdfListMarker.Bullet ? level.Bullet : "%1."),
                Value("lvlJc", "left"))));
        numberInstances.Add(Element("num", Attribute("numId", id), Value("abstractNumId", id)));
        return id;
    }

    private XElement Table(Part part, PdfTable table, double width, int depth)
    {
        if (table.ColumnCount < 1 || table.Rows.Length == 0 || table.HeaderRows < 0 || table.HeaderRows > table.Rows.Length
            || table.ColumnAlignments is { } alignments && alignments.Length != table.ColumnCount)
            throw new ArgumentException("Invalid Word table dimensions or column alignments.");
        if (!double.IsFinite(table.Indent) || table.Indent < -width || table.Indent > width / 2)
            throw new ArgumentException("Invalid Word table indent.");
        double[] columns;
        if (table.ColumnWidths is { } authoredWidths)
        {
            if (table.ColumnWeights is not null || authoredWidths.Length != table.ColumnCount
                || authoredWidths.Any(w => !double.IsFinite(w) || w < 4 || w > 1584)
                || authoredWidths.Sum() + table.Indent > width + 0.01)
                throw new ArgumentException("Use one explicit width of at least 4 points per column, fitting the page, and no weights.");
            columns = authoredWidths;
        }
        else
        {
            var weights = table.ColumnWeights ?? Enumerable.Repeat(1.0, table.ColumnCount).ToArray();
            if (weights.Length != table.ColumnCount || weights.Any(w => w <= 0 || !double.IsFinite(w)))
                throw new ArgumentException("Use one positive, finite weight per column.");
            double max = weights.Max();
            double sum = weights.Sum(w => w / max);
            double available = width - Math.Max(0, table.Indent);
            columns = weights.Select(w => available * (w / max) / sum).ToArray();
        }
        var result = Element("tbl",
            Element("tblPr", Element("tblW", Attribute("w", Twips(columns.Sum())), Attribute("type", "dxa")),
                table.Indent == 0 ? null : Element("tblInd", Attribute("w", Twips(table.Indent)), Attribute("type", "dxa")),
                Element("tblLayout", Attribute("type", "fixed")), CellMargins("tblCellMar", new PdfThickness(0))),
            Element("tblGrid", columns.Select(w => Element("gridCol", Attribute("w", Twips(w))))));
        var active = new (PdfTableCell Cell, int End)?[columns.Length];
        for (int i = 0; i < table.Rows.Length; i++)
        {
            var sourceRow = table.Rows[i];
            if (!double.IsFinite(sourceRow.Height) || sourceRow.Height is < 0 or > 1584)
                throw new ArgumentException("Invalid Word table row height.");
            string? heightRule = sourceRow.HeightRule switch
            {
                PdfRowHeightRule.Auto => null,
                PdfRowHeightRule.AtLeast => "atLeast",
                PdfRowHeightRule.Exactly => "exact",
                _ => throw new ArgumentException("Invalid Word table row height rule."),
            };
            bool header = i < table.HeaderRows;
            bool keepTogether = header || sourceRow.KeepTogether || sourceRow.HeightRule == PdfRowHeightRule.Exactly;
            var height = heightRule is not null && sourceRow.Height > 0
                ? Element("trHeight", Attribute("val", Twips(sourceRow.Height)), Attribute("hRule", heightRule))
                : null;
            var row = Element("tr", header || keepTogether || height is not null
                ? Element("trPr", keepTogether ? Element("cantSplit") : null, height,
                    header ? Element("tblHeader") : null)
                : null);
            int start = 0;
            int next = 0;
            while (start < columns.Length)
            {
                bool continuation = active[start] is { } span && i < span.End;
                PdfTableCell cell;
                if (continuation)
                    cell = active[start]!.Value.Cell;
                else
                {
                    active[start] = null;
                    if (next >= table.Rows[i].Cells.Length)
                        throw new ArgumentException("Word table rows must fill their columns.");
                    cell = table.Rows[i].Cells[next++];
                    if (cell.ColumnSpan < 1 || cell.ColumnSpan > columns.Length - start
                        || active.AsSpan(start, cell.ColumnSpan).ToArray().Any(merge => merge is { } other && i < other.End))
                        throw new ArgumentException("Invalid or overlapping Word table column span.");
                    if (cell.RowSpan < 1 || cell.RowSpan > table.Rows.Length - i
                        || i < table.HeaderRows && cell.RowSpan > table.HeaderRows - i)
                        throw new ArgumentException("Invalid Word row span or span crossing the table header.");
                    if (cell.RowSpan > 1)
                        active[start] = (cell, i + cell.RowSpan);
                }
                double cellWidth = columns.AsSpan(start, cell.ColumnSpan).ToArray().Sum();
                double inner = cellWidth - cell.Padding.Left - cell.Padding.Right;
                if (inner <= 0)
                    throw new ArgumentException("Cell padding leaves no content width.");
                var align = cell.Alignment ?? table.ColumnAlignments?[start];
                var b = cell.Borders;
                bool last = cell.RowSpan == 1 || active[start]?.End == i + 1;
                var edges = new[] { continuation ? null : Edge("top", b.Top), Edge("left", b.Left),
                    last ? Edge("bottom", b.Bottom) : null, Edge("right", b.Right) };
                bool hasNestedTable = cell.Blocks.Any(block => block is PdfTable);
                var properties = Element("tcPr", Element("tcW", Attribute("w", Twips(cellWidth)), Attribute("type", "dxa")),
                    cell.ColumnSpan > 1 ? Value("gridSpan", cell.ColumnSpan) : null,
                    cell.RowSpan > 1 ? Value("vMerge", continuation ? "continue" : "restart") : null,
                    Element("tcBorders", edges),
                    cell.Shading is { } shading ? Shading(shading) : null,
                    CellMargins("tcMar", hasNestedTable ? cell.Padding : new PdfThickness(0)),
                    cell.VerticalAlignment switch
                    {
                        PdfVerticalAlignment.Top => null,
                        PdfVerticalAlignment.Middle => Value("vAlign", "center"),
                        PdfVerticalAlignment.Bottom => Value("vAlign", "bottom"),
                        _ => throw new ArgumentException("Invalid Word table cell vertical alignment."),
                    });
                var blocks = continuation ? [] : cell.Blocks.SelectMany(block => Blocks(part, block, inner, align, depth + 1)).ToList();
                if (blocks.Count == 0 || blocks[^1].Name != W + "p")
                    blocks.Add(Element("p", Element("pPr", Element("spacing", Attribute("after", 0),
                        Attribute("line", 20), Attribute("lineRule", "exact")))));
                if (!continuation && !hasNestedTable && cell.Blocks.Length > 0)
                    ApplyCellPadding(blocks, cell.Padding);
                row.Add(Element("tc", properties, blocks));
                start += cell.ColumnSpan;
            }
            if (next != table.Rows[i].Cells.Length)
                throw new ArgumentException("Word table row has extra cells.");
            result.Add(row);
        }
        return result;
    }

    // Some Word readers discard cell margins and spacing at cell boundaries.
    // Ordinary paragraph indents and fixed-height spacer lines survive import.
    private static void ApplyCellPadding(List<XElement> paragraphs, PdfThickness padding)
    {
        foreach (var paragraph in paragraphs)
        {
            var props = paragraph.Element(W + "pPr");
            if (props is null)
            {
                props = Element("pPr");
                paragraph.AddFirst(props);
            }
            var indent = props.Element(W + "ind");
            if (indent is null)
            {
                indent = Element("ind");
                if (props.Element(W + "jc") is { } alignment)
                    alignment.AddBeforeSelf(indent);
                else
                    props.Add(indent);
            }
            int left = Twips(padding.Left);
            Shift(indent, "left", left);
            Shift(indent, "right", Twips(padding.Right));
            foreach (var stop in props.Elements(W + "tabs").Elements(W + "tab"))
                Shift(stop, "pos", left);
        }
        if (Twips(padding.Top) > 0)
            paragraphs.Insert(0, CellSpacer(padding.Top));
        if (Twips(padding.Bottom) > 0)
            paragraphs.Add(CellSpacer(padding.Bottom));
    }

    private static XElement CellSpacer(double height) =>
        Element("p", Element("pPr",
            Element("spacing", Attribute("before", 0), Attribute("after", 0),
                Attribute("line", Twips(height)), Attribute("lineRule", "exact")),
            Element("rPr", Value("sz", 2), Value("szCs", 2))),
            Element("r", Element("rPr", Value("sz", 2), Value("szCs", 2)),
                Element("t", new XAttribute(XNamespace.Xml + "space", "preserve"), " ")));

    private static void Shift(XElement element, string attribute, int amount) =>
        element.SetAttributeValue(W + attribute, ((int?)element.Attribute(W + attribute) ?? 0) + amount);

    private static XElement CellMargins(string name, PdfThickness margins) =>
        Element(name, Margin("top", margins.Top), Margin("left", margins.Left),
            Margin("bottom", margins.Bottom), Margin("right", margins.Right));

    private IEnumerable<XElement> Signature(Part part, PdfSignatureBlock signature, double width)
    {
        if (signature.FieldName is not null)
            warnings.Add("PDF signature fields export to Word as printable signature areas.");
        if (signature.Caption is { } caption)
            yield return Paragraph(part, caption, keepNext: true);
        double lineWidth = Math.Min(signature.Width, width);
        var properties = Element("pPr",
            Element("pBdr", Edge("bottom", new PdfCellBorder(0.65))),
            Element("spacing", Attribute("before", 0), Attribute("after", 100), Attribute("line", Twips(signature.Height)), Attribute("lineRule", "atLeast")),
            Element("ind", Attribute("right", Twips(width - lineWidth))));
        yield return Element("p", properties, signature.Image is { } image
            ? Picture(part, image.Data, Math.Min(lineWidth, image.Width), Math.Min(signature.Height, image.Height))
            : Element("r", Element("t", new XAttribute(XNamespace.Xml + "space", "preserve"), " ")));
    }

    private XElement ImageParagraph(Part part, PdfImage image, double width, PdfAlignment? align) =>
        Element("p", align is { } selected ? Element("pPr", Value("jc", Align(selected))) : null,
            Picture(part, image.Data, Math.Min(width, image.Width), image.Height));

    private XElement CanvasParagraph(Part part, PdfCanvas canvas, double width, PdfAlignment? align)
    {
        if (!double.IsFinite(canvas.Width) || !double.IsFinite(canvas.Height) || canvas.Width <= 0
            || canvas.Height <= 0 || canvas.Width > width)
            throw new ArgumentException("Invalid or too-wide Word canvas.");
        var standalone = PdfConversion.Compose(new AtelierDocument
        {
            Title = composition.Title,
            Font = composition.Font,
            FontSize = composition.FontSize,
            StrictFonts = composition.StrictFonts,
            Margins = new PdfThickness(0),
            Sections =
            [
                new PdfSection
                {
                    Width = canvas.Width,
                    Height = canvas.Height + 72,
                    Margins = new PdfThickness(0),
                    Blocks = [canvas],
                },
            ],
        });
        using var doc = PdfDocument.Open(standalone.Bytes);
        var rendered = doc.GetPage(0).Render(new RenderOptions
        {
            Dpi = 144,
            Format = PdfPixelFormat.Rgba8,
        });
        byte[] png = EncodePng(rendered.Width, rendered.Height, rendered.Stride, rendered.Pixels);
        return Element("p", align is { } selected ? Element("pPr", Value("jc", Align(selected))) : null,
            Picture(part, png, canvas.Width, canvas.Height, knownWidth: rendered.Width, knownHeight: rendered.Height));
    }

    private XElement Picture(Part part, byte[] bytes, double width, double height, PdfWatermark? mark = null,
        double pageWidth = 0, double pageHeight = 0, int knownWidth = 0, int knownHeight = 0)
    {
        var (pixelsX, pixelsY, extension) = knownWidth > 0 && knownHeight > 0
            ? (knownWidth, knownHeight, "png")
            : ImageDimensions(bytes);
        double angle = (mark?.Rotation ?? 0) % 360 * Math.PI / 180;
        double boundingWidth = Math.Abs(Math.Cos(angle)) * pixelsX + Math.Abs(Math.Sin(angle)) * pixelsY;
        double boundingHeight = Math.Abs(Math.Sin(angle)) * pixelsX + Math.Abs(Math.Cos(angle)) * pixelsY;
        double scale = Math.Min(width / boundingWidth, height / boundingHeight);
        int w = Emu(pixelsX * scale), h = Emu(pixelsY * scale);
        if (w <= 0 || h <= 0)
            throw new ArgumentException("Invalid Word image dimensions.");
        string name = $"image{++mediaId}.{extension}";
        var entry = archive.CreateEntry("word/media/" + name);
        using (var target = entry.Open())
            target.Write(bytes);
        string id = part.Link("image", "media/" + name);
        int drawing = ++drawingId;
        var extent = Extent(Wp + "extent", w, h);
        var properties = new XElement(Wp + "docPr", new XAttribute("id", drawing), new XAttribute("name", name));
        var graphic = new XElement(A + "graphic", new XElement(A + "graphicData", new XAttribute("uri", Pic.NamespaceName),
            new XElement(Pic + "pic",
                new XElement(Pic + "nvPicPr", new XElement(Pic + "cNvPr", new XAttribute("id", drawing), new XAttribute("name", name)), new XElement(Pic + "cNvPicPr")),
                new XElement(Pic + "blipFill", new XElement(A + "blip", new XAttribute(R + "embed", id),
                    mark is null ? null : new XElement(A + "alphaModFix", new XAttribute("amt", Units(mark.Opacity, 100000)))),
                    new XElement(A + "stretch", new XElement(A + "fillRect"))),
                new XElement(Pic + "spPr", new XElement(A + "xfrm", mark is null ? null : new XAttribute("rot", Units(mark.Rotation % 360, 60000)),
                    new XElement(A + "off", new XAttribute("x", 0), new XAttribute("y", 0)), Extent(A + "ext", w, h)),
                    new XElement(A + "prstGeom", new XAttribute("prst", "rect"), new XElement(A + "avLst"))))));
        if (mark is null)
            return Element("r", Element("drawing", new XElement(Wp + "inline", extent, properties, graphic)));
        var bounds = mark.Bounds;
        return Element("r", Element("drawing", new XElement(Wp + "anchor",
            new XAttribute("simplePos", 0), new XAttribute("relativeHeight", 0),
            new XAttribute("behindDoc", mark.Foreground ? 0 : 1), new XAttribute("locked", 0),
            new XAttribute("layoutInCell", 0), new XAttribute("allowOverlap", 1),
            new XElement(Wp + "simplePos", new XAttribute("x", 0), new XAttribute("y", 0)),
            Position("H", Emu((bounds.X + bounds.Width / 2) * pageWidth) - w / 2),
            Position("V", Emu((bounds.Y + bounds.Height / 2) * pageHeight) - h / 2),
            extent, new XElement(Wp + "wrapNone"), properties, graphic)));
    }

    private XElement Watermark(Part part, PdfWatermark mark, double pageWidth, double pageHeight, int index)
    {
        var b = mark.Bounds;
        if (new[] { b.X, b.Y, b.Width, b.Height, mark.Opacity, mark.Rotation }.Any(v => !double.IsFinite(v))
            || b.X < 0 || b.Y < 0 || b.Width <= 0 || b.Height <= 0 || b.X + b.Width > 1 || b.Y + b.Height > 1
            || mark.Opacity < 0 || mark.Opacity > 1)
            throw new ArgumentException("Invalid Word watermark bounds or opacity.");
        if (mark.Image is { } bytes && mark.Text is null)
            return Picture(part, bytes, b.Width * pageWidth, b.Height * pageHeight, mark, pageWidth, pageHeight);
        if (mark.Image is not null || string.IsNullOrWhiteSpace(mark.Text) || mark.Text.Any(char.IsControl))
            throw new ArgumentException("Supply one image or single-line text for a Word watermark.");
        double radians = mark.Rotation % 360 * Math.PI / 180;
        double aspect = Math.Max(2, mark.Text.Length * 0.62);
        double height = Math.Min(b.Width * pageWidth / (Math.Abs(Math.Cos(radians)) * aspect + Math.Abs(Math.Sin(radians))),
            b.Height * pageHeight / (Math.Abs(Math.Sin(radians)) * aspect + Math.Abs(Math.Cos(radians))));
        double width = height * aspect;
        double x = (b.X + b.Width / 2) * pageWidth - width / 2;
        double y = (b.Y + b.Height / 2) * pageHeight - height / 2;
        string style = FormattableString.Invariant($"position:absolute;margin-left:{x:F2}pt;margin-top:{y:F2}pt;width:{width:F2}pt;height:{height:F2}pt;rotation:{mark.Rotation % 360:F2};mso-position-horizontal-relative:page;mso-position-vertical-relative:page;z-index:{(mark.Foreground ? 1 : -251654144)}");
        string font = new(mark.Font.Where(c => char.IsLetterOrDigit(c) || c is ' ' or '-').ToArray());
        return Element("r", Element("pict", new XElement(V + "shape",
            new XAttribute("id", $"AtelierWatermark{index}"), new XAttribute("style", style),
            new XAttribute("coordsize", "21600,21600"), new XAttribute("stroked", "f"),
            new XAttribute("fillcolor", "#" + Hex(mark.Color)),
            new XElement(V + "path", new XAttribute("v", "m0,10800 l21600,10800 e"), new XAttribute("textpathok", "t")),
            new XElement(V + "fill", new XAttribute("opacity", mark.Opacity.ToString(CultureInfo.InvariantCulture))),
            new XElement(V + "textpath", new XAttribute("on", "t"), new XAttribute("fitshape", "t"),
                new XAttribute("style", $"font-family:'{font}';font-size:1pt"), new XAttribute("string", mark.Text)))));
    }

    private static byte[] EncodePng(int width, int height, int stride, byte[] pixels)
    {
        using var stream = new MemoryStream();
        stream.Write(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 });
        Span<byte> header = stackalloc byte[13];
        header.Clear();
        BinaryPrimitives.WriteInt32BigEndian(header, width);
        BinaryPrimitives.WriteInt32BigEndian(header[4..], height);
        header[8] = 8;
        header[9] = 6;
        WritePngChunk(stream, "IHDR"u8, header);
        using var data = new MemoryStream();
        using (var zlib = new ZLibStream(data, CompressionLevel.Optimal, leaveOpen: true))
        {
            for (int y = 0; y < height; y++)
            {
                zlib.WriteByte(0);
                zlib.Write(pixels, y * stride, width * 4);
            }
        }
        WritePngChunk(stream, "IDAT"u8, data.GetBuffer().AsSpan(0, (int)data.Length));
        WritePngChunk(stream, "IEND"u8, []);
        return stream.ToArray();
    }

    private static void WritePngChunk(Stream stream, ReadOnlySpan<byte> type, ReadOnlySpan<byte> data)
    {
        Span<byte> number = stackalloc byte[4];
        BinaryPrimitives.WriteInt32BigEndian(number, data.Length);
        stream.Write(number);
        stream.Write(type);
        uint crc = UpdatePngCrc(UpdatePngCrc(uint.MaxValue, type), data);
        BinaryPrimitives.WriteUInt32BigEndian(number, ~crc);
        stream.Write(number);
    }

    private static uint UpdatePngCrc(uint crc, ReadOnlySpan<byte> data)
    {
        foreach (byte value in data)
        {
            crc ^= value;
            for (int bit = 0; bit < 8; bit++)
                crc = (crc >> 1) ^ ((crc & 1) != 0 ? 0xEDB88320u : 0u);
        }
        return crc;
    }

    private static (int Width, int Height, string Extension) ImageDimensions(ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length >= 24 && bytes[..8].SequenceEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }))
        {
            int width = BinaryPrimitives.ReadInt32BigEndian(bytes[16..]);
            int height = BinaryPrimitives.ReadInt32BigEndian(bytes[20..]);
            if (width > 0 && height > 0)
                return (width, height, "png");
        }
        if (bytes.Length >= 4 && bytes[0] == 0xff && bytes[1] == 0xd8)
        {
            int start = 2;
            while (start + 3 < bytes.Length && bytes[start++] == 0xff)
            {
                while (start < bytes.Length && bytes[start] == 0xff)
                    start++;
                if (start + 2 >= bytes.Length)
                    break;
                byte marker = bytes[start++];
                int length = BinaryPrimitives.ReadUInt16BigEndian(bytes[start..]);
                if (length < 2 || length > bytes.Length - start)
                    break;
                if (marker is 0xc0 or 0xc1 or 0xc2 && length >= 8)
                {
                    int height = BinaryPrimitives.ReadUInt16BigEndian(bytes[(start + 3)..]);
                    int width = BinaryPrimitives.ReadUInt16BigEndian(bytes[(start + 5)..]);
                    if (width > 0 && height > 0)
                        return (width, height, "jpg");
                }
                start += length;
            }
        }
        throw new ArgumentException("Expected a PNG or JPEG image with valid dimensions.");
    }

    private static XElement Root(string name, object content) => Element(name,
        new XAttribute(XNamespace.Xmlns + "w", W), new XAttribute(XNamespace.Xmlns + "r", R),
        new XAttribute(XNamespace.Xmlns + "wp", Wp), new XAttribute(XNamespace.Xmlns + "a", A),
        new XAttribute(XNamespace.Xmlns + "pic", Pic), new XAttribute(XNamespace.Xmlns + "v", V),
        new XAttribute(XNamespace.Xmlns + "w14", W14), new XAttribute(XNamespace.Xmlns + "mc", Mc),
        new XAttribute(Mc + "Ignorable", "w14"), content);
    private static XElement Extent(XName name, int width, int height) => new(name, new XAttribute("cx", width), new XAttribute("cy", height));
    private static XElement Position(string axis, int offset) => new(Wp + ("position" + axis), new XAttribute("relativeFrom", "page"), new XElement(Wp + "posOffset", offset));
    private static XElement Shading(uint rgb) => Element("shd", Attribute("val", "clear"), Attribute("fill", Hex(rgb)));
    private static XElement Margin(string side, double points) => Element(side, Attribute("w", Twips(points)), Attribute("type", "dxa"));
    private static XElement? Edge(string side, PdfCellBorder? edge) => edge is not { Width: > 0 } ? null :
        Element(side, Attribute("val", "single"), Attribute("sz", Math.Clamp(Units(edge.Width, 8), 2, 96)), Attribute("color", Hex(edge.Color)));
    private static string Align(PdfAlignment alignment) => alignment switch
    {
        PdfAlignment.Left => "left", PdfAlignment.Center => "center", PdfAlignment.Right => "right",
        PdfAlignment.Justify => "both", _ => throw new ArgumentException("Invalid Word alignment."),
    };

    private void WriteXml(string file, XElement element)
    {
        using var output = archive.CreateEntry(file).Open();
        element.Save(output, SaveOptions.DisableFormatting);
    }

    private void SavePart(string name, XElement element, string kind)
    {
        string path = "word/" + name;
        WriteXml(path, element);
        Register(path, WordType + kind + "+xml");
    }

    private void Register(string path, string type) =>
        contentTypes.Add(new XElement(Ct + "Override", new XAttribute("PartName", "/" + path), new XAttribute("ContentType", type)));

    private void SaveRelationships(Part part)
    {
        if (part.Relationships.HasElements)
            WriteXml($"word/_rels/{part.Name}.rels", part.Relationships);
    }

    private static XElement Relationship(string id, XName type, string target) =>
        new(Rel + "Relationship", new XAttribute("Id", id), new XAttribute("Type", type.NamespaceName + "/" + type.LocalName), new XAttribute("Target", target));

    private sealed class Part(string name)
    {
        public string Name { get; } = name;
        public XElement Relationships { get; } = new(Rel + "Relationships");
        private int nextId;
        public string Link(string type, string target, bool external = false)
        {
            string id = "rId" + ++nextId;
            var relationship = Relationship(id, R + type, target);
            if (external)
                relationship.Add(new XAttribute("TargetMode", "External"));
            Relationships.Add(relationship);
            return id;
        }
    }
}
