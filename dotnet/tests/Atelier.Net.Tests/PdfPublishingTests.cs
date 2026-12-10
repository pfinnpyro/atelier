using System.IO.Compression;
using System.Text;
using System.Xml.Linq;
using Atelier.Conversion;
using Atelier.Rendering;
using Atelier.Security;

namespace Atelier.Tests;

public class PdfPublishingTests
{
    private static AtelierDocument Source() => new()
    {
        Title = "Fallback",
        Metadata = new()
        {
            Title = "Equipment Inspection",
            FileName = "inspection-104.pdf",
            Author = "Sam Rivera",
            Subject = "Receiving",
            Keywords = "inspection",
            Creator = "Inspection Desk",
            Revision = "B",
            DocumentNumber = "INS-104",
            SubjectReference = "STATION-2",
            Custom = new() { ["Department"] = "Quality" },
        },
        Sections =
        [
            new() { Blocks = [new PdfCheckbox { FieldName = "Inspection complete", Label = "Done", Checked = true }] },
        ],
    };

    [Fact]
    public void PublishesNamedMetadataAndCheckboxesInAnEncryptedPdf()
    {
        var source = Source();
        using var xml = new MemoryStream(AtelierDocumentFormat.ToXml(source));
        source = AtelierDocumentFormat.FromXml(xml);
        var result = source.ToEncryptedPdf("opening-password", "owner-password", PdfPermissions.FillForms);
        Assert.Equal("inspection-104.pdf", result.FileName);
        Assert.Throws<AtelierException>(() => result.OpenPdf());
        using var opened = result.OpenPdf("opening-password");
        Assert.True(opened.IsEncrypted);
        Assert.Equal(result.PageCount, opened.PageCount);
        var permissions = opened.GetSecurity().Permissions;
        Assert.True(permissions.HasFlag(PdfPermissions.FillForms));
        Assert.False(permissions.HasFlag(PdfPermissions.Print));
        using var owner = PdfSecurity.Open(result.Bytes, "owner-password");
        Assert.Equal(PdfPasswordAccess.Owner, owner.GetSecurity().Access);
        string plain = Encoding.Latin1.GetString(owner.ExportUnencrypted());
        foreach (var (name, value) in new (string, string)[]
        {
            ("Title", "Equipment Inspection"), ("Author", "Sam Rivera"), ("Subject", "Receiving"),
            ("Keywords", "inspection"), ("Creator", "Inspection Desk"), ("Producer", "Atelier"),
            ("FileName", "inspection-104.pdf"), ("Revision", "B"), ("DocumentNumber", "INS-104"),
            ("SubjectReference", "STATION-2"), ("Department", "Quality"),
        })
        {
            string hex = Convert.ToHexString(Encoding.ASCII.GetBytes(value));
            Assert.Contains($"/{name} <{hex}>", plain);
        }
        Assert.Contains("/FT /Btn", plain);
        Assert.Contains("/AS /Yes", plain);
    }

    [Fact]
    public void WordExportsAnEditableCheckboxAndImportsItsPrintedState()
    {
        var word = Source().ToDocx();
        XNamespace w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        XNamespace w14 = "http://schemas.microsoft.com/office/word/2010/wordml";
        using var zip = new ZipArchive(new MemoryStream(word.Bytes));
        using var main = zip.GetEntry("word/document.xml")!.Open();
        var properties = Assert.Single(XDocument.Load(main).Descendants(w + "sdtPr"));
        Assert.Equal("Inspection complete", (string?)properties.Element(w + "tag")?.Attribute(w + "val"));
        Assert.Equal("1", (string?)properties.Element(w14 + "checkbox")?.Element(w14 + "checked")?.Attribute(w14 + "val"));
        Assert.DoesNotContain(zip.Entries, entry => entry.FullName.Contains("activeX", StringComparison.OrdinalIgnoreCase));

        var converted = PdfConversion.FromWord(word.Bytes);
        Assert.Contains(converted.Warnings, warning => warning.Contains("checkbox content controls"));
        using var pdf = converted.OpenPdf();
        Assert.Contains("Done", pdf.GetPage(0).ExtractText().Text);
        string raw = Encoding.Latin1.GetString(converted.Bytes);
        Assert.Contains("/Author (Sam Rivera)", raw);
        Assert.Contains("/Department (Quality)", raw);
        Assert.Contains("/Subtype /Form", raw);
    }

    [Fact]
    public void RejectsCustomMetadataThatWouldOverrideTheAuthor()
    {
        var document = new AtelierDocument { Metadata = new() { Custom = new() { ["author"] = "Override" } } };
        var error = Assert.Throws<AtelierException>(() => document.ToPdf());
        Assert.Contains("reserved", error.Message);
    }
}
