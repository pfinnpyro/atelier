namespace Atelier.Conversion;

/// <summary>Document information written into the PDF by Atelier.</summary>
public sealed class PdfMetadata
{
    /// <summary>Suggested file name. The caller chooses the actual output path.</summary>
    public string? FileName { get; init; }

    /// <summary>Document title. Overrides <see cref="AtelierDocument.Title"/> when supplied.</summary>
    public string? Title { get; init; }

    /// <summary>The person or organization that authored the document.</summary>
    public string? Author { get; init; }

    /// <summary>Document subject.</summary>
    public string? Subject { get; init; }

    /// <summary>Search keywords.</summary>
    public string? Keywords { get; init; }

    /// <summary>Optional application that authored the source. Atelier is recorded separately as the PDF producer.</summary>
    public string? Creator { get; init; }

    /// <summary>Revision identifier, such as A or 12.</summary>
    public string? Revision { get; init; }

    /// <summary>Document number or identifier.</summary>
    public string? DocumentNumber { get; init; }

    /// <summary>Optional reference associated with the subject.</summary>
    public string? SubjectReference { get; init; }

    /// <summary>Additional text properties. Names must be distinct from the built-in properties.</summary>
    public Dictionary<string, string> Custom { get; init; } = new();
}
