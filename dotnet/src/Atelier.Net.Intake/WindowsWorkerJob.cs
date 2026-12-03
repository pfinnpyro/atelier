using Microsoft.Win32.SafeHandles;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;

namespace Atelier.Intake;

[SupportedOSPlatform("windows")]
internal static class WindowsWorkerJob
{
    private const uint ActiveProcessLimit = 0x0008;
    private const uint ProcessMemoryLimit = 0x0100;
    private const uint KillOnClose = 0x2000;
    private const int ExtendedLimitInformation = 9;

    internal static SafeFileHandle Attach(Process worker)
    {
        var job = CreateJobObjectW(0, 0);
        if (job.IsInvalid)
        {
            job.Dispose();
            throw new IOException("Could not create the intake worker memory boundary.");
        }
        var limits = new ExtendedLimits
        {
            Basic = new BasicLimits
            {
                Flags = ActiveProcessLimit | ProcessMemoryLimit | KillOnClose,
                ActiveProcesses = 1,
            },
            ProcessMemory = 512 * 1024 * 1024,
        };
        if (!SetInformationJobObject(job, ExtendedLimitInformation, in limits, (uint)Marshal.SizeOf<ExtendedLimits>())
            || !AssignProcessToJobObject(job, worker.SafeHandle))
        {
            job.Dispose();
            throw new IOException("Could not enforce the intake worker memory boundary.");
        }
        return job;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BasicLimits
    {
        public long ProcessTime, JobTime;
        public uint Flags;
        public nuint MinimumWorkingSet, MaximumWorkingSet;
        public uint ActiveProcesses;
        public nuint Affinity;
        public uint PriorityClass, SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IoCounters
    {
        public ulong ReadOperations, WriteOperations, OtherOperations;
        public ulong ReadBytes, WriteBytes, OtherBytes;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ExtendedLimits
    {
        public BasicLimits Basic;
        public IoCounters Io;
        public nuint ProcessMemory, JobMemory, PeakProcessMemory, PeakJobMemory;
    }

    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern SafeFileHandle CreateJobObjectW(nint attributes, nint name);

    [DllImport("kernel32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetInformationJobObject(SafeFileHandle job, int informationClass, in ExtendedLimits limits, uint size);

    [DllImport("kernel32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AssignProcessToJobObject(SafeFileHandle job, SafeProcessHandle process);
}
