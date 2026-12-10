using System.Buffers.Binary;

namespace Atelier.Conversion;

/// <summary>Pixel size of a PNG or JPEG, read from its header without decoding it.</summary>
/// <param name="Width">Width in pixels.</param>
/// <param name="Height">Height in pixels.</param>
public readonly record struct PdfImageInfo(int Width, int Height)
{
    /// <summary>Reads the pixel size of PNG or JPEG bytes.</summary>
    /// <exception cref="ArgumentException">The bytes are not a PNG or JPEG with a readable size.</exception>
    public static PdfImageInfo Probe(ReadOnlySpan<byte> data) =>
        TryProbe(data, out var info) ? info : throw new ArgumentException("Supply a PNG or JPEG image.", nameof(data));

    /// <summary>Reads the pixel size of PNG or JPEG bytes, returning false for anything else.</summary>
    public static bool TryProbe(ReadOnlySpan<byte> data, out PdfImageInfo info)
    {
        info = default;
        ReadOnlySpan<byte> png = [0x89, (byte)'P', (byte)'N', (byte)'G', 0x0D, 0x0A, 0x1A, 0x0A];
        if (data.Length >= 24 && data.StartsWith(png) && data.Slice(12, 4).SequenceEqual("IHDR"u8))
            return Accept(BinaryPrimitives.ReadInt32BigEndian(data[16..]), BinaryPrimitives.ReadInt32BigEndian(data[20..]), out info);
        if (data.Length < 4 || data[0] != 0xFF || data[1] != 0xD8)
            return false;
        int at = 2;
        while (at + 4 <= data.Length)
        {
            if (data[at] != 0xFF) return false;
            byte marker = data[at + 1];
            if (marker == 0xFF) { at++; continue; }
            if (marker is 0xD8 or 0x01 or >= 0xD0 and <= 0xD7) { at += 2; continue; }
            if (marker is 0xD9 or 0xDA) return false; // no frame header before the image data
            int length = BinaryPrimitives.ReadUInt16BigEndian(data[(at + 2)..]);
            if (length < 2) return false;
            // Start-of-frame markers, except DHT (C4), JPG (C8) and DAC (CC).
            if (marker is >= 0xC0 and <= 0xCF and not 0xC4 and not 0xC8 and not 0xCC)
            {
                if (at + 9 > data.Length) return false;
                return Accept(BinaryPrimitives.ReadUInt16BigEndian(data[(at + 7)..]),
                    BinaryPrimitives.ReadUInt16BigEndian(data[(at + 5)..]), out info);
            }
            at += 2 + length;
        }
        return false;
    }

    internal static (double Horizontal, double Vertical)? ReadPngDpi(ReadOnlySpan<byte> data)
    {
        // A pHYs chunk with unit 1 gives pixels per metre. Unit 0 is only an aspect ratio.
        for (int at = 8; data.Length - at >= 12;)
        {
            uint length = BinaryPrimitives.ReadUInt32BigEndian(data[at..]);
            if (length > data.Length - at - 12)
                break;
            var kind = data.Slice(at + 4, 4);
            if (kind.SequenceEqual("IDAT"u8) || kind.SequenceEqual("IEND"u8))
                break;
            if (length == 9 && kind.SequenceEqual("pHYs"u8) && data[at + 16] == 1)
            {
                uint x = BinaryPrimitives.ReadUInt32BigEndian(data[(at + 8)..]);
                uint y = BinaryPrimitives.ReadUInt32BigEndian(data[(at + 12)..]);
                if (x > 0 && y > 0)
                    return (x * 0.0254, y * 0.0254);
                break;
            }
            at += checked((int)length) + 12;
        }
        return null;
    }

    private static bool Accept(int width, int height, out PdfImageInfo info)
    {
        info = new(width, height);
        return width > 0 && height > 0;
    }
}
