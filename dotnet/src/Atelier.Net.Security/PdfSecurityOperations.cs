using Atelier.Interop;
using System.Security.Cryptography;
using System.Text;

namespace Atelier.Security;

/// <summary>Opens password-protected PDFs and exports copies with different security.</summary>
public static unsafe class PdfSecurity
{
    /// <summary>Opens a password-protected PDF from a file.</summary>
    public static PdfDocument Open(string path, string password) => Open(File.ReadAllBytes(path), password);

    /// <summary>Opens a password-protected PDF from the current stream position.</summary>
    public static PdfDocument Open(Stream stream, string password)
    {
        ArgumentNullException.ThrowIfNull(stream);
        using var copy = new MemoryStream();
        stream.CopyTo(copy);
        return Open(copy.GetBuffer().AsSpan(0, checked((int)copy.Length)), password);
    }

    /// <summary>Opens a PDF using UTF-8, with a Latin-1 retry for older PDF security handlers.</summary>
    public static PdfDocument Open(ReadOnlySpan<byte> data, string password)
    {
        ArgumentNullException.ThrowIfNull(password);
        var bytes = Encoding.UTF8.GetBytes(password);
        try
        {
            return Open(data, bytes);
        }
        catch (AtelierException e) when (e.Error == AtelierError.Encrypted &&
            password.Any(c => c > 127) && password.All(c => c <= 255))
        {
            var legacy = Encoding.Latin1.GetBytes(password);
            try { return Open(data, legacy); }
            finally { CryptographicOperations.ZeroMemory(legacy); }
        }
        finally
        {
            CryptographicOperations.ZeroMemory(bytes);
        }
    }

    /// <summary>Opens a PDF with the exact password bytes specified by its security handler.</summary>
    public static PdfDocument Open(ReadOnlySpan<byte> data, ReadOnlySpan<byte> password)
    {
        AtelierDocument* doc = null;
        AtelierStatus status;
        fixed (byte* p = data)
        fixed (byte* key = password)
        {
            // A non-null pointer even for an empty span, so the engine reports
            // "not a PDF" rather than a null argument.
            byte empty = 0;
            status = NativeMethods.atelier_document_open_with_password(
                p == null ? &empty : p, (nuint)data.Length, key, (nuint)password.Length, &doc);
        }
        return PdfDocument.TakeDocument(status, doc);
    }

    /// <summary>Exports a copy without password encryption.</summary>
    public static byte[] ExportUnencrypted(this PdfDocument document) => ExportCore(document, 1, null, null, PdfPermissions.All);

    /// <summary>
    /// Exports a fresh AES-256 copy. An empty opening password lets the file open without prompting.
    /// Use printable ASCII passwords and a distinct owner password when restricting permissions.
    /// </summary>
    public static byte[] ExportEncrypted(this PdfDocument document, string openingPassword, string ownerPassword, PdfPermissions permissions = PdfPermissions.All)
    {
        ArgumentNullException.ThrowIfNull(openingPassword);
        ArgumentNullException.ThrowIfNull(ownerPassword);
        return ExportCore(document, 2, openingPassword, ownerPassword, permissions);
    }

    private static byte[] ExportCore(PdfDocument document, int mode, string? openingPassword, string? ownerPassword, PdfPermissions permissions)
    {
        ArgumentNullException.ThrowIfNull(document);
        using var doc = document.Acquire();
        var user = openingPassword is null ? Array.Empty<byte>() : Encoding.UTF8.GetBytes(openingPassword);
        var owner = ownerPassword is null ? Array.Empty<byte>() : Encoding.UTF8.GetBytes(ownerPassword);
        try
        {
            fixed (byte* u = user)
            fixed (byte* o = owner)
            {
                AtelierBytes bytes = default;
                var status = NativeMethods.atelier_document_export(doc.Ptr, mode, u, (nuint)user.Length,
                    o, (nuint)owner.Length, (int)permissions, &bytes);
                return Native.TakeBytes(status, bytes);
            }
        }
        finally
        {
            CryptographicOperations.ZeroMemory(user);
            CryptographicOperations.ZeroMemory(owner);
        }
    }

    /// <summary>Reads the password access level and the permissions granted to users.</summary>
    public static (PdfPasswordAccess Access, PdfPermissions Permissions) GetSecurity(this PdfDocument document)
    {
        ArgumentNullException.ThrowIfNull(document);
        using var doc = document.Acquire();
        byte access = 0;
        int permissions = 0;
        Native.Check(NativeMethods.atelier_document_security(doc.Ptr, &access, &permissions));
        return ((PdfPasswordAccess)access, (PdfPermissions)permissions & PdfPermissions.All);
    }
}
