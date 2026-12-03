using Atelier.Interop;

namespace Atelier.Export;

/// <summary>Exports PDFs with their existing security intact.</summary>
public static unsafe class PdfExport
{
    /// <summary>Exports the current PDF bytes with their existing security intact.</summary>
    public static byte[] Export(this PdfDocument document)
    {
        ArgumentNullException.ThrowIfNull(document);
        using var doc = document.Acquire();
        AtelierBytes bytes = default;
        var status = NativeMethods.atelier_document_export(doc.Ptr, 0, null, 0, null, 0, 0, &bytes);
        return Native.TakeBytes(status, bytes);
    }

    /// <summary>Writes the current PDF to a stream, leaving the stream open.</summary>
    public static void Export(this PdfDocument document, Stream destination)
    {
        ArgumentNullException.ThrowIfNull(destination);
        destination.Write(document.Export());
    }

    /// <summary>Saves the current PDF to a file, replacing any existing file at that path.</summary>
    public static void Save(this PdfDocument document, string path) => File.WriteAllBytes(path, document.Export());
}
