using System.Runtime.Serialization.Json;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Xml;

namespace Atelier.Conversion;

/// <summary>Reads and writes the versioned Atelier document source, including layout and embedded assets.</summary>
public static class AtelierDocumentFormat
{
    /// <summary>The source format version written by this package.</summary>
    public const int Version = 1;

    /// <summary>Writes the document source as UTF-8 JSON.</summary>
    public static byte[] ToJson(AtelierDocument document)
    {
        ArgumentNullException.ThrowIfNull(document);
        return JsonSerializer.SerializeToUtf8Bytes(
            new AtelierDocumentFile(Version, document), ConversionJsonContext.Default.AtelierDocumentFile);
    }

    /// <summary>Reads an Atelier source document from UTF-8 JSON.</summary>
    public static AtelierDocument FromJson(ReadOnlySpan<byte> utf8Json)
    {
        var file = JsonSerializer.Deserialize(utf8Json, ConversionJsonContext.Default.AtelierDocumentFile);
        if (file?.SchemaVersion != Version || file.Document is null)
            throw new InvalidDataException("Expected an Atelier document with schemaVersion 1.");
        return file.Document;
    }

    /// <summary>Writes UTF-8 XML using the standard JSON-to-XML mapping for Atelier's versioned source.</summary>
    public static byte[] ToXml(AtelierDocument document)
    {
        using var reader = JsonReaderWriterFactory.CreateJsonReader(ToJson(document), XmlDictionaryReaderQuotas.Max);
        using var output = new MemoryStream();
        using (var writer = XmlWriter.Create(output, new XmlWriterSettings
        {
            Encoding = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false),
            NewLineHandling = NewLineHandling.Entitize,
        }))
        {
            reader.MoveToContent();
            writer.WriteNode(reader, defattr: false);
        }
        return output.ToArray();
    }

    /// <summary>Reads an Atelier source document from its XML representation.</summary>
    public static AtelierDocument FromXml(Stream xml)
    {
        ArgumentNullException.ThrowIfNull(xml);
        using var reader = XmlReader.Create(xml, new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit });
        using var output = new MemoryStream();
        using (var writer = JsonReaderWriterFactory.CreateJsonWriter(output, Encoding.UTF8, ownsStream: false))
        {
            reader.MoveToContent();
            writer.WriteNode(reader, defattr: false);
            // Read through the end to reject trailing content in the XML file.
            reader.MoveToContent();
        }
        return FromJson(output.GetBuffer().AsSpan(0, checked((int)output.Length)));
    }
}

internal sealed record AtelierDocumentFile(
    [property: JsonRequired] int SchemaVersion,
    [property: JsonRequired] AtelierDocument Document);
