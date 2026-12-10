using Atelier.Interop;

namespace Atelier.Rendering;

/// <summary>Renders PDF pages to bitmaps and caller-owned buffers.</summary>
public static unsafe class PdfRendering
{
    /// <summary>The bitmap size, in pixels, that rendering at <paramref name="dpi"/> produces.</summary>
    /// <exception cref="AtelierException">The DPI is out of range or the bitmap would be too large.</exception>
    public static (int Width, int Height) GetPixelSize(this PdfPage page, double dpi)
    {
        uint w = 0, h = 0;
        using (var doc = page.Document.Acquire())
        {
            Native.Check(NativeMethods.atelier_page_pixel_size(doc.Ptr, (uint)page.Index, dpi / 72.0, &w, &h));
        }
        return ((int)w, (int)h);
    }

    /// <summary>Renders the page to a new pixel array.</summary>
    /// <exception cref="AtelierException">The engine could not render the page.</exception>
    public static RenderedPage Render(this PdfPage page, RenderOptions? options = null)
    {
        options ??= RenderOptions.Default;
        var (width, height) = page.GetPixelSize(options.Dpi);
        int stride = width * 4;
        byte[] pixels = GC.AllocateUninitializedArray<byte>(checked(stride * height));
        page.RenderInto(pixels, stride, options);
        return new RenderedPage(width, height, stride, options.Format, pixels);
    }

    /// <summary>Renders a page to browser-ready PNG bytes with a straight ARGB background.</summary>
    public static byte[] RenderPng(this PdfPage page, double dpi = 96, uint backgroundArgb = 0xFFFFFFFF)
    {
        using var doc = page.Document.Acquire();
        AtelierBytes png = default;
        var status = NativeMethods.atelier_render_page_png(doc.Ptr, (uint)page.Index, dpi / 72.0, backgroundArgb, &png);
        return Native.TakeBytes(status, png);
    }

    /// <summary>
    /// Renders the page into an existing buffer, such as a pooled array. The
    /// buffer must hold <c>stride * height</c> bytes for the size from
    /// <c>GetPixelSize</c>, and <paramref name="stride"/> must be at
    /// least <c>width * 4</c>. Bytes past each row's pixels are left alone.
    /// </summary>
    /// <exception cref="AtelierException">The buffer is too small or the engine could not render the page.</exception>
    public static void RenderInto(this PdfPage page, Span<byte> buffer, int stride, RenderOptions? options = null)
    {
        fixed (byte* p = buffer)
        {
            page.RenderInto((IntPtr)p, buffer.Length, stride, options);
        }
    }

    /// <summary>
    /// Renders the page into native memory, such as WPF's
    /// <c>WriteableBitmap.BackBuffer</c> (with <c>Format = Bgra8Premultiplied</c>
    /// and <c>stride = BackBufferStride</c>).
    /// </summary>
    /// <exception cref="AtelierException">The buffer is too small or the engine could not render the page.</exception>
    public static void RenderInto(this PdfPage page, IntPtr buffer, int length, int stride, RenderOptions? options = null)
    {
        options ??= RenderOptions.Default;
        ArgumentOutOfRangeException.ThrowIfNegative(length);
        ArgumentOutOfRangeException.ThrowIfNegative(stride);
        using var doc = page.Document.Acquire();
        Native.Check(NativeMethods.atelier_render_page(
            doc.Ptr,
            (uint)page.Index,
            options.Scale,
            options.BackgroundArgb,
            (int)options.Format,
            (byte*)buffer,
            (nuint)stride,
            (nuint)length));
    }
}
