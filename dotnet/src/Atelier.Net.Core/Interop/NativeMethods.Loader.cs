using System.Reflection;
using System.Runtime.InteropServices;

namespace Atelier.Interop;

internal static unsafe partial class NativeMethods
{
    private const uint ExpectedAbi = 1;

    static NativeMethods()
    {
        NativeLibrary.SetDllImportResolver(typeof(NativeMethods).Assembly, Resolve);
        uint abi = atelier_abi_version();
        if (abi != ExpectedAbi)
            throw new BadImageFormatException($"Atelier native ABI {abi} does not match managed ABI {ExpectedAbi}.");
    }

    private static nint Resolve(string name, Assembly assembly, DllImportSearchPath? searchPath)
    {
        if (name != "atelier")
            return 0;
        var (os, file) = OperatingSystem.IsWindows() ? ("win", "atelier.dll")
            : OperatingSystem.IsLinux() ? ("linux", "libatelier.so")
            : OperatingSystem.IsMacOS() ? ("osx", "libatelier.dylib")
            : throw new PlatformNotSupportedException("No Atelier native library is defined for this OS.");
        var rid = $"{os}-{RuntimeInformation.ProcessArchitecture.ToString().ToLowerInvariant()}";
        var root = AppContext.BaseDirectory;
        var packaged = Path.Combine(root, "runtimes", rid, "native", file);
        var adjacent = Path.Combine(root, file);
        return NativeLibrary.Load(File.Exists(packaged) ? packaged : adjacent);
    }
}
