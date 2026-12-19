// A .NET 8 WPF program to run on OTW by hand (#58; no test runs it since
// #893, `scripts/build-dotnet-guests.sh wpf` builds it): a window (code, no XAML)
// with a text block, a red rectangle, a blue ellipse, a green polygon and
// a button that counts its clicks and a text box. Escape closes it. With
// a file named on the command line it writes there what happened
// ("started", "shown", the window's title, the controls' places on the
// screen, "click N", "typed TEXT" (the text box's text) and "closed"; "exception ..." for each exception WPF's dispatcher meets).
// "--software" as a second argument asks for WPF's software renderer for
// the whole process (RenderOptions.ProcessRenderMode).
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Shapes;

namespace OtwWpf;

static class Program
{
    static string report;

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowTextW(IntPtr hwnd, StringBuilder text, int max);

    public static void Log(string line)
    {
        if (report == null) return;
        File.AppendAllText(report, line + "\r\n");
    }

    [STAThread]
    static int Main(string[] args)
    {
        if (args.Length > 0)
        {
            report = args[0];
            File.WriteAllText(report, "");
        }
        try
        {
            Log("started");
            if (Array.IndexOf(args, "--software") >= 0)
                RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
            var app = new Application();
            // Exceptions in the dispatcher's work are logged and left
            // behind, so a test sees how far WPF gets past them.
            app.DispatcherUnhandledException += (s, e) =>
            {
                Log("exception " + e.Exception.ToString().Replace("\r", " ").Replace("\n", " "));
                e.Handled = true;
            };
            Log("application");
            var window = MainWindow();
            Log("window");
            app.Run(window);
            Log("closed");
            return 0;
        }
        catch (Exception e)
        {
            Log("exception " + e.ToString().Replace("\r", " ").Replace("\n", " "));
            return 3;
        }
    }

    static Window MainWindow()
    {
        var clicks = 0;
        var canvas = new Canvas { Background = Brushes.White };
        var text = new TextBlock { Text = "Hello from WPF", FontSize = 24, Foreground = Brushes.Black };
        Canvas.SetLeft(text, 10); Canvas.SetTop(text, 10);
        var rectangle = new Rectangle { Width = 80, Height = 60, Fill = Brushes.Red };
        Canvas.SetLeft(rectangle, 10); Canvas.SetTop(rectangle, 60);
        var ellipse = new Ellipse { Width = 80, Height = 60, Fill = Brushes.Blue };
        Canvas.SetLeft(ellipse, 110); Canvas.SetTop(ellipse, 60);
        var polygon = new Polygon { Fill = Brushes.Lime, Points = new PointCollection { new Point(250, 60), new Point(290, 120), new Point(210, 120) } };
        var label = new TextBlock { Text = "Clicks: 0", FontSize = 16 };
        Canvas.SetLeft(label, 130); Canvas.SetTop(label, 150);
        var button = new Button { Content = "Click me", Width = 100, Height = 30 };
        Canvas.SetLeft(button, 10); Canvas.SetTop(button, 145);
        button.Click += (s, e) =>
        {
            clicks++;
            label.Text = "Clicks: " + clicks;
            Log("click " + clicks);
        };
        canvas.Children.Add(text);
        canvas.Children.Add(rectangle);
        canvas.Children.Add(ellipse);
        canvas.Children.Add(polygon);
        canvas.Children.Add(button);
        canvas.Children.Add(label);
        // A text box to type into: what it holds when the window closes.
        var box = new TextBox { Width = 120, Height = 24 };
        Canvas.SetLeft(box, 250); Canvas.SetTop(box, 150);
        canvas.Children.Add(box);
        var window = new Window
        {
            Title = "OTW WPF",
            Left = 40,
            Top = 40,
            Width = 400,
            Height = 260,
            WindowStartupLocation = WindowStartupLocation.Manual,
            Content = canvas,
        };
        window.KeyDown += (s, e) => { if (e.Key == Key.Escape) window.Close(); };
        window.Closed += (s, e) => Log("typed " + box.Text);
        window.ContentRendered += (s, e) =>
        {
            Log("shown");
            var source = PresentationSource.FromVisual(window) as HwndSource;
            Log("mode " + (source?.CompositionTarget?.RenderMode.ToString() ?? "none") + " tier " + (RenderCapability.Tier >> 16));
            // The title the window has (#461).
            var title = new StringBuilder(64);
            GetWindowTextW(source?.Handle ?? IntPtr.Zero, title, title.Capacity);
            Log("title " + title);
            foreach (var (name, element) in new (string, FrameworkElement)[] { ("canvas", canvas), ("text", text), ("rectangle", rectangle), ("ellipse", ellipse), ("button", button), ("label", label), ("box", box) })
            {
                var at = element.PointToScreen(new Point(0, 0));
                Log($"{name} {(int)at.X} {(int)at.Y} {(int)element.ActualWidth} {(int)element.ActualHeight}");
            }
        };
        return window;
    }
}
