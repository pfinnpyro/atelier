using System.Diagnostics;

namespace Atelier.Conversion;

/// <summary>A Word document and any export fidelity warnings.</summary>
/// <param name="Bytes">Encoded Word document.</param>
/// <param name="Warnings">Features that changed during export.</param>
public sealed record WordExportResult(byte[] Bytes, IReadOnlyList<string> Warnings);

/// <summary>Exports editable Word documents from a composition.</summary>
public static class WordExport
{
    /// <summary>Exports an editable Office Open XML document.</summary>
    public static WordExportResult ToDocx(PdfComposition composition)
    {
        ArgumentNullException.ThrowIfNull(composition);
        return ToDocx((AtelierDocument)composition);
    }

    /// <summary>Exports Atelier's document model as an editable Office Open XML file.</summary>
    public static WordExportResult ToDocx(AtelierDocument document)
    {
        ArgumentNullException.ThrowIfNull(document);
        return new WordPackage(document).Build();
    }

    /// <summary>Exports a binary Word 97–2003 document using an installed LibreOffice executable.</summary>
    public static Task<WordExportResult> ToDocAsync(PdfComposition composition, string libreOfficePath,
        CancellationToken cancellationToken = default) =>
        ExportDocAsync(composition, libreOfficePath, cancellationToken);

    /// <summary>Exports Atelier's document model as a binary Word 97–2003 file.</summary>
    public static Task<WordExportResult> ToDocAsync(AtelierDocument document, string libreOfficePath,
        CancellationToken cancellationToken = default) =>
        ExportDocAsync(document, libreOfficePath, cancellationToken);

    private static async Task<WordExportResult> ExportDocAsync(AtelierDocument document, string libreOfficePath,
        CancellationToken cancellationToken)
    {
        ArgumentException.ThrowIfNullOrEmpty(libreOfficePath);
        if (!Path.IsPathFullyQualified(libreOfficePath) || !File.Exists(libreOfficePath))
            throw new ArgumentException("Supply the absolute path to the LibreOffice executable.", nameof(libreOfficePath));
        cancellationToken.ThrowIfCancellationRequested();
        var docx = ToDocx(document);
        var directory = Directory.CreateTempSubdirectory("atelier-word-");
        try
        {
            string input = Path.Combine(directory.FullName, "document.docx");
            await File.WriteAllBytesAsync(input, docx.Bytes, cancellationToken).ConfigureAwait(false);
            var start = new ProcessStartInfo(libreOfficePath)
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
            };
            var profile = new Uri(Path.Combine(directory.FullName, "profile")).AbsoluteUri;
            foreach (string argument in new[] { $"-env:UserInstallation={profile}", "--headless", "--convert-to",
                "doc:MS Word 97", "--outdir", directory.FullName, input })
                start.ArgumentList.Add(argument);

            using var process = Process.Start(start) ?? throw new IOException("LibreOffice did not start.");
            // Drain both streams concurrently so a verbose converter cannot block on a full pipe.
            var output = process.StandardOutput.BaseStream.CopyToAsync(Stream.Null);
            var errors = process.StandardError.BaseStream.CopyToAsync(Stream.Null);
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            deadline.CancelAfter(TimeSpan.FromMinutes(2));
            try
            {
                await process.WaitForExitAsync(deadline.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                if (!process.HasExited)
                {
                    process.Kill(entireProcessTree: true);
                    await process.WaitForExitAsync().ConfigureAwait(false);
                }
                await Task.WhenAll(output, errors).ConfigureAwait(false);
                cancellationToken.ThrowIfCancellationRequested();
                throw new TimeoutException("LibreOffice did not finish exporting within two minutes.");
            }
            await Task.WhenAll(output, errors).ConfigureAwait(false);

            string result = Path.Combine(directory.FullName, "document.doc");
            if (process.ExitCode != 0 || !File.Exists(result))
                throw new IOException($"LibreOffice could not export the Word 97–2003 document (exit code {process.ExitCode}).");
            byte[] bytes = await File.ReadAllBytesAsync(result, cancellationToken).ConfigureAwait(false);
            if (!bytes.AsSpan().StartsWith(new byte[] { 0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1 }))
                throw new IOException("LibreOffice did not produce a binary Word document.");
            return new WordExportResult(bytes, [.. docx.Warnings,
                "Word 97–2003 conversion can change pagination and floating watermark appearance."]);
        }
        finally
        {
            directory.Delete(recursive: true);
        }
    }
}
