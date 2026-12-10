using Atelier.Security;

namespace Atelier.Conversion;

/// <summary>Atelier's document model for authored content and layout.</summary>
/// <remarks>Dimensions are in PDF points. Atelier resolves layout, page breaks, and page fields when generating the PDF.</remarks>
public class AtelierDocument
{
    /// <summary>Document metadata title.</summary>
    public string Title { get; init; } = "";

    /// <summary>Optional metadata for the exported document.</summary>
    public PdfMetadata? Metadata { get; init; }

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

    /// <summary>
    /// Fail instead of substituting: every font family must be installed, allow embedding, and cover
    /// every character. A missing bold or italic face is simulated from the family, as PDFsharp does. Use in production so a missing font cannot change
    /// line breaks unnoticed. Fonts are read from the system font folders and from the folder named by
    /// the <c>ATELIER_FONT_DIR</c> environment variable, which is how hosts without Windows fonts supply them.
    /// </summary>
    public bool StrictFonts { get; init; }

    /// <summary>Composes and verifies the finished PDF in the native engine, then returns its bytes, page count, and layout warnings.</summary>
    public PdfConversionResult ToPdf() => PdfConversion.Compose(this);

    /// <summary>Composes an AES-256 encrypted PDF using Atelier's native security engine.</summary>
    /// <remarks>Passwords are supplied at publish time and are outside the serialized document model.</remarks>
    public PdfConversionResult ToEncryptedPdf(string openingPassword, string ownerPassword,
        PdfPermissions permissions = PdfPermissions.All)
    {
        ArgumentNullException.ThrowIfNull(openingPassword);
        ArgumentNullException.ThrowIfNull(ownerPassword);
        var result = ToPdf();
        using var pdf = result.OpenPdf();
        return result with { Bytes = pdf.ExportEncrypted(openingPassword, ownerPassword, permissions) };
    }

    /// <summary>Exports this document as an editable Office Open XML file.</summary>
    public WordExportResult ToDocx() => WordExport.ToDocx(this);
}
