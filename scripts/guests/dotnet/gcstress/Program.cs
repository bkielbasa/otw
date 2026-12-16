// OtwGcStress: GC heap integrity under threads that run at once (#468).
//
// Each thread keeps a table of nodes (they grow old: generation 2) and
// keeps replacing entries and the leaves they point to with new objects
// (young: the GC must find them through the old objects' cards), calling
// the system between allocations (a P/Invoke: the thread goes to
// preemptive mode and comes back to cooperative mode, racing the GC's
// suspension). Every node and leaf carries its value three ways (a long,
// the long boxed, its complement); a check that finds them disagreeing,
// or an exception while checking, is an error.
//
// Arguments: [threads] [seconds] (default: one thread per processor, 60 s),
// or "matrix SECONDS THREADS:NAME.VALUE,... ..." (see Matrix).
// Prints, and sends to OutputDebugString (OTW_DEBUG_STRINGS=1 puts it in
// OTW's log), "gcstress: ..." lines, ending with "gcstress: done errors=N".
// Exit code: 0 when no check failed, 1 otherwise.
using System;
using System.Runtime;
using System.Runtime.InteropServices;
using System.Threading;

static class Program
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern void OutputDebugStringW(string text);

    [DllImport("kernel32.dll")]
    static extern uint GetTickCount();

    sealed class Leaf
    {
        public long A;
        public object B;
        public long C;
        public Leaf(long v) { A = v; B = v; C = ~v; }
    }

    sealed class Node
    {
        public long A;
        public object B;
        public Leaf Leaf;
        public string S;
        public long C;
    }

    static long errors, checks, calls;

    static void Log(string text)
    {
        OutputDebugStringW("gcstress: " + text + "\n");
        Console.WriteLine("gcstress: " + text);
    }

    static void Fail(int id, string what)
    {
        if (Interlocked.Increment(ref errors) <= 20)
        {
            Log($"ERROR thread {id}: {what}");
        }
    }

    static int Main(string[] args)
    {
        if (args.Length > 0 && args[0] == "matrix")
        {
            return Matrix(args);
        }
        int threads = args.Length > 0 ? int.Parse(args[0]) : Environment.ProcessorCount;
        int seconds = args.Length > 1 ? int.Parse(args[1]) : 60;
        Log($"start threads={threads} seconds={seconds} processors={Environment.ProcessorCount} server={GCSettings.IsServerGC} latency={GCSettings.LatencyMode}");
        long stop = Environment.TickCount64 + seconds * 1000L;
        var workers = new Thread[threads];
        for (int i = 0; i < threads; i++)
        {
            int id = i;
            workers[i] = new Thread(() => Work(id, stop));
            workers[i].Start();
        }
        while (Environment.TickCount64 < stop)
        {
            Thread.Sleep(5000);
            Log($"progress errors={Interlocked.Read(ref errors)} checks={Interlocked.Read(ref checks)} calls={Interlocked.Read(ref calls)} gc={GC.CollectionCount(0)}/{GC.CollectionCount(1)}/{GC.CollectionCount(2)}");
        }
        foreach (var w in workers)
        {
            w.Join();
        }
        Log($"done errors={errors} checks={checks} calls={calls} gc={GC.CollectionCount(0)}/{GC.CollectionCount(1)}/{GC.CollectionCount(2)}");
        return errors == 0 ? 0 : 1;
    }

    // "matrix SECONDS THREADS:NAME.VALUE,NAME.VALUE ...": this program run
    // again for each entry, with DOTNET_NAME=VALUE set ("-": none), one
    // after the other; each child's exit code logged. (A dot, not "=":
    // the test bench types the command line, and has no key for "=".)
    static int Matrix(string[] args)
    {
        int seconds = int.Parse(args[1]);
        int failed = 0;
        for (int i = 2; i < args.Length; i++)
        {
            var parts = args[i].Split(':', 2);
            var start = new System.Diagnostics.ProcessStartInfo(Environment.ProcessPath, $"{parts[0]} {seconds}") { UseShellExecute = false };
            if (parts.Length > 1 && parts[1] != "-")
            {
                foreach (var pair in parts[1].Split(','))
                {
                    var kv = pair.Split('.', 2);
                    start.Environment["DOTNET_" + kv[0]] = kv[1];
                }
            }
            Log($"matrix {args[i]}: starting");
            using var child = System.Diagnostics.Process.Start(start);
            if (!child.WaitForExit((seconds + 60) * 1000))
            {
                Log($"matrix {args[i]}: HUNG");
                try { child.Kill(); } catch { }
                failed++;
                continue;
            }
            Log($"matrix {args[i]}: exit {child.ExitCode:x}");
            if (child.ExitCode != 0)
            {
                failed++;
            }
        }
        Log($"matrix done failed={failed}");
        return failed;
    }

    static void Check(int id, Node node)
    {
        if (!(node.B is long b) || b != node.A || node.C != ~node.A)
        {
            Fail(id, $"node {node.A:x} B={Describe(node.B)} C={node.C:x}");
            return;
        }
        if (node.S == null || node.S.Length != 16 || node.S != node.A.ToString("x16"))
        {
            Fail(id, $"node {node.A:x} S={Describe(node.S)}");
        }
        var leaf = node.Leaf;
        if (leaf != null && (!(leaf.B is long l) || l != leaf.A || leaf.C != ~leaf.A))
        {
            Fail(id, $"leaf {leaf.A:x} B={Describe(leaf.B)} C={leaf.C:x}");
        }
    }

    static string Describe(object o) => o == null ? "null" : o.GetType().FullName + ":" + o;

    static void Work(int id, long stop)
    {
        var random = new Random(id);
        var keep = new Node[4096];
        long n = 0, localChecks = 0, localCalls = 0;
        while (Environment.TickCount64 < stop)
        {
            try
            {
                for (int k = 0; k < 512; k++)
                {
                    long v = ((long)(id + 1) << 40) | n++;
                    var node = new Node { A = v, B = v, C = ~v, S = v.ToString("x16") };
                    var other = keep[random.Next(keep.Length)];
                    node.Leaf = (k & 1) == 0 || other == null ? new Leaf(v ^ 0x5555) : other.Leaf;
                    keep[random.Next(keep.Length)] = node;
                    // An old node given a young leaf.
                    var old = keep[random.Next(keep.Length)];
                    if (old != null)
                    {
                        old.Leaf = new Leaf(v + 7);
                    }
                    if ((k & 15) == 0)
                    {
                        GC.KeepAlive(new byte[random.Next(16, 9000)]);
                    }
                    if ((k & 3) == 0)
                    {
                        GetTickCount();
                        localCalls++;
                    }
                }
                foreach (var node in keep)
                {
                    if (node != null)
                    {
                        Check(id, node);
                        localChecks++;
                    }
                }
            }
            catch (Exception e)
            {
                Fail(id, e.GetType().FullName + ": " + e.Message);
            }
        }
        Interlocked.Add(ref checks, localChecks);
        Interlocked.Add(ref calls, localCalls);
    }
}
