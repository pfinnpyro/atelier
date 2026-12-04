using System.Diagnostics;
using System.Buffers.Binary;
using System.Globalization;
using System.Text;
using System.Text.Json;
using Atelier.Drawing;

namespace Atelier.Intake;

/// <summary>The PDF and non-sensitive counts from an isolated Office conversion.</summary>
/// <param name="Bytes">Converted PDF bytes.</param>
/// <param name="PageCount">Number of pages.</param>
/// <param name="WarningCount">Number of converter warnings. Their text stays out of intake responses.</param>
public sealed record PdfIntakeConversion(byte[] Bytes, int PageCount, int WarningCount);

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
        var output = await RunAsync(pdf, "intake", pageIndex, PngLimit, cancellationToken).ConfigureAwait(false);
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

    /// <summary>Edits and saves a review entirely in the bounded worker. The result is returned only on success.</summary>
    /// <remarks>The 32 MiB input cap includes the source, drawing instructions and optional manifest.</remarks>
    public async Task<byte[]> ApplyReviewAsync(ReadOnlyMemory<byte> source, PdfReviewPage[] pages,
        ReadOnlyMemory<byte> manifest = default, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(pages);
        cancellationToken.ThrowIfCancellationRequested();
        if (source.IsEmpty || 12L + source.Length + manifest.Length > InputLimit)
            throw new ArgumentOutOfRangeException(nameof(source), "Review input exceeds the worker limit.");
        byte[] commands = DrawingJson.Encode(pages);
        long length = 12L + source.Length + commands.Length + manifest.Length;
        if (length > InputLimit)
            throw new ArgumentOutOfRangeException(nameof(pages), "Review input exceeds the worker limit.");
        var packet = new byte[(int)length];
        BinaryPrimitives.WriteInt32LittleEndian(packet, source.Length);
        BinaryPrimitives.WriteInt32LittleEndian(packet.AsSpan(4), commands.Length);
        BinaryPrimitives.WriteInt32LittleEndian(packet.AsSpan(8), manifest.Length);
        source.CopyTo(packet.AsMemory(12));
        commands.CopyTo(packet, 12 + source.Length);
        manifest.CopyTo(packet.AsMemory(12 + source.Length + commands.Length));
        var result = await RunAsync(packet, "intake-review", null, InputLimit, cancellationToken).ConfigureAwait(false);
        if (!result.AsSpan().StartsWith("%PDF-"u8))
            throw new InvalidDataException("Invalid intake review output.");
        return result;
    }

    /// <summary>Reads displayed page sizes for positioning review drawings without opening the PDF in-process.</summary>
    public async Task<IReadOnlyList<PdfReviewGeometry>> InspectReviewPagesAsync(ReadOnlyMemory<byte> pdf,
        CancellationToken cancellationToken = default)
    {
        var bytes = await RunAsync(pdf, "intake-geometry", null, 512 * 1024, cancellationToken).ConfigureAwait(false);
        var pages = JsonSerializer.Deserialize(bytes, DrawingJson.Default.PdfReviewGeometryArray);
        if (pages is null || pages.Length is < 1 or > 2000)
            throw new InvalidDataException("Invalid intake review page geometry.");
        for (int index = 0; index < pages.Length; index++)
        {
            var page = pages[index];
            if (page is null || page.Page != index || !double.IsFinite(page.Width) || !double.IsFinite(page.Height)
                || page.Width <= 0 || page.Height <= 0)
                throw new InvalidDataException("Invalid intake review page geometry.");
        }
        return pages;
    }

    private async Task<byte[]> RunAsync(ReadOnlyMemory<byte> pdf, string command, int? page, int outputLimit, CancellationToken cancellationToken)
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
                return await RunWorkerAsync(pdf, command, page, outputLimit, token).ConfigureAwait(false);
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

    private async Task<byte[]> RunWorkerAsync(ReadOnlyMemory<byte> pdf, string command, int? page, int limit, CancellationToken token)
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
        if (page is int index)
            start.ArgumentList.Add(index.ToString(CultureInfo.InvariantCulture));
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
