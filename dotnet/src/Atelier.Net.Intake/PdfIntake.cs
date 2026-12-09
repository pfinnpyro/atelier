using System.Diagnostics;
using System.Buffers.Binary;
using System.Globalization;
using System.Text;

namespace Atelier.Intake;

/// <summary>The PDF and non-sensitive counts from an isolated Office conversion.</summary>
/// <param name="Bytes">Converted PDF bytes.</param>
/// <param name="PageCount">Number of pages.</param>
/// <param name="WarningCount">Number of converter warnings. Their text stays out of intake responses.</param>
public sealed record PdfIntakeConversion(byte[] Bytes, int PageCount, int WarningCount);

/// <summary>A PDF produced from an upload by the worker.</summary>
/// <param name="Bytes">The new PDF.</param>
/// <param name="PageCount">Number of pages.</param>
public sealed record PdfIntakeDocument(byte[] Bytes, int PageCount);

/// <summary>
/// A one-page PDF, such as a composed review stamp with wrapped text, a box and transparency, drawn into an
/// upload's page content. Bounds are fractions of the page from its top left.
/// </summary>
/// <param name="PageIndex">Zero-based page of the upload.</param>
/// <param name="X">Left edge as a fraction of the page width.</param>
/// <param name="Y">Top edge as a fraction of the page height.</param>
/// <param name="Width">Width as a fraction of the page width.</param>
/// <param name="Height">Height as a fraction of the page height.</param>
/// <param name="Tile">The one-page PDF to draw, scaled to the bounds.</param>
public sealed record PdfIntakeStamp(int PageIndex, double X, double Y, double Width, double Height, ReadOnlyMemory<byte> Tile)
{
    /// <summary>Opacity from 0 to 1 applied to the whole tile.</summary>
    public double Opacity { get; init; } = 1;

    /// <summary>Draw over the page content rather than under it.</summary>
    public bool Foreground { get; init; } = true;
}

/// <summary>Inspects and renders uploads in a separate Atelier CLI process.</summary>
/// <remarks>Use a trusted CLI path. The host controls the worker's OS permissions and memory quota.</remarks>
public sealed class PdfIntake
{
    private const int InputLimit = 32 * 1024 * 1024;
    private const int PngLimit = 17 * 1024 * 1024;
    private readonly string _workerPath;
    private readonly TimeSpan _timeout;
    private readonly SemaphoreSlim _slots;

    /// <summary>Creates an intake client with a worker deadline and per-client concurrency limit.</summary>
    public PdfIntake(string workerPath, TimeSpan? timeout = null, int maxConcurrentWorkers = 2)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(workerPath);
        if (!Path.IsPathFullyQualified(workerPath))
            throw new ArgumentException("Use an absolute path to the trusted Atelier CLI.", nameof(workerPath));
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(maxConcurrentWorkers);
        _timeout = timeout ?? TimeSpan.FromSeconds(15);
        if (_timeout <= TimeSpan.Zero || _timeout > TimeSpan.FromMinutes(2))
            throw new ArgumentOutOfRangeException(nameof(timeout));
        _workerPath = workerPath;
        _slots = new SemaphoreSlim(maxConcurrentWorkers, maxConcurrentWorkers);
    }

    /// <summary>Checks an upload and returns the page count without opening it in this process.</summary>
    public async Task<int> InspectAsync(ReadOnlyMemory<byte> pdf, CancellationToken cancellationToken = default)
    {
        var output = await RunAsync(pdf, "intake", null, 32, cancellationToken).ConfigureAwait(false);
        if (!int.TryParse(Encoding.ASCII.GetString(output), NumberStyles.Integer, CultureInfo.InvariantCulture, out int pages)
            || pages is < 1 or > 2000)
            throw new InvalidDataException("Invalid intake worker page count.");
        return pages;
    }

    /// <summary>Renders a zero-based page at 72 dpi in the worker and returns PNG bytes.</summary>
    public async Task<byte[]> RenderAsync(ReadOnlyMemory<byte> pdf, int pageIndex, CancellationToken cancellationToken = default)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(pageIndex);
        var output = await RunAsync(pdf, "intake", pageIndex.ToString(CultureInfo.InvariantCulture), PngLimit, cancellationToken).ConfigureAwait(false);
        if (!output.AsSpan().StartsWith(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }))
            throw new InvalidDataException("Invalid intake worker PNG.");
        return output;
    }

    /// <summary>Converts Office bytes in the bounded worker. Hyperlinks are omitted from its PDF output.</summary>
    public async Task<PdfIntakeConversion> ConvertWordAsync(ReadOnlyMemory<byte> document, CancellationToken cancellationToken = default)
    {
        var result = await RunAsync(document, "intake-word", null, InputLimit + 8, cancellationToken).ConfigureAwait(false);
        if (result.Length < 13 || !result.AsSpan(8).StartsWith("%PDF-"u8))
            throw new InvalidDataException("Invalid intake conversion output.");
        int pages = BinaryPrimitives.ReadInt32LittleEndian(result);
        int warnings = BinaryPrimitives.ReadInt32LittleEndian(result.AsSpan(4));
        if (pages is < 1 or > 2000 || warnings < 0)
            throw new InvalidDataException("Invalid intake conversion counts.");
        return new PdfIntakeConversion(result[8..], pages, warnings);
    }

    /// <summary>
    /// Draws stamp tiles into the upload's page content and appends <paramref name="append"/>'s pages, such as a
    /// review manifest, all in the worker. Rotated pages are refused. The result keeps the upload's original bytes
    /// and adds the changes after them.
    /// </summary>
    public async Task<PdfIntakeDocument> StampAsync(ReadOnlyMemory<byte> pdf, IReadOnlyList<PdfIntakeStamp> stamps,
        ReadOnlyMemory<byte> append = default, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(stamps);
        if (stamps.Count > 2000)
            throw new ArgumentOutOfRangeException(nameof(stamps), "Supply at most 2,000 stamps.");
        using var frame = new MemoryStream();
        using (var w = new BinaryWriter(frame, Encoding.UTF8, leaveOpen: true))
        {
            w.Write((uint)stamps.Count);
            foreach (var s in stamps)
            {
                ArgumentOutOfRangeException.ThrowIfNegative(s.PageIndex);
                if (s.Tile.IsEmpty)
                    throw new ArgumentException("Each stamp needs a one-page tile PDF.", nameof(stamps));
                w.Write((uint)s.PageIndex);
                w.Write(s.X); w.Write(s.Y); w.Write(s.Width); w.Write(s.Height);
                w.Write(s.Opacity);
                w.Write(s.Foreground ? (byte)1 : (byte)0);
                w.Write((uint)s.Tile.Length);
                w.Write(s.Tile.Span);
            }
            w.Write((uint)append.Length);
            w.Write(append.Span);
            w.Write(pdf.Span);
        }
        return Document(await RunAsync(frame.ToArray(), "intake-stamp", null, OutputLimit, cancellationToken).ConfigureAwait(false));
    }

    /// <summary>
    /// Copies zero-based pages of an upload, in the order given, into a new PDF holding only what they use.
    /// Pass null for every page.
    /// </summary>
    public async Task<PdfIntakeDocument> ImportPagesAsync(ReadOnlyMemory<byte> pdf, IReadOnlyList<int>? pages = null,
        CancellationToken cancellationToken = default)
    {
        string list = "all";
        if (pages is not null)
        {
            if (pages.Count is 0 or > 2000 || pages.Any(p => p < 0))
                throw new ArgumentOutOfRangeException(nameof(pages), "Supply 1 to 2,000 zero-based page indices.");
            list = string.Join(',', pages.Select(p => p.ToString(CultureInfo.InvariantCulture)));
        }
        return Document(await RunAsync(pdf, "intake-import", list, OutputLimit, cancellationToken).ConfigureAwait(false));
    }

    private const int OutputLimit = 64 * 1024 * 1024 + 4;

    private static PdfIntakeDocument Document(byte[] result)
    {
        if (result.Length < 9 || !result.AsSpan(4).StartsWith("%PDF-"u8))
            throw new InvalidDataException("Invalid intake worker PDF.");
        int pages = BinaryPrimitives.ReadInt32LittleEndian(result);
        if (pages is < 1 or > 4000)
            throw new InvalidDataException("Invalid intake worker page count.");
        return new PdfIntakeDocument(result[4..], pages);
    }

    private async Task<byte[]> RunAsync(ReadOnlyMemory<byte> pdf, string command, string? argument, int outputLimit, CancellationToken cancellationToken)
    {
        if (pdf.IsEmpty || pdf.Length > InputLimit)
            throw new ArgumentOutOfRangeException(nameof(pdf), "Intake accepts 1 byte through 32 MiB.");
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(_timeout);
        var token = deadline.Token;
        try
        {
            await _slots.WaitAsync(token).ConfigureAwait(false);
            try
            {
                return await RunWorkerAsync(pdf, command, argument, outputLimit, token).ConfigureAwait(false);
            }
            finally
            {
                _slots.Release();
            }
        }
        catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
        {
            throw new TimeoutException("The Atelier intake deadline expired.");
        }
    }

    private async Task<byte[]> RunWorkerAsync(ReadOnlyMemory<byte> pdf, string command, string? argument, int limit, CancellationToken token)
    {
        var start = new ProcessStartInfo(_workerPath)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        start.ArgumentList.Add(command);
        if (argument is not null)
            start.ArgumentList.Add(argument);
        using var process = StartWorker(start);
        try
        {
            // The worker receives no upload bytes until its Windows Job Object is in place.
            using var job = OperatingSystem.IsWindows() ? WindowsWorkerJob.Attach(process) : null;
            Task input = SendAsync(process.StandardInput.BaseStream, pdf, token);
            Task<byte[]> output = ReadBoundedAsync(process.StandardOutput.BaseStream, limit, token);
            Task<byte[]> error = ReadBoundedAsync(process.StandardError.BaseStream, 4096, token);
            var pending = new List<Task> { input, output, error, process.WaitForExitAsync(token) };
            while (pending.Count > 0)
            {
                var finished = await Task.WhenAny(pending).WaitAsync(token).ConfigureAwait(false);
                await finished.ConfigureAwait(false);
                pending.Remove(finished);
            }
            if (process.ExitCode != 0)
            {
                string diagnostic = Encoding.UTF8.GetString(await error.ConfigureAwait(false)).Trim();
                throw new InvalidDataException(diagnostic switch
                {
                    "error: intake refuses encrypted PDFs" => "The intake worker refuses encrypted PDFs.",
                    "error: intake refuses OpenPGP-protected PDFs" => "The intake worker refuses OpenPGP-protected PDFs.",
                    "error: intake refuses rotated pages" => "The intake worker refuses to stamp rotated pages.",
                    _ => "The intake worker could not process the uploaded PDF.",
                });
            }
            return await output.ConfigureAwait(false);
        }
        finally
        {
            if (!process.HasExited)
            {
                try { process.Kill(entireProcessTree: true); }
                catch (InvalidOperationException) when (process.HasExited) { }
            }
        }
    }

    private static Process StartWorker(ProcessStartInfo start)
    {
        try
        {
            return Process.Start(start) ?? throw new IOException("Could not start the Atelier intake worker.");
        }
        catch (System.ComponentModel.Win32Exception)
        {
            throw new IOException("Could not start the Atelier intake worker.");
        }
    }

    private static async Task SendAsync(Stream destination, ReadOnlyMemory<byte> data, CancellationToken token)
    {
        using (destination)
            await destination.WriteAsync(data, token).ConfigureAwait(false);
    }

    private static async Task<byte[]> ReadBoundedAsync(Stream source, int limit, CancellationToken token)
    {
        using var output = new MemoryStream();
        var buffer = new byte[Math.Min(8192, limit + 1)];
        while (true)
        {
            int count = await source.ReadAsync(buffer, token).ConfigureAwait(false);
            if (count == 0)
                return output.ToArray();
            if (output.Length + count > limit)
                throw new InvalidDataException("The intake worker output exceeded its limit.");
            output.Write(buffer, 0, count);
        }
    }
}
