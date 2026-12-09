using MigraDoc.DocumentObjectModel;
using MigraDoc.DocumentObjectModel.Shapes;
using MigraDoc.DocumentObjectModel.Tables;
using MigraDoc.DocumentObjectModel.Fields;
using MigraDoc.Rendering;

const string outputDirectory = "../../test-data/pdfsharp-migradoc";

Directory.CreateDirectory(outputDirectory);

var document = new Document();
document.Info.Title = "Atelier MigraDoc compatibility sample";
var style = document.Styles[StyleNames.Normal]!;
style.Font.Name = "Arial";
style.Font.Size = 10;

var section = document.AddSection();
section.PageSetup.PageFormat = PageFormat.Letter;
section.PageSetup.Orientation = Orientation.Portrait;
section.PageSetup.TopMargin = Unit.FromPoint(54);
section.PageSetup.BottomMargin = Unit.FromPoint(54);
section.PageSetup.LeftMargin = Unit.FromPoint(54);
section.PageSetup.RightMargin = Unit.FromPoint(54);

var header = section.Headers.Primary;
header.AddParagraph("Atelier header").Format.Font.Bold = true;
var footer = section.Footers.Primary;
var footerParagraph = footer.AddParagraph();
footerParagraph.AddText("Page ");
footerParagraph.Add(new PageField());
footerParagraph.AddText(" of ");
footerParagraph.AddText("?");

var heading = section.AddParagraph("MigraDoc compatibility fixture");
heading.Format.Font.Size = 18;
heading.Format.Font.Bold = true;
heading.Format.SpaceAfter = Unit.FromPoint(12);

var lead = section.AddParagraph(
    "This baseline exercises paragraph line height, space before and after, tab leaders, " +
    "a repeated table heading, merged cells, row heights, borders and page fields.");
lead.Format.LineSpacing = Unit.FromPoint(14);
lead.Format.LineSpacingRule = LineSpacingRule.Exactly;
lead.Format.SpaceAfter = Unit.FromPoint(8);

var tabs = section.AddParagraph();
tabs.Format.TabStops.AddTabStop(Unit.FromCentimeter(12), TabAlignment.Right, TabLeader.Dots);
tabs.AddText("Shipping reference");
tabs.AddTab();
tabs.AddText("PO-2026-000481");

var table = section.AddTable();
table.AddColumn(Unit.FromPoint(220));
table.AddColumn(Unit.FromPoint(150));
table.AddColumn(Unit.FromPoint(150));
table.Borders.Width = 0.5;

var headerRow = table.AddRow();
headerRow.HeadingFormat = true;
headerRow.Height = Unit.FromPoint(22);
headerRow.VerticalAlignment = VerticalAlignment.Center;
headerRow.Cells[0].AddParagraph("Description");
headerRow.Cells[1].AddParagraph("Quantity");
headerRow.Cells[2].AddParagraph("Status");

for (var i = 1; i <= 24; i++)
{
    var row = table.AddRow();
    row.HeightRule = RowHeightRule.AtLeast;
    row.Height = Unit.FromPoint(i % 5 == 0 ? 28 : 18);
    row.VerticalAlignment = i % 3 == 0 ? VerticalAlignment.Bottom : VerticalAlignment.Top;
    row.Cells[0].AddParagraph($"Line item {i}");
    row.Cells[1].AddParagraph((i * 7).ToString());
    row.Cells[2].AddParagraph(i % 4 == 0 ? "Hold" : "Released");
}

var merged = section.AddParagraph();
merged.AddText("Merged text and exact line height");
merged.Format.LineSpacing = Unit.FromPoint(12);
merged.Format.LineSpacingRule = LineSpacingRule.Exactly;
merged.Format.PageBreakBefore = true;
merged.Format.KeepWithNext = true;

var paragraph = section.AddParagraph(
    "This final page starts with a page-break-before paragraph. " +
    "It should provide a stable baseline for MigraDoc layout comparison.");
paragraph.Format.SpaceBefore = Unit.FromPoint(18);
paragraph.Format.KeepTogether = true;

var renderer = new PdfDocumentRenderer { Document = document };
renderer.RenderDocument();
renderer.Save(Path.Combine(outputDirectory, "migradoc-compatibility-letter.pdf"));

var twoColumn = new Document();
var twoSection = twoColumn.AddSection();
twoSection.PageSetup.PageFormat = PageFormat.A4;
twoSection.PageSetup.Orientation = Orientation.Landscape;
twoSection.PageSetup.LeftMargin = Unit.FromPoint(36);
twoSection.PageSetup.RightMargin = Unit.FromPoint(36);
twoSection.AddParagraph("MigraDoc A4 landscape table fixture").Format.Font.Size = 16;
var twoTable = twoSection.AddTable();
twoTable.Borders.Width = 0.75;
twoTable.AddColumn(Unit.FromPoint(180));
twoTable.AddColumn(Unit.FromPoint(180));
twoTable.AddColumn(Unit.FromPoint(180));
for (var i = 0; i < 60; i++)
{
    var row = twoTable.AddRow();
    row.HeightRule = RowHeightRule.AtLeast;
    row.Height = Unit.FromPoint(i % 7 == 0 ? 26 : 16);
    row.Cells[0].MergeRight = i % 11 == 0 ? 1 : 0;
    row.Cells[0].AddParagraph($"Part {i:D3}");
    if (i % 11 != 0)
    {
        row.Cells[1].AddParagraph((i * 3).ToString());
        row.Cells[2].AddParagraph(i % 2 == 0 ? "Complete" : "Pending");
    }
}
var twoRenderer = new PdfDocumentRenderer { Document = twoColumn };
twoRenderer.RenderDocument();
twoRenderer.Save(Path.Combine(outputDirectory, "migradoc-compatibility-a4-landscape.pdf"));
