// OtwEh: exceptions thrown in finally blocks while an earlier exception
// unwinds through them, a "collided unwind" in Windows' terms (#437).
// CoreCLR runs a finally from its personality routine while RtlUnwindEx
// unwinds; an exception thrown there must be dispatched from the frame
// being unwound outwards, never through the frames already left.
//
// Each scenario notes what ran, as letters:
//   r     the first exception (1) thrown
//   A     the finally that throws the second (2)
//   B, C  finally blocks further out
//   iN mN the inner / outer catch's filter, for exception N
//   X, Y  the outer / inner catch block; N the exception it got
//   n, k  code after the inner / outer try
// prints "name: letters", and the program exits with 0 when each matched
// what Windows does, else 100 * (the first that did not) + the number that
// did not (run it by hand: `otw-vm C:\OtwEh\OtwEh.exe --run`; the unwinder's
// part of each is pinned by the collided-unwind unit tests of
// crates/otw-win32-core/src/win32/seh64.rs). The scenarios match scripts/guests/collided.c,
// plus WPF's trigger: a culture invariant globalization does not have.
using System;
using System.Globalization;
using System.IO;
using System.Runtime.CompilerServices;
using System.Text;

static class Program
{
    static readonly StringBuilder trace = new();

    static void Note(char c) => trace.Append(c);

    static char Digit(Exception e) => e is InvalidOperationException ? '2' : e is ArgumentException ? '1' : '?';

    [MethodImpl(MethodImplOptions.NoInlining)]
    static void Throw1() => throw new ArgumentException("first");

    [MethodImpl(MethodImplOptions.NoInlining)]
    static void Throw2() => throw new InvalidOperationException("second");

    // The outer filter takes every exception; the inner one only the second.
    static bool Filter(char who, Exception e)
    {
        Note(who);
        Note(Digit(e));
        return who == 'm' || e is InvalidOperationException;
    }

    // 0: no finally throws: a catch further out takes the first (the baseline).
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void ZeroInner()
    {
        try { Note('r'); Throw1(); }
        finally { Note('B'); }
    }

    static void Zero()
    {
        try { ZeroInner(); }
        catch (Exception e) when (Filter('m', e)) { Note('X'); Note(Digit(e)); }
    }

    // 1: the outer catch takes the second; the finally blocks between run once.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void OneInner()
    {
        try
        {
            try { Note('r'); Throw1(); }
            finally { Note('A'); Throw2(); }
        }
        finally { Note('B'); }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    static void OneMiddle()
    {
        try { OneInner(); }
        finally { Note('C'); }
    }

    static void One()
    {
        try { OneMiddle(); }
        catch (Exception e) when (Filter('m', e)) { Note('X'); Note(Digit(e)); }
    }

    // 2: a catch round the throwing frame's own finally blocks takes the
    // second; the first's unwind to the outer catch never ends.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void TwoInner()
    {
        try
        {
            try
            {
                try { Note('r'); Throw1(); }
                finally { Note('A'); Throw2(); }
            }
            finally { Note('B'); }
        }
        catch (Exception e) when (Filter('i', e)) { Note('Y'); Note(Digit(e)); }
        Note('n');
    }

    static void Two()
    {
        try { TwoInner(); Note('k'); }
        catch (Exception e) when (Filter('m', e)) { Note('X'); Note(Digit(e)); }
    }

    // 3: the second thrown in a finally of a frame further out than the
    // throwing one: the frames the first's unwind left are not visited again.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void ThreeThrower()
    {
        try { Note('r'); Throw1(); }
        finally { Note('B'); }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    static void ThreeMiddle()
    {
        try { ThreeThrower(); }
        finally { Note('A'); Throw2(); }
    }

    static void Three()
    {
        try
        {
            try { ThreeMiddle(); }
            finally { Note('C'); }
        }
        catch (Exception e) when (Filter('m', e)) { Note('X'); Note(Digit(e)); }
    }

    // 4: the second thrown and caught inside the finally: the first's
    // unwind goes on to the outer catch.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void FourInner()
    {
        try { Note('r'); Throw1(); }
        finally
        {
            Note('A');
            try { Throw2(); }
            catch (Exception e) when (Filter('i', e)) { Note('Y'); Note(Digit(e)); }
            Note('B');
        }
    }

    static void Four()
    {
        try { FourInner(); }
        catch (Exception e) when (Filter('m', e)) { Note('X'); Note(Digit(e)); }
    }

    // 5: WPF's trigger (XmlLanguage.GetSpecificCulture): a specific culture
    // invariant globalization does not have throws CultureNotFoundException,
    // which a catch further out takes; a finally between throws.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void FiveMiddle()
    {
        try { Note('r'); Note(CultureInfo.CreateSpecificCulture("en-us").Name.Length > 0 ? 'c' : '?'); }
        finally { Note('A'); Throw2(); }
    }

    static void Five()
    {
        try
        {
            try { FiveMiddle(); }
            catch (ArgumentException e) { Note('x'); Note(e is CultureNotFoundException ? '1' : '?'); }
        }
        catch (InvalidOperationException e) { Note('X'); Note(Digit(e)); }
    }

    // 6: as WPF had it: the finally that throws and the catch that took
    // the first are in the same method; the second escapes it to a catch
    // further out.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void SixInner()
    {
        try
        {
            try { Note('r'); Throw1(); }
            finally { Note('A'); Throw2(); }
        }
        catch (ArgumentException e) { Note('x'); Note(Digit(e)); }
        Note('n');
    }

    static void Six()
    {
        try { SixInner(); Note('k'); }
        catch (InvalidOperationException e) { Note('X'); Note(Digit(e)); }
    }

    // 7: as WPF's XmlLanguage has it: a catch block wraps the first in
    // the second and throws it (CoreCLR runs the catch while the unwind to
    // its frame is still in progress); a catch further out takes it, and
    // that method goes on with what its catch left.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static string SevenInner()
    {
        try { Note('r'); Throw1(); }
        catch (ArgumentException e) { Note('x'); Note(Digit(e)); throw new InvalidOperationException("wrapped", e); }
        return "inner";
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    static string SevenMiddle()
    {
        string found = null;
        try { found = SevenInner(); }
        catch (InvalidOperationException e) { Note('X'); Note(Digit(e)); found = "fallback"; }
        return found;
    }

    static void Seven() => Note(SevenMiddle() == "fallback" ? 'k' : '?');

    static int Main(string[] args)
    {
        var scenarios = new (string Name, Action Run, string Want)[]
        {
            ("zero", Zero, "rm1BX1"),
            ("one", One, "rm1Am2BCX2"),
            ("two", Two, "ri1m1Ai2BY2nk"),
            ("three", Three, "rm1BAm2CX2"),
            ("four", Four, "rm1Ai2Y2BX1"),
            ("five", Five, "rAX2"),
            ("six", Six, "rAX2"),
            ("seven", Seven, "rx1X2k"),
        };
        var report = new StringBuilder();
        int failed = 0, firstFailed = 0;
        for (int i = 0; i < scenarios.Length; i++)
        {
            // (Names after the report's path: only those, for debugging.)
            if (args.Length > 1 && Array.IndexOf(args, scenarios[i].Name, 1) < 0) continue;
            trace.Clear();
            try { scenarios[i].Run(); }
            catch (Exception e) { trace.Append(" escaped: ").Append(e.GetType().Name); }
            report.Append(scenarios[i].Name).Append(": ").Append(trace).Append('\n');
            if (trace.ToString() != scenarios[i].Want)
            {
                failed++;
                if (firstFailed == 0) firstFailed = i + 1;
            }
        }
        Console.Write(report.ToString());
        if (args.Length > 0) File.WriteAllText(args[0], report.ToString());
        return failed == 0 ? 0 : firstFailed * 100 + failed;
    }
}
