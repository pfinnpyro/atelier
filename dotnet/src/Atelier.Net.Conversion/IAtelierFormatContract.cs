namespace Atelier.Conversion;

/// <summary>The directions in which a file format maps to the Atelier document model.</summary>
[Flags]
public enum AtelierFormatCapabilities
{
    /// <summary>The format is unsupported.</summary>
    None = 0,

    /// <summary>Reads a file into an Atelier document.</summary>
    Import = 1,

    /// <summary>Writes a file from an Atelier document.</summary>
    Export = 2,
}

/// <summary>An imported document and any changes made while mapping its source format.</summary>
public sealed record AtelierImportResult(
    AtelierDocument Document,
    IReadOnlyList<string> Warnings);

/// <summary>A generated file, its media type, and any conversion warnings.</summary>
public sealed record AtelierExportResult(
    byte[] Bytes,
    string ContentType,
    IReadOnlyList<string> Warnings);

/// <summary>Maps one file format to or from the shared Atelier document model.</summary>
public interface IAtelierFormatContract
{
    /// <summary>The file extension, such as <c>docx</c>. A leading period is optional.</summary>
    string Extension { get; }

    /// <summary>The directions implemented by this contract.</summary>
    AtelierFormatCapabilities Capabilities { get; }

    /// <summary>Reads source bytes and maps them into an Atelier document.</summary>
    AtelierImportResult Import(ReadOnlyMemory<byte> source) =>
        throw new NotSupportedException($"The '{Extension}' contract does not support import.");

    /// <summary>Maps an Atelier document into this format and writes the resulting file.</summary>
    AtelierExportResult Export(AtelierDocument document) =>
        throw new NotSupportedException($"The '{Extension}' contract does not support export.");
}
