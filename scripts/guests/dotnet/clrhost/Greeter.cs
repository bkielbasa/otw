using System;

// Called by a native host through ICLRRuntimeHost::ExecuteInDefaultAppDomain,
// which takes `static int Method(string)`.
public static class Greeter {
    public static int Run(string from) {
        Console.WriteLine("Hello from " + from + " on .NET Framework " + Environment.Version + ", " + (IntPtr.Size * 8) + "-bit");
        return 7;
    }
}
