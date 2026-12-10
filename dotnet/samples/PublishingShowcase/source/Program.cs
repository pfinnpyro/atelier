using System.Globalization;
using System.Text.Json;
using Atelier;
using Atelier.Conversion;
using Atelier.Rendering;
using Atelier.Security;

CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
var root = Path.GetFullPath(args[0]);
var studio = new Studio(root);
studio.Publish();

internal sealed class Studio(string root)
{
    const uint Ink = 0x17343C, Teal = 0x256D62, Slate = 0x435D65, Rust = 0xA35432;
    const uint Paper = 0xEDF4F1, Ivory = 0xFAF2E7, Line = 0xC6D7D1, White = 0xFFFFFF;
    const int Seed = 94713;
    const string OpenPassword = "showcase-reader-94713";
    const string OwnerPassword = "showcase-owner-94713";
    private readonly byte[] mark = File.ReadAllBytes(Path.Combine(root, "assets", "field-mark.png"));
    private readonly byte[] coast = File.ReadAllBytes(Path.Combine(root, "assets", "coastal-ridge.jpg"));
    private readonly byte[] map = File.ReadAllBytes(Path.Combine(root, "assets", "transect-map.png"));

    public void Publish()
    {
        var cases = new (string Slug, string Type, int Count, bool Eligible, AtelierDocument Model)[]
        {
            ("01-invoice", "Freehand", 1, true, Invoice()),
            ("03-opening-procedure", "Freehand", 3, false, Procedure()),
            ("05-exhibition-program", "Freehand", 5, true, Exhibition()),
            ("08-north-harbor-review", "Brief template", 8, true, Brief(8, "North Harbor quarterly review", "NH-08", "North Harbor", 12)),
            ("12-estuary-monitor", "Brief template", 12, true, Brief(12, "Estuary monitoring digest", "EM-12", "Estuary Exchange", 35)),
            ("20-field-notebook", "Freehand", 20, true, Notebook())
        };
        var random = new Random(Seed);
        var eligible = cases.Where(c => c.Eligible).Select(c => c.Slug).ToArray();
        random.Shuffle(eligible.AsSpan());
        var selected = eligible.Take(3).ToHashSet();
        var metrics = new List<object>();
        foreach (var item in cases)
        {
            Console.WriteLine($"Generating {item.Slug}");
            var model = item.Model;
            var json = AtelierConversionEngine.Default.Export("json", model).Bytes;
            var xml = AtelierConversionEngine.Default.Convert("json", json, "xml").Bytes;
            var restored = AtelierConversionEngine.Default.Import("xml", xml).Document;
            if (!json.AsSpan().SequenceEqual(AtelierDocumentFormat.ToJson(restored)))
                throw new InvalidDataException($"{item.Slug} source did not round-trip");
            Write("source", item.Slug + ".atelier.json", json);
            Write("source", item.Slug + ".atelier.xml", xml);
            var result = restored.ToPdf();
            using var pdf = result.OpenPdf();
            if (pdf.PageCount != item.Count || pdf.WasRepaired)
                throw new InvalidDataException($"{item.Slug}: expected {item.Count} pages, got {pdf.PageCount}");
            Write("docs", item.Slug + ".pdf", result.Bytes);
            foreach (var index in new[] { 0, Math.Min(1, pdf.PageCount - 1), pdf.PageCount - 1 }.Distinct())
                Write("previews", $"{item.Slug}-p{index+1:00}.png", pdf.GetPage(index).RenderPng(96));

            var word = AtelierConversionEngine.Default.Export("docx", restored);
            Write("docs", item.Slug + ".docx", word.Bytes);
            if (selected.Contains(item.Slug))
            {
                var protectedPdf = restored.ToEncryptedPdf(OpenPassword, OwnerPassword, PdfPermissions.Print | PdfPermissions.FillForms);
                using var reader = protectedPdf.OpenPdf(OpenPassword);
                using var owner = protectedPdf.OpenPdf(OwnerPassword);
                if (reader.PageCount != item.Count || !reader.IsEncrypted || owner.GetSecurity().Access != PdfPasswordAccess.Owner)
                    throw new InvalidDataException("Encryption validation failed");
                Write("encrypted", item.Slug + "-encrypted.pdf", protectedPdf.Bytes);
            }
            metrics.Add(new { item.Slug, item.Type, item.Count, Encrypted=selected.Contains(item.Slug),
                Metadata=model.Metadata, PdfWarnings=result.Warnings, DocxWarnings=word.Warnings });
        }
        foreach (var (name, edge) in new (string,PdfCellBorder?)[] {("omitted",null),("zero",new(0,0xFF005A)),("positive",new(3,0xFF005A))})
        {
            var probe = Document("Diagonal border verification", "VERIFY", "QA", [
                Section([new PdfTable {ColumnCount=1,ColumnWidths=[150],Rows=[new([
                    new PdfTableCell {Borders=new() {Top=new(.8,Ink),Bottom=new(.8,Ink),Left=new(.8,Ink),Right=new(.8,Ink),DiagonalDown=edge,DiagonalUp=edge} }
                ]) {Height=90,HeightRule=PdfRowHeightRule.Exactly}]}], 240, 210, header:false)]);
            var output=probe.ToPdf();
            Write("verification",$"diagonal-{name}.pdf",output.Bytes);
            using var pdf=output.OpenPdf();
            Write("verification",$"diagonal-{name}.png",pdf.GetPage(0).RenderPng(144));
        }
        var sourceWord = File.ReadAllBytes(Path.Combine(root,"docs","03-opening-procedure.docx"));
        var imported = PdfConversion.FromWord(sourceWord);
        Write("verification","procedure-docx-to-pdf.pdf",imported.Bytes);
        File.WriteAllLines(Path.Combine(root,"verification","word-conversion-warnings.txt"), imported.Warnings);
        File.WriteAllText(Path.Combine(root,"manifest.json"),JsonSerializer.Serialize(
            new {Seed,OpenPassword,OwnerPassword,Documents=metrics},new JsonSerializerOptions {WriteIndented=true}));
    }

    private void Write(string folder, string name, byte[] bytes) => File.WriteAllBytes(Path.Combine(root, folder, name), bytes);

    private AtelierDocument Document(string title,string number,string subject,PdfSection[] sections,PdfWatermark? watermark=null) => new()
    {
        Font="Arial", FontSize=10.5, StrictFonts=true, Margins=new(64,47,57,47), Sections=sections, Watermark=watermark,
        Metadata=new() {Title=title,FileName=$"{number.ToLowerInvariant()}.pdf", Author="Juniper Quay Studio",
            Creator="Juniper Quay publishing lab", Subject=subject,SubjectReference=$"Archive {number}",
            Revision="B",DocumentNumber=number,Keywords="synthetic, print sample, Atelier",
            Custom=new() {["Collection"]="Common Documents",["Audience"]="Sample reviewers"}}
    };

    private PdfSection Section(PdfBlock[] blocks,double width=612,double height=792,string key="JUNIPER QUAY  /  FIELD EDITIONS",
        bool header=true,PdfFrame[]? frames=null,PdfWatermark? watermark=null,bool suppress=false) => new()
    {
        Width=width,Height=height,
        MarginOverride=header ? null : new(32),
        HeaderDistance=26,FooterDistance=24,Frames=frames??[],Blocks=blocks,Watermark=watermark,SuppressWatermark=suppress,
        Headers=header ? new() {Default=[Running(key, width-94)],FirstPage=[Running(key+"  /  OPENING",width-94)],
            EvenPages=[Running("FIELD EDITIONS  /  "+key,width-94)]} : null,
        Footers=header ? new() {Default=[Footer(width-94,"JUNIPER QUAY STUDIO")],FirstPage=[Footer(width-94,"FIELD EDITION")],
            EvenPages=[Footer(width-94,"REVIEW COPY")]} : null
    };

    private static PdfParagraph Running(string text,double width) => new()
    {
        Runs=[new(text){FontSize=8.5,Bold=true,Color=Teal}],
        Format=new() {SpaceAfter=7,BottomBorder=new(.55,Line),BorderSpacing=6}
    };

    private static PdfParagraph Footer(double width,string text) => new()
    {
        Runs=[new(text+"\t"){FontSize=8,Color=Slate},new("Page "){FontSize=8,Color=Slate},
            PdfTextRun.PageNumber() with {FontSize=8,Color=Slate},new(" / "){FontSize=8,Color=Slate},
            PdfTextRun.PageCount() with {FontSize=8,Color=Slate}],
        Format=new(){SpaceAfter=0,TabStops=[new(width,PdfTabAlignment.Right)],TopBorder=new(.5,Line),BorderSpacing=6}
    };

    private static PdfParagraph K(string text) => new()
    {
        Runs=[new(text.ToUpperInvariant()){Bold=true,FontSize=9,Color=Teal,CharacterSpacing=.7}],
        Format=new(){SpaceBefore=4,SpaceAfter=8,KeepWithNext=true}
    };
    private static PdfParagraph H(string text,string? anchor=null,int size=30) => new()
    {
        Runs=[new(text){FontSize=size,Font=size>=24?"Georgia":"Arial",Bold=true,Color=Ink}],Anchor=anchor,
        Format=new(){SpaceAfter=10,KeepWithNext=true,LineSpacing=1.04}
    };
    private static PdfParagraph P(string text,double size=10.5,double after=8) => new()
    {
        Runs=[new(text){FontSize=size,Color=Slate}],Format=new(){SpaceAfter=after,LineSpacing=1.14}
    };

    private static PdfParagraph Callout(string title,string text) => new()
    {
        Runs=[new(title+"  "){Bold=true,Color=Teal},new(text){Color=Ink}],
        Format=new(){Shading=Paper,LeftIndent=10,RightIndent=10,SpaceBefore=6,SpaceAfter=11,TopBorder=new(.6,Line),
            BottomBorder=new(.6,Line),BorderSpacing=5,KeepLinesTogether=true}
    };

    private static PdfParagraph Rich() => new()
    {
        Runs=[new("Editorial status: "){Bold=true,Color=Ink},new("confirmed"){Highlight=0xEEE0A9,Bold=true,Color=Teal},
            new("  /  "),new("tentative"){Strikethrough=true,Color=Rust},new("  /  "),
            new("read the companion notes"){Underline=true,Hyperlink="https://example.com/field-notes",Color=Teal}],
        Format=new(){SpaceAfter=10,LeftIndent=5,RightIndent=8,LineSpacing=15,LineSpacingRule=PdfLineSpacingRule.AtLeast}
    };
    private static PdfParagraph Reference(string label,string anchor) => new()
    {
        Runs=[new(label+"\t"){Color=Ink},PdfTextRun.PageReference(anchor) with {Color=Teal,Bold=true}],
        Format=new(){TabStops=[new(480,PdfTabAlignment.Right,PdfTabLeader.Dots)],SpaceAfter=5}
    };

    private static PdfList Steps(string subject) => new()
    {
        LevelIndent=20,
        Levels=[new(){Marker=PdfListMarker.Decimal},new(){Marker=PdfListMarker.LowerLetter},new(){Marker=PdfListMarker.Bullet,Bullet="–"}],
        Items=[new(0, new PdfParagraph {Runs=[new("Prepare. "){Bold=true,Color=Teal},new($"Confirm the materials for {subject}.")]}),
            new(1,new PdfParagraph {Runs=[new("Review the checklist"){Italic=true,Color=Slate},new(" before opening the workspace.")]}),
            new(2,P("Keep the signed copy in the reference binder.",9.5,3)),
            new(0,new PdfParagraph {Runs=[new("Record. "){Bold=true,Color=Teal},new("Capture any exception and its owner.")]}),
            new(1,P("Separate observations from decisions.",10,3))]
    };

    private static PdfTableCell Cell(string text,int row,bool header=false,PdfVerticalAlignment v=PdfVerticalAlignment.Middle) => new()
    {
        Blocks=[new PdfParagraph{Runs=[new(text){Bold=header,Color=header?White:Ink,FontSize=header?9:9.5}],
            Format=new(){SpaceAfter=0,LineSpacing=1.05}}],
        Padding=new(5,8,5,8),Shading=header?Ink:row%2==0?Paper:White,
        VerticalAlignment=v,
        Borders=new() {Bottom=new(.5,Line,row%3==1?PdfBorderStyle.Dotted:PdfBorderStyle.Solid),
            DiagonalDown=new(0,0xF00054),DiagonalUp=new(0,0xF00054)}
    };
    private static PdfTable Table(string[][] data,double[] weights) => new()
    {
        ColumnCount=weights.Length,ColumnWeights=weights,HeaderRows=1,
        ColumnAlignments=Enumerable.Repeat(PdfAlignment.Left,weights.Length-1).Append(PdfAlignment.Right).ToArray(),
        Rows=data.Select((r,i)=>new PdfTableRow(r.Select(x=>Cell(x,i,i==0)).ToArray())
        {Height=i==0?28:22,HeightRule=PdfRowHeightRule.AtLeast,KeepWithNext=i==0?1:0}).ToArray()
    };
    private static PdfTable MergeTable(string subject) => new()
    {
        ColumnCount=3,ColumnWidths=[90,204,204],HeaderRows=1,
        Rows=[
            new([new() { ColumnSpan=3,Shading=Ink,Padding=new(8),Blocks=[
                new PdfParagraph {Runs=[new(subject.ToUpperInvariant()){Bold=true,Color=White,FontSize=9}],Format=new(){SpaceAfter=0}}]}]),
            new([new() {RowSpan=2,Blocks=[P("Working group",10,0)],Shading=Paper,Padding=new(8),
                Borders=new(){Bottom=new(.7,Line),Right=new(.6,Line),DiagonalUp=new(0),DiagonalDown=new(0)}},
                Cell("Operations",1),Cell("Confirm dependencies",1)]) {Height=25,HeightRule=PdfRowHeightRule.Exactly},
            new([Cell("Documentation",2),Cell("Publish approved notes",2)]) {Height=25,HeightRule=PdfRowHeightRule.Exactly},
            new([new() {ColumnSpan=3,Blocks=[Table([["Checkpoint","Status"],["Review window","Scheduled"],["Evidence","Attached"]],[2,1])],
                Padding=new(6),Shading=Ivory}]) {KeepTogether=true}
        ]
    };

    private PdfCanvas Chart(string label, int shift=0,double width=495)
    {
        var ops = new List<PdfCanvasOperation>
        {
            new PdfCanvasRectangle {X=0,Y=0,Width=width,Height=144,Radius=11,Fill=Paper},
            new PdfCanvasText {X=16,Y=10,Text=label,Size=11,Bold=true,Color=Ink,BoxWidth=width-32,BoxHeight=23,Fit=PdfCanvasTextFit.Shrink},
            new PdfCanvasSave(),new PdfCanvasClip {X=15,Y=35,Width=width-30,Height=90,Radius=5},
            new PdfCanvasDash {Pattern=[3,3]},new PdfCanvasLine {X1=18,Y1=79,X2=width-18,Y2=79,Stroke=Slate,StrokeWidth=.6},
            new PdfCanvasDash {Pattern=[]},
            new PdfCanvasOpacity {Fill=.88,Stroke=1},PdfCanvasTransform.Translate(26,0)
        };
        for(var n=0;n<6;n++)
        {
            var height=26+(n*17+shift)%55;
            ops.Add(new PdfCanvasRectangle {X=n*(width-102)/6,Y=120-height,Width=23,Height=height,Radius=4,Fill=n%2==0?Teal:0x77A89C});
            ops.Add(new PdfCanvasText {X=n*(width-102)/6,Y=122,Text=$"W{n+1}",Size=7,Color=Slate});
        }
        ops.Add(new PdfCanvasRestore());
        ops.Add(new PdfCanvasPie {X=width-75,Y=42,Width=47,Height=47,StartAngle=0,SweepAngle=238,Fill=Teal});
        ops.Add(new PdfCanvasPie {X=width-75,Y=42,Width=47,Height=47,StartAngle=238,SweepAngle=122,Fill=0xE3B890});
        ops.Add(new PdfCanvasEllipse {X=width-64,Y=53,Width=25,Height=25,Fill=Paper});
        ops.Add(new PdfCanvasPolygon {Points=[width-105,105,width-97,113,width-105,121,width-113,113],Closed=true,Fill=Rust});
        ops.Add(new PdfCanvasSave());
        ops.Add(PdfCanvasTransform.Rotate(-8,width-71,110));
        ops.Add(new PdfCanvasImage {Data=mark,X=width-78,Y=99,Width=24,Height=24});
        ops.Add(new PdfCanvasRestore());
        return new() {Width=width,Height=145,Alignment=PdfAlignment.Center,Operations=ops.ToArray()};
    }

    private PdfFrame[] CoverFrames() =>
    [
        new() {Coordinates=PdfFrameCoordinates.PageFraction,X=.84,Y=.025,Width=.075,Height=.085,
            Blocks=[new PdfImage(mark,20,20)]},
        new() {Coordinates=PdfFrameCoordinates.ContentFraction,X=.01,Y=.78,Width=.14,Height=.004,Fill=Teal}
    ];

    private AtelierDocument Invoice() => Document("Studio services invoice","JQS-104","Professional services billing",
    [
        Section([
            K("ACCOUNTS  /  SERVICE INVOICE"),H("Studio services invoice"),
            P("Issued 10 December 2026    |    Due 8 January 2027",11),
            new PdfImage(mark,42,42),
            P("From Juniper Quay Studio to Larch Hall Cooperative"),
            Table([["Description","Hours","Unit price","Amount"],["Exhibition proofing","6","$95.00","$570.00"],
                ["Wayfinding design","10","$95.00","$950.00"],["Print preparation","4","$90.00","$360.00"],
                ["Total due","20","","$1,880.00"]],[3,1,1.4,1.4]),
            Callout("Remittance reference","Use JQS-104 when recording this payment."),
            new PdfCheckbox {FieldName="invoice_reconciled",Label="Reconciled against purchase authorization",Tooltip="Internal invoice reconciliation"},
            Rich()
        ], key:"JUNIPER QUAY  /  ACCOUNTS")
    ]);

    private AtelierDocument Procedure() => Document("Gallery opening procedure","OPS-203","Facility operating procedure",
    [
        Section([K("PROCEDURE  /  VISITOR SERVICES"),H("Gallery opening procedure","opening"),
            P("Applies to the east gallery, reading room, and public foyer during normal opening hours."),
            Reference("Opening inspection","inspection"),Reference("Close the log","signoff"),Steps("public opening"),
            Callout("Escalation","Record an owner for every exception before inviting visitors into the space.")], key:"LARCH HALL  /  OPERATIONS"),
        Section([K("02  /  PRE-OPENING"),H("Opening inspection","inspection",27),
            Table([["Zone","Check","Owner"],["East gallery","Door clearance and signage","Lead"],
                ["Foyer","Visitor materials and free walkways","Desk"],["Reading room","Furniture and booking board","Host"]],[1.2,3,1]),
            H("Inspection record",size:15),
            new PdfCheckbox {FieldName="route_clear",Label="Visitor route clear",Checked=true},
            new PdfCheckbox {FieldName="signage_verified",Label="Signage and room labels verified"},
            new PdfCheckbox {FieldName="exception_logged",Label="Exceptions entered in the log"},
            P("Attach a short written description when an item needs follow-up.")], key:"LARCH HALL  /  OPERATIONS"),
        Section([K("03  /  HANDOFF"),H("Close the log","signoff",27),MergeTable("Responsibility matrix"),
            new PdfSignatureBlock {FieldName="shift_lead_signature",Caption=P("Shift lead signature",10,3),Width=260,Height=58},
            P("The signature field is blank in this sample.")], key:"LARCH HALL  /  OPERATIONS")
    ]);

    private AtelierDocument Exhibition() => Document("Contours of a Coast","EX-305","Exhibition program",
    [
        Section([K("LARCH HALL  /  WINTER EXHIBITION"),H("Contours of a Coast","event-cover"),
            P("An exhibition of sketches, charts and shoreline field notes.",14),
            new PdfImage(coast,510,187),P("Plate 1. A fictional coast at late afternoon.",9),
            Reference("Opening day schedule","event-schedule"),Reference("Map and access","event-map"),
            Reference("Visitor notes","event-notes")],frames:CoverFrames(),key:"LARCH HALL  /  EXHIBITIONS"),
        Section([K("02  /  WHAT TO SEE"),H("The collection",size:27),Rich(),
            Steps("the collection"),new PdfImage(map,330,176),
            P("The illustrated transect connects six points in a fictional observation network.")],key:"LARCH HALL  /  EXHIBITIONS"),
        Section([K("03  /  SCHEDULE"),H("Opening day schedule","event-schedule",27),
            Table([["Time","Session","Room"],["10:00","Gallery doors open","Foyer"],["11:15","Curator walk","East gallery"],
                ["13:00","Map-reading workshop","Reading room"],["16:30","Closing conversation","East gallery"]],[1,3,1.4]),
            Callout("Access","Large-print notes and a step-free route are available at the visitor desk.")],key:"LARCH HALL  /  EXHIBITIONS"),
        Section([K("04  /  FIND YOUR WAY"),H("Map and access","event-map"),new PdfImage(map,470,251),
            P("Diagram for this fictional program. The orange points identify the suggested sequence.")],792,612,key:"LARCH HALL  /  EXHIBITIONS"),
        Section([K("05  /  VISITOR NOTES"),H("Visitor notes","event-notes",27),P("Which view or measurement changed how you read the coastline?"),
            new PdfCheckbox {FieldName="visit_share",Label="Share my notes with the program team"},
            new PdfCheckbox {FieldName="visit_large_print",Label="Request the large-print program"},
            Callout("Further reading","Visit the companion notes for a short guide to the collection."),Rich()],key:"LARCH HALL  /  EXHIBITIONS")
    ]);

    // The two monitoring reports share this one template. Titles, agencies, and measurements are input data.
    private AtelierDocument Brief(int target,string title,string id,string agency,int offset)
    {
        var key="MONITORING BRIEF  /  "+agency.ToUpperInvariant();
        var sections = new List<PdfSection>
        {
            Section([K("MONITORING SERIES  /  "+id),H(title),P($"Prepared for {agency}. Synthetic observations for the seasonal reporting window.",13),
                new PdfImage(coast,510,187),Reference("Observation register","register"),Reference("Close-out","close-out"),
                Callout("Publication scope","This report records observations and quality checks for a fictional monitoring program.")],
                frames:CoverFrames(),key:key,suppress:true),
            Section([K("OBSERVATIONS  /  REGISTER"),H("Observation register","register",26),
                P("Repeated column headings, row sizing, alternating fills and dotted rules carry through this spread."),
                Table([["Record","Location","Status","Reading"],
                    ..Enumerable.Range(1,64).Select(i=>new[]{$"OBS-{i:000}",$"Station {i%6+1}",i%8==0?"Review":"Recorded",$"{i*3+offset} units"})],
                    [1.1,1.7,1.5,1.2])],key:key)
        };
        for(var i=0;i<target-5;i++)
        {
            PdfBlock[] blocks = (i%3) switch
            {
                0 => [K($"ANALYSIS SHEET  /  {i+1:00}"),H("Seasonal movement",size:26),Chart("Relative activity by checkpoint",offset+i*3),
                    P("Bars reflect synthetic checkpoint counts. The ring separates the larger and smaller component."),Rich()],
                1 => [K($"ANALYSIS SHEET  /  {i+1:00}"),H("Coverage and responsibility",size:26),
                    MergeTable("Responsibility matrix"),Steps("the sampling window")],
                _ => [K($"ANALYSIS SHEET  /  {i+1:00}"),H("Field map",size:26),new PdfImage(map,380,203),
                    Callout("Review note",$"Record {agency} field observations independently of the grading discussion.")]
            };
            sections.Add(Section(blocks,key:key));
        }
        sections.Add(Section([K("FINAL SHEET  /  RELEASE"),H("Close-out","close-out",28),
            new PdfCheckbox {FieldName="appendix_reviewed",Label="Observation register reviewed",Checked=true},
            new PdfCheckbox {FieldName="appendix_exception",Label="Follow-up required"},Callout("Filed copy","Place the brief and register in the archive together.")],
            key:key,watermark:new(){Text="ARCHIVE",Color=Teal,Opacity=.11,Rotation=-24,Foreground=false}));
        return Document(title,id,"Environmental monitoring report",sections.ToArray());
    }

    private AtelierDocument Notebook()
    {
        var sections=new List<PdfSection>
        {
            Section([K("FIELD NOTEBOOK  /  FOLIO 20"),H("Tidal transect notebook"),P("Twenty pages for a fictional coastal survey.",15),
                new PdfImage(coast,510,187),Reference("Station 01","station-01"),Reference("Station 09","station-09"),
                Reference("Field close-out","notebook-close"),
                Callout("Edition note","Some observation pages are deliberately open for handwritten work.")],frames:CoverFrames(),key:"TRANSECT NOTEBOOK")
        };
        for(var i=1;i<=18;i++)
        {
            var anchor=$"station-{i:00}";
            var heading=H($"Station {i:00}",anchor,26);
            PdfBlock[] content = (i%4) switch
            {
                1 => [K("FIELD OBSERVATION"),heading,P("Describe the approach, time, and visible shoreline features."),new PdfImage(map,360,192),
                    Table([["Variable","Reading"],["Surface texture",i%2==0?"Fine":"Coarse"],["Planned revisit","Next sampling window"]],[2,1])],
                2 => [K("FIELD OBSERVATION"),heading,P("Keep this sheet for a sketch or longer notes.")],
                3 => [K("FIELD OBSERVATION"),heading,Chart("Relative counts by checkpoint",i*5),
                    new PdfCheckbox {FieldName=$"station_{i:00}_checked",Label="Reviewed this observation sheet"}],
                _ => [K("FIELD OBSERVATION"),heading,Steps("the station log"),Rich()]
            };
            sections.Add(i==9?Section(content,792,612,key:"TRANSECT NOTEBOOK  /  LANDSCAPE INSERT"):
                Section(content,key:"TRANSECT NOTEBOOK"));
        }
        sections.Add(Section([K("CLOSE-OUT"),H("Field close-out","notebook-close",28),MergeTable("Archival handoff"),
            new PdfCheckbox {FieldName="copies_logged",Label="Reference copies logged",Checked=true}],
            key:"TRANSECT NOTEBOOK",watermark:new(){Image=mark,Bounds=new(.67,.48,.18,.20),Opacity=.12,Foreground=false}));
        return Document("Tidal transect notebook","TN-020","Field survey notebook",sections.ToArray());
    }
}
