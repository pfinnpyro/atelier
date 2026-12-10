using Atelier.Rendering;

namespace Atelier.Conversion;

internal static class BuiltInFormatContracts
{
    private const string PngMediaType = "image/png";
    private const double ImageDpi = 96;

    internal static IAtelierFormatContract[] All =>
    [
        new Contract("json", bytes => new(AtelierDocumentFormat.FromJson(bytes.Span), []),
            document => new(AtelierDocumentFormat.ToJson(document), "application/json", [])),
        new Contract("xml", ImportXml, document => new(AtelierDocumentFormat.ToXml(document), "application/xml", [])),
        new Contract("pdf", null, ExportPdf),
        new Contract("docx", null, ExportDocx),
        new Contract("png", ImportPng, ExportPng),
    ];

    private static AtelierImportResult ImportXml(ReadOnlyMemory<byte> bytes)
    {
        using var stream = new MemoryStream(bytes.ToArray(), writable: false);
        return new(AtelierDocumentFormat.FromXml(stream), []);
    }

    private static AtelierExportResult ExportPdf(AtelierDocument document)
    {
        var result = document.ToPdf();
        return new(result.Bytes, "application/pdf", result.Warnings);
    }

    private static AtelierExportResult ExportDocx(AtelierDocument document)
    {
        var result = document.ToDocx();
        return new(result.Bytes, "application/vnd.openxmlformats-officedocument.wordprocessingml.document", result.Warnings);
    }

    private static AtelierImportResult ImportPng(ReadOnlyMemory<byte> source)
    {
        ReadOnlySpan<byte> signature = [0x89, (byte)'P', (byte)'N', (byte)'G', 0x0D, 0x0A, 0x1A, 0x0A];
        if (!source.Span.StartsWith(signature) || !PdfImageInfo.TryProbe(source.Span, out var size))
            throw new InvalidDataException("The input does not have a valid PNG header.");

        // Keep the image's aspect ratio and reserve one point around it so the
        // canvas fits before the end of the page's text flow.
        var dpi = PdfImageInfo.ReadPngDpi(source.Span) ?? (ImageDpi, ImageDpi);
        double naturalWidth = size.Width * 72 / dpi.Horizontal;
        double naturalHeight = size.Height * 72 / dpi.Vertical;
        double scale = Math.Min(1, 1582 / Math.Max(naturalWidth, naturalHeight));
        double imageWidth = naturalWidth * scale, imageHeight = naturalHeight * scale;
        double pageWidth = Math.Max(36, imageWidth + 2), pageHeight = Math.Max(36, imageHeight + 2);
        var document = new AtelierDocument
        {
            FontSize = 1,
            Margins = new(0),
            Sections =
            [
                new()
                {
                    Width = pageWidth, Height = pageHeight,
                    Blocks =
                    [
                        new PdfCanvas
                        {
                            Width = pageWidth, Height = pageHeight - 1,
                            Operations =
                            [
                                new PdfCanvasImage
                                {
                                    Data = source.ToArray(), Width = imageWidth, Height = imageHeight,
                                    X = (pageWidth - imageWidth) / 2, Y = (pageHeight - imageHeight) / 2,
                                },
                            ],
                        },
                    ],
                },
            ],
        };
        return new(document, []);
    }

    private static AtelierExportResult ExportPng(AtelierDocument document)
    {
        var result = document.ToPdf();
        if (result.PageCount != 1)
            throw new NotSupportedException("A PNG export requires a single-page Atelier document.");
        using var pdf = result.OpenPdf();
        return new(pdf.GetPage(0).RenderPng(dpi: ImageDpi, backgroundArgb: 0), PngMediaType, result.Warnings);
    }

    private sealed class Contract(
        string extension,
        Func<ReadOnlyMemory<byte>, AtelierImportResult>? import,
        Func<AtelierDocument, AtelierExportResult> export) : IAtelierFormatContract
    {
        public string Extension => extension;
        public AtelierFormatCapabilities Capabilities => AtelierFormatCapabilities.Export
            | (import is null ? AtelierFormatCapabilities.None : AtelierFormatCapabilities.Import);
        public AtelierImportResult Import(ReadOnlyMemory<byte> source) =>
            (import ?? throw new NotSupportedException($"The '{extension}' contract does not support import."))(source);
        public AtelierExportResult Export(AtelierDocument document) => export(document);
    }
}
