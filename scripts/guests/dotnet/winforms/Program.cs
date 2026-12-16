// A .NET 8 WinForms program for OTW's tests (#171). It shows:
//   - a PictureBox with a 64x64 picture drawn in code, saved as PNG to a
//     stream and read back (GDI+'s encoder and decoder);
//   - an ImageList of three 16x16 squares in a ListView;
//   - an owner-drawn ListBox (a colour swatch and the colour's name);
//   - a panel painted in OnPaint: a linear gradient, a filled path and
//     text;
//   - a button that counts its clicks in a label;
//   - a TextBox and a TabControl in WinForms' default font, the system's
//     message font (Segoe UI 9 pt, #493), which measure and draw their
//     text in it (#481).
// Escape closes it. With a file named on the command line it writes there
// what happened ("shown", the controls' places on the screen, "click N",
// "closed"), which the test reads to know where to look and click; and
// where the TextBox puts its characters and the TabControl its tabs,
// beside the widths GDI measures for that text in their font.
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;
using System.Windows.Forms;

namespace OtwForms;

static class Program
{
    public static string Report;

    public static void Log(string line)
    {
        if (Report == null) return;
        File.AppendAllText(Report, line + "\r\n");
    }

    [STAThread]
    static int Main(string[] args)
    {
        if (args.Length > 0)
        {
            Report = args[0];
            File.WriteAllText(Report, "");
        }
        try
        {
            ApplicationConfiguration.Initialize();
            Log("started");
            Application.Run(new MainForm());
            Log("closed");
            return 0;
        }
        catch (Exception e)
        {
            Log("exception " + e.ToString().Replace("\r", " ").Replace("\n", " "));
            return 3;
        }
    }
}

/// The panel painted in OnPaint: a gradient from red to blue across its
/// top half, a green star (a GraphicsPath) below, and "OTW" in black.
class GradientPanel : Panel
{
    public GradientPanel()
    {
        DoubleBuffered = true;
        ResizeRedraw = true;
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        var top = new Rectangle(0, 0, Width, Height / 2);
        using (var brush = new LinearGradientBrush(top, Color.Red, Color.Blue, LinearGradientMode.Horizontal))
            g.FillRectangle(brush, top);
        g.FillRectangle(Brushes.White, 0, Height / 2, Width, Height - Height / 2);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (var path = new GraphicsPath())
        {
            // A five-pointed star in the lower half's left part.
            float cx = Height / 2f + 4, cy = Height * 3 / 4f, outer = Height / 4f - 4, inner = outer * 0.45f;
            var points = new PointF[10];
            for (int i = 0; i < 10; i++)
            {
                double angle = -Math.PI / 2 + i * Math.PI / 5;
                float r = i % 2 == 0 ? outer : inner;
                points[i] = new PointF(cx + r * (float)Math.Cos(angle), cy + r * (float)Math.Sin(angle));
            }
            path.AddPolygon(points);
            g.FillPath(Brushes.Lime, path);
            g.DrawPath(Pens.DarkGreen, path);
        }
        using (var font = new Font("Arial", 20, FontStyle.Bold, GraphicsUnit.Pixel))
            g.DrawString("OTW", font, Brushes.Black, Height, Height / 2 + 8);
    }
}

class MainForm : Form
{
    readonly PictureBox picture = new PictureBox();
    readonly ListView list = new ListView();
    readonly ListBox colours = new ListBox();
    readonly GradientPanel panel = new GradientPanel();
    readonly Button button = new Button();
    readonly Label label = new Label();
    readonly ImageList images = new ImageList();
    readonly TextBox box = new TextBox();
    readonly TabControl tabs = new TabControl();
    int clicks;

    public MainForm()
    {
        Text = "OTW WinForms";
        StartPosition = FormStartPosition.Manual;
        Location = new Point(40, 40);
        ClientSize = new Size(480, 380);
        BackColor = SystemColors.Control;
        KeyPreview = true;

        picture.Location = new Point(10, 10);
        picture.Size = new Size(64, 64);
        picture.Image = Picture();

        images.ColorDepth = ColorDepth.Depth32Bit;
        images.ImageSize = new Size(16, 16);
        foreach (var colour in new[] { Color.Red, Color.Lime, Color.Blue })
        {
            var square = new Bitmap(16, 16, PixelFormat.Format32bppArgb);
            using (var g = Graphics.FromImage(square)) g.Clear(colour);
            images.Images.Add(square);
        }
        list.Location = new Point(90, 10);
        list.Size = new Size(140, 80);
        list.View = View.SmallIcon;
        list.SmallImageList = images;
        list.Items.Add(new ListViewItem("One", 0));
        list.Items.Add(new ListViewItem("Two", 1));
        list.Items.Add(new ListViewItem("Three", 2));

        colours.Location = new Point(250, 10);
        colours.Size = new Size(220, 80);
        colours.DrawMode = DrawMode.OwnerDrawFixed;
        colours.ItemHeight = 20;
        colours.Items.AddRange(new object[] { "Red", "Green", "Blue" });
        colours.DrawItem += DrawColour;

        panel.Location = new Point(10, 100);
        panel.Size = new Size(460, 120);

        button.Location = new Point(10, 240);
        button.Size = new Size(100, 30);
        button.Text = "Click me";
        button.Click += (s, e) =>
        {
            clicks++;
            label.Text = "Clicks: " + clicks;
            Program.Log("click " + clicks);
        };

        label.Location = new Point(130, 246);
        label.Size = new Size(200, 20);
        label.Text = "Clicks: 0";

        box.Location = new Point(340, 244);
        box.Width = 130;
        box.Text = "Wil mm";

        tabs.Location = new Point(10, 290);
        tabs.Size = new Size(460, 80);
        foreach (var name in new[] { "General", "Wide tab", "i" })
            tabs.TabPages.Add(new TabPage(name));

        Controls.AddRange(new Control[] { picture, list, colours, panel, button, label, box, tabs });
        KeyDown += (s, e) =>
        {
            if (e.KeyCode == Keys.Escape) Close();
        };
        Shown += (s, e) =>
        {
            Program.Log("shown");
            foreach (var (name, control) in new (string, Control)[] { ("form", this), ("picture", picture), ("list", list), ("colours", colours), ("panel", panel), ("button", button), ("label", label), ("box", box), ("tabs", tabs) })
            {
                var at = control.PointToScreen(Point.Empty);
                Program.Log($"{name} {at.X} {at.Y} {control.ClientSize.Width} {control.ClientSize.Height}");
            }
            // The text box's characters (EM_POSFROMCHAR; none past the
            // last) and the width GDI measures for the text before each
            // (GetTextExtentPoint32).
            for (int i = 0; i <= box.Text.Length; i++)
            {
                var at = i < box.Text.Length ? box.GetPositionFromCharIndex(i) : new Point(-1, -1);
                var width = TextRenderer.MeasureText(box.Text.Substring(0, i), box.Font, Size.Empty, TextFormatFlags.NoPadding).Width;
                Program.Log($"char{i} {at.X} {at.Y} {width} 0");
            }
            // Each tab (TCM_GETITEMRECT) and its label's width.
            for (int i = 0; i < tabs.TabCount; i++)
            {
                var r = tabs.GetTabRect(i);
                var width = TextRenderer.MeasureText(tabs.TabPages[i].Text, tabs.Font, Size.Empty, TextFormatFlags.NoPadding).Width;
                Program.Log($"tab{i} {r.X} {r.Width} {width} 0");
            }
            Program.Log("font " + box.Font.Name + ", " + tabs.Font.Name + ", " + label.Font.Name + " " + label.Font.SizeInPoints);
        };
    }

    /// Four 32x32 quadrants (red, lime, blue, white), through PNG and back.
    static Image Picture()
    {
        var bitmap = new Bitmap(64, 64, PixelFormat.Format32bppArgb);
        using (var g = Graphics.FromImage(bitmap))
        {
            g.FillRectangle(Brushes.Red, 0, 0, 32, 32);
            g.FillRectangle(Brushes.Lime, 32, 0, 32, 32);
            g.FillRectangle(Brushes.Blue, 0, 32, 32, 32);
            g.FillRectangle(Brushes.White, 32, 32, 32, 32);
        }
        var stream = new MemoryStream();
        bitmap.Save(stream, ImageFormat.Png);
        bitmap.Dispose();
        stream.Position = 0;
        return Image.FromStream(stream);
    }

    void DrawColour(object sender, DrawItemEventArgs e)
    {
        if (e.Index < 0) return;
        e.DrawBackground();
        var name = (string)colours.Items[e.Index];
        var colour = name switch { "Red" => Color.Red, "Green" => Color.Lime, _ => Color.Blue };
        using (var brush = new SolidBrush(colour))
            e.Graphics.FillRectangle(brush, e.Bounds.X + 2, e.Bounds.Y + 2, 30, e.Bounds.Height - 4);
        using (var text = new SolidBrush(e.ForeColor))
            e.Graphics.DrawString(name, e.Font, text, e.Bounds.X + 40, e.Bounds.Y + 3);
        e.DrawFocusRectangle();
    }
}
