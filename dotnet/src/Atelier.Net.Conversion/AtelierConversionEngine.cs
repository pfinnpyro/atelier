namespace Atelier.Conversion;

/// <summary>Routes document conversions through <see cref="AtelierDocument"/>.</summary>
public sealed class AtelierConversionEngine
{
    private readonly Dictionary<string, FormatRoutes> formats = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>The built-in format contracts.</summary>
    public static AtelierConversionEngine Default { get; } = new();

    /// <summary>
    /// Creates a registry with Atelier's built-in format contracts. An additional contract may supply or
    /// replace a direction for a built-in extension. Additional contracts must not overlap in the same direction.
    /// </summary>
    public AtelierConversionEngine(IEnumerable<IAtelierFormatContract>? additionalContracts = null)
    {
        foreach (var contract in BuiltInFormatContracts.All)
            Register(contract);

        var registered = new Dictionary<string, AtelierFormatCapabilities>(StringComparer.OrdinalIgnoreCase);
        foreach (var contract in additionalContracts ?? [])
        {
            ArgumentNullException.ThrowIfNull(contract);
            string extension = Normalize(contract.Extension);
            var capabilities = contract.Capabilities;
            var previous = registered.GetValueOrDefault(extension);
            if ((previous & capabilities) != 0)
                throw new ArgumentException($"More than one supplied contract handles the same direction for '{extension}'.",
                    nameof(additionalContracts));
            Register(contract);
            registered[extension] = previous | capabilities;
        }
    }

    /// <summary>Returns the registered directions for a file extension.</summary>
    public AtelierFormatCapabilities GetCapabilities(string extension)
    {
        var routes = formats.GetValueOrDefault(Normalize(extension));
        return (routes.Importer is null ? AtelierFormatCapabilities.None : AtelierFormatCapabilities.Import)
            | (routes.Exporter is null ? AtelierFormatCapabilities.None : AtelierFormatCapabilities.Export);
    }

    /// <summary>Imports source bytes using the specified format contract.</summary>
    public AtelierImportResult Import(string extension, ReadOnlyMemory<byte> source) =>
        GetImporter(extension).Import(source);

    /// <summary>Exports the supplied model using the specified format contract.</summary>
    public AtelierExportResult Export(string extension, AtelierDocument document)
    {
        ArgumentNullException.ThrowIfNull(document);
        return GetExporter(extension).Export(document);
    }

    /// <summary>Imports into the shared document model, then exports. Warnings from both stages are returned in order.</summary>
    public AtelierExportResult Convert(string sourceExtension, ReadOnlyMemory<byte> source, string targetExtension)
    {
        var importer = GetImporter(sourceExtension);
        var exporter = GetExporter(targetExtension);
        var imported = importer.Import(source);
        var exported = exporter.Export(imported.Document);
        return imported.Warnings.Count == 0 ? exported
            : exported with { Warnings = [.. imported.Warnings, .. exported.Warnings] };
    }

    private IAtelierFormatContract GetImporter(string extension) =>
        formats.GetValueOrDefault(Normalize(extension)).Importer
        ?? throw new NotSupportedException($"No Atelier import contract is registered for '{extension}'.");

    private IAtelierFormatContract GetExporter(string extension) =>
        formats.GetValueOrDefault(Normalize(extension)).Exporter
        ?? throw new NotSupportedException($"No Atelier export contract is registered for '{extension}'.");

    private void Register(IAtelierFormatContract contract)
    {
        const AtelierFormatCapabilities both = AtelierFormatCapabilities.Import | AtelierFormatCapabilities.Export;
        string extension = Normalize(contract.Extension);
        var capabilities = contract.Capabilities;
        if (capabilities == AtelierFormatCapabilities.None || (capabilities & ~both) != 0)
            throw new ArgumentException($"The '{extension}' contract must declare valid conversion directions.");

        var previous = formats.GetValueOrDefault(extension);
        formats[extension] = new FormatRoutes(
            capabilities.HasFlag(AtelierFormatCapabilities.Import) ? contract : previous.Importer,
            capabilities.HasFlag(AtelierFormatCapabilities.Export) ? contract : previous.Exporter);
    }

    private static string Normalize(string extension)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(extension);
        string key = extension.Trim().TrimStart('.');
        if (key.Length == 0 || key.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not ('-' or '_')))
            throw new ArgumentException("Supply a file extension such as 'docx'.", nameof(extension));
        return key;
    }

    private readonly record struct FormatRoutes(IAtelierFormatContract? Importer, IAtelierFormatContract? Exporter);
}
