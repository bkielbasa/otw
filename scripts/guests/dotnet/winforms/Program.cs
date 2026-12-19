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
//     text in it (#481);
//   - a ListView in details view in that font: its rows, a column too
//     narrow for its text (cut with an ellipsis), one autosized to its
//     texts (#525);
//   - that ListView's column header, a SysHeader32 of its own
//     (LVM_GETHEADER): a click on a title sorts (ColumnClick), a divider
//     dragged resizes its column (ColumnWidthChanged), and its labels
//     are edited in place (LabelEdit: a slow second click, Enter) (#532,
//     #534);
//   - a ListView whose columns are dragged to reorder them
//     (AllowColumnReorder, ColumnReordered), one right-aligned, one
//     centred (#605, #606); and an OwnerDraw ListView that paints one
//     column title itself (DrawColumnHeader, the header's NM_CUSTOMDRAW,
//     #607);
//   - an OwnerDraw ListView whose second column the program paints
//     (DrawSubItem, the list's NM_CUSTOMDRAW per cell) while the list
//     draws the others, and a ListView whose rows WinForms colours
//     (ListViewItem.BackColor, ForeColor; a subitem's own BackColor:
//     NMLVCUSTOMDRAW's clrTextBk, clrText) (#609);
//   - a FullRowSelect ListView whose row, clicked in its last column, is
//     selected and highlighted across (#620);
//   - a TreeView in that font, its rows as high as Windows makes them
//     for it (#533), and a ComboBox whose drop-down list draws its items
//     in it, in rows of its height (#546);
//   - a date picker, a time picker with an up-down and a month calendar
//     (#626); and a raw msctls_updown32 beside an EDIT, both made with
//     CreateWindowEx (WinForms' NumericUpDown is its own control): its
//     buddy shows the value, its arrows step it, the form hears
//     UDN_DELTAPOS and WM_VSCROLL (#635);
//   - a Label, a Button, a ListBox and a ComboBox holding Polish text
//     and an emoji, as the form's title does (#677): what GetWindowTextW,
//     LB_GETTEXT and CB_GETLBTEXT give back goes to the report beside
//     the text given, and where the list and combo box are with the
//     widths GDI measures for their texts;
//   - a ListView with Sorting = Ascending (LVS_SORTASCENDING), its items
//     added out of order, and a ListView sorted on a column click by a
//     ListViewItemSorter (ListView.Sort: LVM_SORTITEMS with WinForms'
//     callback), by name and then by size (#712);
//   - a TreeView with Sorted = true and one with a TreeViewNodeSorter,
//     nodes added out of order before and after it is shown; the order
//     the tree view itself keeps (TVM_GETNEXTITEM) and a click on a row
//     (#724); the second in its own colours (BackColor, ForeColor:
//     TVM_SETBKCOLOR, TVM_SETTEXTCOLOR), which the tree view returns
//     (TVM_GETBKCOLOR, TVM_GETTEXTCOLOR) (#746), its first node selected
//     while it never has the focus (HideSelection: not drawn, #754); its
//     ClientSize after the node that overflows it is added leaves its
//     scroll bar out (#759);
//   - with "unicode" after the report's name, a second form instead
//     (#717; by hand only, #910: tests/dotnet_winforms.rs does not start
//     it since unit tests of the common controls hold what it found,
//     #893; `otw-vm C:\OtwForms\OtwForms.exe C:\TEMP\report.txt unicode
//     --run`, and the same on Windows to compare the reports): a ToolStrip, a StatusStrip, a TreeView, a details
//     ListView with its column titles, a custom-format date picker, and
//     a raw status bar, toolbar and rebar (CreateWindowEx), all holding
//     "Zażółć 😀 漢字": what their W messages give back goes to the
//     report ("wtext NAME same|differs TEXT"). A second raw rebar
//     (#791) has three movable bands in two rows: the notifications it
//     sends ("rbn CODE BAND") and, when the form closes, where its bands
//     are ("dband N ...") and what RB_HITTEST finds ("dhit X Y FLAGS
//     BAND"), after the test drags its third band up into the first row
//     and double-clicks the first band's label (RBS_DBLCLKTOGGLE).
// Escape closes it. With a file named on the command line it writes there
// what happened ("shown", the controls' places on the screen, "click N",
// "closed"), which the test reads to know where to look and click; and
// where the TextBox puts its characters and the TabControl its tabs,
// beside the widths GDI measures for that text in their font; and where
// the list views put their items and labels (LVM_GETITEMRECT), how wide
// they measure a text (LVM_GETSTRINGWIDTH), what a hit test finds and an
// autosized column's width, beside GDI's measures (#525).
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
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

    /// #706: a file and a folder named in Polish, Japanese and an emoji,
    /// made, listed, renamed, read back and removed with System.IO beside
    /// the report (CreateFileW, FindFirstFileExW, MoveFileExW...).
    static void UnicodeFiles()
    {
        if (Report == null) return;
        string folder = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(Report)), "Zażółć 漢字");
        Directory.CreateDirectory(folder);
        string file = Path.Combine(folder, "gęślą jaźń 😀.txt");
        File.WriteAllText(file, "Zażółć gęślą jaźń");
        string listed = string.Join("|", Directory.GetFiles(folder).Select(Path.GetFileName));
        string moved = Path.Combine(folder, "Żółw.txt");
        File.Move(file, moved);
        File.Copy(moved, Path.Combine(folder, "kopia ę.txt"));
        Log("unifile " + listed + " " + File.ReadAllText(moved) + " " + File.Exists(file) + " " + string.Join("|", Directory.GetFiles(folder).Select(Path.GetFileName).OrderBy(n => n, StringComparer.Ordinal)));
    }

    /// #726, #728: a path named in Polish, Japanese and an emoji, given on
    /// the command line (the test passes it as the second argument), as
    /// Main's args and Environment.GetCommandLineArgs have it; and kept in
    /// the registry (RegSetValueExW, RegQueryValueExW) and read back.
    static void UnicodeArgumentsAndRegistry(string[] args)
    {
        if (Report == null || args.Length < 2) return;
        string[] all = Environment.GetCommandLineArgs();
        Log("uniargs " + args[1] + "|" + (all.Length > 2 ? all[2] : "") + "|" + (Environment.CommandLine.Contains(args[1]) ? "whole" : "not whole"));
        using (var key = Microsoft.Win32.Registry.CurrentUser.CreateSubKey("Software\\OtwForms\\Żółw 漢字"))
        {
            key.SetValue("Ścieżka", args[1]);
            key.SetValue("Lista", new[] { "Żółw", "漢字", "😀" }, Microsoft.Win32.RegistryValueKind.MultiString);
        }
        using (var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Software\\OtwForms\\Żółw 漢字"))
        {
            Log("uniregistry " + key?.GetValue("Ścieżka") + "|" + string.Join(",", (string[])key?.GetValue("Lista") ?? new string[0]) + "|" + string.Join(",", Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Software\\OtwForms")?.GetSubKeyNames() ?? new string[0]));
        }
        Microsoft.Win32.Registry.CurrentUser.DeleteSubKeyTree("Software\\OtwForms", false);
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
            UnicodeFiles();
            // #717: with "unicode" after the report, a form of common
            // controls holding text past the code page (run by hand, no
            // test asks for it: see the top of this file); otherwise the
            // argument is a Unicode path to keep (#726, #728).
            bool unicodeForm = args.Length > 1 && args[1] == "unicode";
            if (!unicodeForm) UnicodeArgumentsAndRegistry(args);
            Application.Run(unicodeForm ? new UnicodeForm() : new MainForm());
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
    readonly ListView details = new ListView();
    readonly TreeView tree = new TreeView();
    readonly ComboBox combo = new ComboBox();
    readonly ListView ordered = new ListView();
    readonly ListView drawn = new ListView();
    readonly ListView painted = new ListView();
    readonly ListView coloured = new ListView();
    readonly ListView fullrow = new ListView();
    readonly DateTimePicker date = new DateTimePicker();
    readonly DateTimePicker time = new DateTimePicker();
    readonly MonthCalendar month = new MonthCalendar();
    readonly ListView sorted = new ListView();
    readonly ListView sortable = new ListView();
    readonly TreeView sortedTree = new TreeView();
    readonly TreeView sorterTree = new TreeView();
    int clicks;
    // #635: a raw up-down control and its buddy.
    IntPtr upDown, upDownEdit;
    // #677: Unicode text in a label, a button, a list box, a combo box and
    // the title.
    const string Polish = "Zażółć gęślą jaźń 😀";
    readonly Label uLabel = new Label();
    readonly Button uButton = new Button();
    readonly ListBox uList = new ListBox();
    readonly ComboBox uCombo = new ComboBox();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, System.Text.StringBuilder lparam);
    const int LB_GETTEXT = 0x189, CB_GETLBTEXT = 0x148;

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr CreateWindowEx(int exStyle, string className, string title, int style, int x, int y, int width, int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowText(IntPtr hwnd, System.Text.StringBuilder text, int capacity);
    const int UDM_SETRANGE32 = 0x46F, UDM_SETPOS32 = 0x471, UDM_GETPOS32 = 0x472, UDN_DELTAPOS = -722;
    const int UDS_SETBUDDYINT = 0x2, UDS_ALIGNRIGHT = 0x4, UDS_AUTOBUDDY = 0x10, UDS_ARROWKEYS = 0x20;
    const int WS_CHILD = 0x40000000, WS_VISIBLE = 0x10000000, WS_EX_CLIENTEDGE = 0x200;

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, string lparam);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, IntPtr lparam);
    const int LVM_GETSTRINGWIDTHW = 0x1057, LVM_GETCOLUMNWIDTH = 0x101D, CB_FINDSTRINGEXACT = 0x158, CB_GETCURSEL = 0x147;
    const int LVM_GETHEADER = 0x101F, HDM_GETITEMCOUNT = 0x1200, LVM_GETCOLUMNORDERARRAY = 0x103B;
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, int[] lparam);
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")]
    static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);

    /// A column's width as the list has it (ColumnHeader.Width asks the
    /// header control, which may be missing).
    int ColumnWidth(int column) => (int)SendMessage(details.Handle, LVM_GETCOLUMNWIDTH, (IntPtr)column, IntPtr.Zero);

    /// A text's width as GDI measures it in a font.
    static int Measured(string text, Font font) => TextRenderer.MeasureText(text, font, Size.Empty, TextFormatFlags.NoPadding).Width;

    public MainForm()
    {
        Text = "OTW WinForms " + Polish;
        StartPosition = FormStartPosition.Manual;
        Location = new Point(40, 40);
        ClientSize = new Size(960, 630);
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
        // #741, #743: a MultiSelect list (the default): Shift+End selects
        // to the last item, and the selected items dragged are ItemDrag
        // (LVN_BEGINDRAG) with all of them still selected.
        list.ItemDrag += (s, e) => Program.Log($"itemdrag {((ListViewItem)e.Item).Text} {e.Button} {list.SelectedItems.Count}");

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

        details.Location = new Point(10, 380);
        details.Size = new Size(460, 80);
        details.View = View.Details;
        details.Columns.Add("Name", 120);
        details.Columns.Add("Size", 60);
        details.Columns.Add("A rather long column title", 90);
        details.Items.Add(new ListViewItem(new[] { "Wil mm", "12 KB", "A description far too long for its column" }));
        details.Items.Add(new ListViewItem(new[] { "i", "3 MB", "Short" }));
        // #532, #534: its titles are clicked, its dividers dragged, its
        // labels edited; what happens goes to the report.
        details.LabelEdit = true;
        details.ColumnClick += (s, e) => Program.Log($"colclick {e.Column} 0 0 0");
        details.ColumnWidthChanged += (s, e) => Program.Log($"colwidth {e.ColumnIndex} {ColumnWidth(e.ColumnIndex)} 0 0");
        details.BeforeLabelEdit += (s, e) => Program.Log($"beginedit {e.Item} 0 0 0");
        details.AfterLabelEdit += (s, e) => Program.Log("relabel " + e.Item + " " + (e.Label ?? "(none)"));
        FormClosed += (s, e) => Program.Log("final " + details.Items[0].Text);

        tree.Location = new Point(10, 470);
        tree.Size = new Size(220, 80);
        var fruit = tree.Nodes.Add("Fruit");
        fruit.Nodes.Add("Apple");
        fruit.Nodes.Add("Mmm wide pear");
        tree.Nodes.Add("Vegetables");
        fruit.Expand();

        combo.Location = new Point(250, 470);
        combo.Width = 220;
        combo.DropDownStyle = ComboBoxStyle.DropDownList;
        combo.Items.AddRange(new object[] { "Wil mm", "Second item", "Third" });
        combo.SelectedIndex = 0;

        // #605, #606: a title dragged moves its column (ColumnReordered);
        // sizes right-aligned, kinds centred.
        ordered.Location = new Point(490, 10);
        ordered.Size = new Size(220, 100);
        ordered.View = View.Details;
        ordered.AllowColumnReorder = true;
        ordered.Columns.Add("Name", 70);
        ordered.Columns.Add("Size", 60, HorizontalAlignment.Right);
        ordered.Columns.Add("Kind", 70, HorizontalAlignment.Center);
        ordered.Items.Add(new ListViewItem(new[] { "a.txt", "12 KB", "Text" }));
        ordered.Items.Add(new ListViewItem(new[] { "b.png", "3 MB", "Image" }));
        ordered.ColumnReordered += (s, e) => Program.Log($"reorder {e.OldDisplayIndex} {e.NewDisplayIndex} {e.Header.Index} 0");
        FormClosed += (s, e) =>
        {
            Program.Log($"corder {ordered.Columns[0].DisplayIndex} {ordered.Columns[1].DisplayIndex} {ordered.Columns[2].DisplayIndex} 0");
            var order = new int[3];
            SendMessage(ordered.Handle, LVM_GETCOLUMNORDERARRAY, (IntPtr)3, order);
            Program.Log($"oarray {order[0]} {order[1]} {order[2]} 0");
        };
        // #607: its second title painted by the program (magenta), the
        // first by the header (DrawDefault).
        drawn.Location = new Point(490, 120);
        drawn.Size = new Size(220, 80);
        drawn.View = View.Details;
        drawn.OwnerDraw = true;
        drawn.Columns.Add("Plain", 100);
        drawn.Columns.Add("Drawn", 100);
        drawn.Items.Add(new ListViewItem(new[] { "one", "two" }));
        var headersDrawn = 0;
        drawn.DrawColumnHeader += (s, e) =>
        {
            if (e.ColumnIndex != 1)
            {
                e.DrawDefault = true;
                return;
            }
            e.Graphics.FillRectangle(Brushes.Magenta, e.Bounds);
            e.Graphics.DrawString("Drawn", drawn.Font, Brushes.White, e.Bounds.X + 4, e.Bounds.Y + 2);
            if (headersDrawn++ == 0) Program.Log($"hdrawn {e.Bounds.X} {e.Bounds.Y} {e.Bounds.Width} {e.Bounds.Height}");
        };
        drawn.DrawItem += (s, e) => e.DrawDefault = true;
        drawn.DrawSubItem += (s, e) => e.DrawDefault = true;

        // #609: the rows are the list's (DrawItem leaves them), the second
        // column the program's (lime); the first cell of each column
        // drawn says where it is.
        painted.Location = new Point(490, 210);
        painted.Size = new Size(220, 80);
        painted.View = View.Details;
        painted.OwnerDraw = true;
        painted.Columns.Add("Name", 70);
        painted.Columns.Add("Size", 70);
        painted.Columns.Add("Kind", 70);
        painted.Items.Add(new ListViewItem(new[] { "a.txt", "12 KB", "Text" }));
        painted.Items.Add(new ListViewItem(new[] { "b.png", "3 MB", "Image" }));
        painted.DrawColumnHeader += (s, e) => e.DrawDefault = true;
        painted.DrawItem += (s, e) => { };
        var cellsDrawn = new bool[3];
        painted.DrawSubItem += (s, e) =>
        {
            if (!cellsDrawn[e.ColumnIndex])
            {
                cellsDrawn[e.ColumnIndex] = true;
                Program.Log($"cell{e.ColumnIndex} {e.Bounds.X} {e.Bounds.Y} {e.Bounds.Width} {e.Bounds.Height}");
            }
            if (e.ColumnIndex != 1)
            {
                e.DrawDefault = true;
                return;
            }
            e.Graphics.FillRectangle(Brushes.Lime, e.Bounds);
            e.Graphics.DrawString(e.SubItem.Text, painted.Font, Brushes.Black, e.Bounds.X + 2, e.Bounds.Y + 1);
        };
        // #609: a yellow row in red, and a cyan cell.
        coloured.Location = new Point(490, 300);
        coloured.Size = new Size(220, 80);
        coloured.View = View.Details;
        coloured.Columns.Add("Name", 70);
        coloured.Columns.Add("Size", 70);
        coloured.Columns.Add("Kind", 70);
        var yellow = new ListViewItem(new[] { "c.doc", "5 KB", "Doc" }) { BackColor = Color.Yellow, ForeColor = Color.Red };
        var plain = new ListViewItem(new[] { "d.zip", "9 MB", "Zip" }) { UseItemStyleForSubItems = false };
        plain.SubItems[1].BackColor = Color.Cyan;
        coloured.Items.AddRange(new[] { yellow, plain });
        // #620: a click anywhere on a row selects it, highlighted across.
        fullrow.Location = new Point(490, 390);
        fullrow.Size = new Size(220, 80);
        fullrow.View = View.Details;
        fullrow.FullRowSelect = true;
        fullrow.HideSelection = false;
        fullrow.Columns.Add("Name", 70);
        fullrow.Columns.Add("Size", 70);
        fullrow.Columns.Add("Kind", 70);
        fullrow.Items.Add(new ListViewItem(new[] { "e.txt", "1 KB", "Text" }));
        fullrow.Items.Add(new ListViewItem(new[] { "f.bmp", "2 MB", "Image" }));
        fullrow.SelectedIndexChanged += (s, e) =>
        {
            foreach (int index in fullrow.SelectedIndices) Program.Log($"fselected {index}");
        };

        // #626: a date picker (its calendar dropped down), a time picker
        // with an up-down and a check box, a month calendar.
        date.Location = new Point(730, 10);
        date.Width = 150;
        date.Format = DateTimePickerFormat.Short;
        date.Value = new DateTime(2026, 12, 17);
        date.ValueChanged += (s, e) => Program.Log($"dvalue {date.Value:yyyy-MM-dd}");
        date.DropDown += (s, e) => Program.Log("ddrop");
        date.CloseUp += (s, e) => Program.Log("dclose");
        time.Location = new Point(730, 40);
        time.Width = 150;
        time.Format = DateTimePickerFormat.Time;
        time.ShowUpDown = true;
        time.ShowCheckBox = true;
        time.Value = new DateTime(2026, 12, 17, 23, 5, 0);
        time.ValueChanged += (s, e) => Program.Log($"tvalue {time.Value:HH:mm:ss} {(time.Checked ? 1 : 0)}");
        month.Location = new Point(730, 80);
        month.TodayDate = new DateTime(2026, 12, 17);
        month.SetDate(new DateTime(2026, 12, 17));
        month.DateChanged += (s, e) => Program.Log($"mchange {e.Start:yyyy-MM-dd} {e.End:yyyy-MM-dd}");
        month.DateSelected += (s, e) => Program.Log($"mselect {e.Start:yyyy-MM-dd} {e.End:yyyy-MM-dd}");

        // #677: along the form's bottom, below the trees.
        uLabel.Location = new Point(10, 565);
        uLabel.Size = new Size(220, 20);
        uLabel.Text = Polish;
        uButton.Location = new Point(10, 590);
        uButton.Size = new Size(220, 28);
        uButton.Text = Polish;
        uList.Location = new Point(250, 565);
        uList.Size = new Size(220, 60);
        uList.Items.AddRange(new object[] { Polish, "Żółw i gęś" });
        uCombo.Location = new Point(490, 565);
        uCombo.Width = 220;
        uCombo.DropDownStyle = ComboBoxStyle.DropDownList;
        uCombo.Items.AddRange(new object[] { Polish, "Źdźbło" });
        uCombo.SelectedIndex = 0;

        // #712: a list Windows keeps sorted (LVS_SORTASCENDING), and one
        // the program sorts on a column click (LVN_COLUMNCLICK, then
        // LVM_SORTITEMS with its comparer).
        sorted.Location = new Point(730, 320);
        sorted.Size = new Size(220, 90);
        sorted.View = View.List;
        sorted.Sorting = SortOrder.Ascending;
        foreach (var name in new[] { "pear", "Apple", "banana", "apple", "0" }) sorted.Items.Add(name);
        sortable.Location = new Point(730, 420);
        sortable.Size = new Size(220, 100);
        sortable.View = View.Details;
        sortable.HideSelection = false;
        sortable.Columns.Add("Name", 120);
        sortable.Columns.Add("Size", 80);
        foreach (var (name, size) in new[] { ("gamma", "640"), ("Alpha", "99000"), ("beta", "5") }) sortable.Items.Add(new ListViewItem(new[] { name, size }));
        sortable.Items[0].Selected = true;
        int sortColumn = -1;
        bool descending = false;
        sortable.ColumnClick += (s, e) =>
        {
            descending = e.Column == sortColumn && !descending;
            sortColumn = e.Column;
            sortable.ListViewItemSorter = new ItemSorter(e.Column, descending);
            var names = new System.Collections.Generic.List<string>();
            foreach (ListViewItem item in sortable.Items) names.Add(item.Text);
            var selected = sortable.SelectedItems.Count > 0 ? sortable.SelectedItems[0].Text + " " + sortable.SelectedIndices[0] : "none";
            Program.Log($"lvsort {e.Column} {(descending ? 1 : 0)}: {string.Join(" ", names)} selected {selected}");
        };

        // #724: a tree WinForms keeps sorted (Sorted = true: by the
        // culture's order of the texts), and one sorted by a
        // TreeViewNodeSorter.
        sortedTree.Location = new Point(250, 500);
        sortedTree.Size = new Size(220, 55);
        sortedTree.Sorted = true;
        sortedTree.HideSelection = false;
        foreach (var name in new[] { "pear", "Apple", "banana", "apple", "0" }) sortedTree.Nodes.Add(name);
        sortedTree.AfterSelect += (s, e) => Program.Log("tvselect " + e.Node.Text);
        sorterTree.Location = new Point(490, 480);
        sorterTree.Size = new Size(220, 75);
        sorterTree.TreeViewNodeSorter = new NodeSorter();
        sorterTree.BackColor = Color.FromArgb(0x10, 0x20, 0x40);
        sorterTree.ForeColor = Color.Yellow;
        foreach (var name in new[] { "ccc", "a", "dddd", "bb" }) sorterTree.Nodes.Add(name);

        Controls.AddRange(new Control[] { picture, list, colours, panel, button, label, box, tabs, details, tree, combo, ordered, drawn, painted, coloured, fullrow, date, time, month, uLabel, uButton, uList, uCombo, sorted, sortable, sortedTree, sorterTree });
        KeyDown += (s, e) =>
        {
            if (e.KeyCode == Keys.Escape) Close();
        };
        FormClosed += (s, e) =>
        {
            var text = new System.Text.StringBuilder(32);
            GetWindowText(upDownEdit, text, 32);
            Program.Log($"udfinal {(int)SendMessage(upDown, UDM_GETPOS32, IntPtr.Zero, IntPtr.Zero)} {text}");
        };
        Shown += (s, e) =>
        {
            Program.Log("shown");
            // #635: an EDIT, and an up-down made after it that takes it
            // as its buddy (UDS_AUTOBUDDY), beside it at its right, its
            // value 5 in 0 to 10.
            upDownEdit = CreateWindowEx(WS_EX_CLIENTEDGE, "EDIT", "", WS_CHILD | WS_VISIBLE, 730, 260, 80, 24, Handle, (IntPtr)500, IntPtr.Zero, IntPtr.Zero);
            upDown = CreateWindowEx(0, "msctls_updown32", "", WS_CHILD | WS_VISIBLE | UDS_SETBUDDYINT | UDS_ALIGNRIGHT | UDS_AUTOBUDDY | UDS_ARROWKEYS, 0, 0, 0, 0, Handle, (IntPtr)501, IntPtr.Zero, IntPtr.Zero);
            SendMessage(upDown, UDM_SETRANGE32, IntPtr.Zero, (IntPtr)10);
            SendMessage(upDown, UDM_SETPOS32, IntPtr.Zero, (IntPtr)5);
            foreach (var (name, hwnd) in new[] { ("updown", upDown), ("udedit", upDownEdit) })
            {
                GetWindowRect(hwnd, out var r);
                Program.Log($"{name} {r.Left} {r.Top} {r.Right - r.Left} {r.Bottom - r.Top}");
            }
            // #712: the sorted list's items in its order.
            var order = new System.Collections.Generic.List<string>();
            foreach (ListViewItem item in sorted.Items) order.Add(item.Text);
            Program.Log("sortedlist " + string.Join(" ", order));
            // #724: the trees' top items in the tree views' own order,
            // before and after more are added; the selection on banana.
            Program.Log("tvsorted " + NativeOrder(sortedTree));
            Program.Log("tvsorter " + NativeOrder(sorterTree));
            foreach (TreeNode node in sortedTree.Nodes)
                if (node.Text == "banana") sortedTree.SelectedNode = node;
            sortedTree.Nodes.Add("cherry");
            sorterTree.Nodes.Add("ee");
            sorterTree.SelectedNode = sorterTree.Nodes[0];
            Program.Log("tvsorted " + NativeOrder(sortedTree));
            Program.Log("tvsorter " + NativeOrder(sorterTree));
            var caret = SendMessage(sortedTree.Handle, TVM_GETNEXTITEM, (IntPtr)9, IntPtr.Zero);
            Program.Log($"tvcolors {(int)SendMessage(sorterTree.Handle, TVM_GETBKCOLOR, IntPtr.Zero, IntPtr.Zero)} {(int)SendMessage(sorterTree.Handle, TVM_GETTEXTCOLOR, IntPtr.Zero, IntPtr.Zero)}");
            Program.Log("tvcaret " + (TreeNode.FromHandle(sortedTree, caret)?.Text ?? "none") + " " + sortedTree.ItemHeight);
            sortedTree.TopNode = sortedTree.Nodes[0];
            // The details view's second column, autosized to its texts
            // (LVSCW_AUTOSIZE) before anything is measured.
            details.AutoResizeColumn(1, ColumnHeaderAutoResizeStyle.ColumnContent);
            foreach (var (name, control) in new (string, Control)[] { ("form", this), ("picture", picture), ("list", list), ("colours", colours), ("panel", panel), ("button", button), ("label", label), ("box", box), ("tabs", tabs), ("details", details), ("tree", tree), ("combo", combo), ("ordered", ordered), ("drawn", drawn), ("painted", painted), ("coloured", coloured), ("fullrow", fullrow), ("date", date), ("time", time), ("month", month), ("sortable", sortable), ("sortedtree", sortedTree), ("sortertree", sorterTree) })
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
            // The small icons' labels (LVM_GETITEMRECT, LVIR_LABEL) and
            // their texts' widths.
            for (int i = 0; i < list.Items.Count; i++)
            {
                var r = list.Items[i].GetBounds(ItemBoundsPortion.Label);
                Program.Log($"item{i} {r.X} {r.Y} {r.Width} {Measured(list.Items[i].Text, list.Font)}");
            }
            // The details view's rows (LVIR_BOUNDS) and their label's
            // text's width and height.
            for (int i = 0; i < details.Items.Count; i++)
            {
                var r = details.Items[i].GetBounds(ItemBoundsPortion.Entire);
                var size = TextRenderer.MeasureText(details.Items[i].Text, details.Font, Size.Empty, TextFormatFlags.NoPadding);
                Program.Log($"drow{i} {r.Y} {r.Height} {size.Width} {size.Height}");
            }
            // LVM_GETSTRINGWIDTH beside GDI's width.
            var strings = new[] { "Wil mm", "A rather long column title" };
            for (int i = 0; i < strings.Length; i++)
                Program.Log($"strw{i} {(int)SendMessage(details.Handle, LVM_GETSTRINGWIDTHW, IntPtr.Zero, strings[i])} {Measured(strings[i], details.Font)} 0 0");
            // The columns' widths, and the widest text of the autosized one.
            Program.Log($"cols {ColumnWidth(0)} {ColumnWidth(1)} {ColumnWidth(2)} {Math.Max(Measured("12 KB", details.Font), Measured("3 MB", details.Font))}");
            // Its column header (LVM_GETHEADER): where it is on the screen
            // and how many titles it has (HDM_GETITEMCOUNT).
            var header = SendMessage(details.Handle, LVM_GETHEADER, IntPtr.Zero, IntPtr.Zero);
            if (header != IntPtr.Zero && GetWindowRect(header, out var hr))
                Program.Log($"header {hr.Left} {hr.Top} {hr.Right - hr.Left} {hr.Bottom - hr.Top}");
            Program.Log($"hcount {(int)SendMessage(header, HDM_GETITEMCOUNT, IntPtr.Zero, IntPtr.Zero)} 0 0 0");
            // What a hit test (LVM_SUBITEMHITTEST) finds in the second
            // row's second column.
            var second = details.Items[1].GetBounds(ItemBoundsPortion.Entire);
            var found = details.HitTest(ColumnWidth(0) + 4, second.Y + second.Height / 2);
            Program.Log($"hit {(found.Item == null ? -1 : found.Item.Index)} {(found.SubItem == null ? -1 : found.Item.SubItems.IndexOf(found.SubItem))} 0 0");
            // The tree's rows (TVM_GETITEMHEIGHT) and the combo's list's
            // (CB_GETITEMHEIGHT) beside the font's cell height (#533, #546);
            // each visible node's text rectangle (TVM_GETITEMRECT) and
            // what a hit test in the middle of the third finds.
            var cell = TextRenderer.MeasureText("Wil", tree.Font, Size.Empty, TextFormatFlags.NoPadding).Height;
            Program.Log($"heights {tree.ItemHeight} {combo.ItemHeight} {cell} 0");
            // Where the combo's own list keeps its items (CB_FINDSTRINGEXACT)
            // and which it has chosen (CB_GETCURSEL): in the order added,
            // the first (#557); and its window's width beside its client
            // area's: no scroll bar of its own (#558).
            Program.Log($"citems {(int)SendMessage(combo.Handle, CB_FINDSTRINGEXACT, (IntPtr)(-1), "Wil mm")} {(int)SendMessage(combo.Handle, CB_FINDSTRINGEXACT, (IntPtr)(-1), "Second item")} {(int)SendMessage(combo.Handle, CB_FINDSTRINGEXACT, (IntPtr)(-1), "Third")} {(int)SendMessage(combo.Handle, CB_GETCURSEL, IntPtr.Zero, IntPtr.Zero)}");
            Program.Log($"cwidth {combo.Width} {combo.ClientSize.Width} {combo.Height} {combo.ClientSize.Height}");
            var nodes = new[] { tree.Nodes[0], tree.Nodes[0].Nodes[0], tree.Nodes[0].Nodes[1], tree.Nodes[1] };
            for (int i = 0; i < nodes.Length; i++)
            {
                var r = nodes[i].Bounds;
                Program.Log($"node{i} {r.X} {r.Y} {r.Width} {r.Height}");
            }
            var third = nodes[2].Bounds;
            var hit = tree.HitTest(third.X + 2, third.Y + third.Height / 2).Node;
            Program.Log($"thit {Array.IndexOf(nodes, hit)} 0 0 0");
            // The reordered list's first row and its header's height.
            var orow = ordered.Items[0].GetBounds(ItemBoundsPortion.Entire);
            var oheader = SendMessage(ordered.Handle, LVM_GETHEADER, IntPtr.Zero, IntPtr.Zero);
            GetWindowRect(oheader, out var ohr);
            Program.Log($"orow {orow.Y} {orow.Height} {ohr.Bottom - ohr.Top} 0");
            // The coloured list's rows (#609).
            var crow = coloured.Items[0].GetBounds(ItemBoundsPortion.Entire);
            Program.Log($"crow {crow.Y} {crow.Height} 0 0");
            var frow = fullrow.Items[0].GetBounds(ItemBoundsPortion.Entire);
            Program.Log($"frow {frow.Y} {frow.Height} 0 0");
            // What the month calendar has where the test clicks it.
            var mhit = month.HitTest(113, 100);
            Program.Log($"mhit {mhit.Time:yyyy-MM-dd} {(int)mhit.HitArea}");
            Program.Log($"dtext {date.Value:yyyy-MM-dd} {time.Value:HH:mm:ss} {month.SelectionStart:yyyy-MM-dd} {month.SelectionEnd:yyyy-MM-dd}");
            Program.Log("font " + box.Font.Name + ", " + tabs.Font.Name + ", " + label.Font.Name + " " + label.Font.SizeInPoints);
            // #677: the Unicode text as Windows gives it back, and where
            // the list's and combo's text is with its width in their font.
            var got = new System.Text.StringBuilder(256);
            foreach (var (name, hwnd) in new[] { ("form", Handle), ("ulabel", uLabel.Handle), ("ubutton", uButton.Handle), ("ucombo", uCombo.Handle) })
            {
                got.Clear();
                GetWindowText(hwnd, got, 256);
                Program.Log($"wtext {name} {(got.ToString() == (name == "form" ? Text : Polish) ? "same" : "differs")} {got}");
            }
            for (int i = 0; i < uList.Items.Count; i++)
            {
                got.Clear();
                SendMessage(uList.Handle, LB_GETTEXT, (IntPtr)i, got);
                Program.Log($"wtext ulist{i} {(got.ToString() == (string)uList.Items[i] ? "same" : "differs")} {got}");
            }
            got.Clear();
            SendMessage(uCombo.Handle, CB_GETLBTEXT, (IntPtr)1, got);
            Program.Log($"wtext ucombo1 {(got.ToString() == (string)uCombo.Items[1] ? "same" : "differs")} {got}");
            foreach (var (name, control, text) in new (string, Control, string)[] { ("ulist", uList, Polish), ("ucombo", uCombo, Polish), ("ulabel", uLabel, Polish) })
            {
                var at = control.PointToScreen(Point.Empty);
                // (Its width whole, without the emoji, and as the code
                // page's '?'s would be.)
                Program.Log($"{name} {at.X} {at.Y} {control.ClientSize.Width} {control.ClientSize.Height} {Measured(text, control.Font)} {Measured(text.Replace(" 😀", ""), control.Font)} {Measured("Za?ó?? g??l? ja?? ??", control.Font)}");
            }
        };
    }

    /// #635: the up-down's UDN_DELTAPOS (iPos, iDelta) and WM_VSCROLL
    /// (the scroll code and the value), as the form hears them.
    protected override void WndProc(ref Message m)
    {
        if (upDown != IntPtr.Zero && m.Msg == 0x4E && Marshal.ReadIntPtr(m.LParam) == upDown && Marshal.ReadInt32(m.LParam, 2 * IntPtr.Size) == UDN_DELTAPOS)
        {
            int at = IntPtr.Size == 8 ? 24 : 12;
            Program.Log($"uddelta {Marshal.ReadInt32(m.LParam, at)} {Marshal.ReadInt32(m.LParam, at + 4)}");
        }
        if (upDown != IntPtr.Zero && m.Msg == 0x115 && m.LParam == upDown)
        {
            long w = (long)m.WParam;
            Program.Log($"udscroll {w & 0xFFFF} {(short)(w >> 16)}");
        }
        base.WndProc(ref m);
    }

    const int TVM_GETNEXTITEM = 0x110A;
    const int TVM_GETBKCOLOR = 0x111F;
    const int TVM_GETTEXTCOLOR = 0x1120;

    /// #724: a tree's top items in the order the tree view keeps them
    /// (TVM_GETNEXTITEM: TVGN_ROOT, then TVGN_NEXT).
    static string NativeOrder(TreeView tree)
    {
        var names = new System.Collections.Generic.List<string>();
        for (var item = SendMessage(tree.Handle, TVM_GETNEXTITEM, IntPtr.Zero, IntPtr.Zero); item != IntPtr.Zero; item = SendMessage(tree.Handle, TVM_GETNEXTITEM, (IntPtr)1, item))
            names.Add(TreeNode.FromHandle(tree, item)?.Text ?? "?");
        return string.Join(" ", names);
    }

    /// #724: orders nodes by their texts' lengths, then ordinally.
    sealed class NodeSorter : System.Collections.IComparer
    {
        public int Compare(object a, object b)
        {
            string x = ((TreeNode)a).Text, y = ((TreeNode)b).Text;
            return x.Length != y.Length ? x.Length.CompareTo(y.Length) : string.CompareOrdinal(x, y);
        }
    }

    /// #712: orders a list's rows by a column, its text (Name) or its
    /// number (Size), up or down.
    sealed class ItemSorter : System.Collections.IComparer
    {
        readonly int column;
        readonly bool descending;
        public ItemSorter(int column, bool descending) { this.column = column; this.descending = descending; }
        public int Compare(object a, object b)
        {
            string x = ((ListViewItem)a).SubItems[column].Text, y = ((ListViewItem)b).SubItems[column].Text;
            int order = column == 1 ? int.Parse(x).CompareTo(int.Parse(y)) : string.Compare(x, y, StringComparison.CurrentCultureIgnoreCase);
            return descending ? -order : order;
        }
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

/// #717: common controls holding text past the code page, and what their
/// W messages give back.
/// A panel that writes the rebar notifications its rebar sends it to
/// the report (#791): "rbn CODE BAND" (BAND for an NMREBAR's).
class NotifyPanel : Panel
{
    public static IntPtr Watched;
    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x4E && Watched != IntPtr.Zero && Marshal.ReadIntPtr(m.LParam) == Watched)
        {
            int code = Marshal.ReadInt32(m.LParam, 2 * IntPtr.Size);
            // NMREBAR's uBand after the NMHDR (padded to a pointer) and dwMask.
            int hdr = IntPtr.Size == 8 ? 24 : 12;
            bool nmrebar = code == -835 || code == -836;
            Program.Log(nmrebar ? $"rbn {code} {Marshal.ReadInt32(m.LParam, hdr + 4)}" : $"rbn {code}");
        }
        base.WndProc(ref m);
    }
}

/// #800: the panel holding the chevron rebar, which writes what that
/// rebar tells it: "cbn -839 BAND ID L T R B" (RBN_CHILDSIZE's rcChild,
/// the child then made 150 wide), "cbn -853 BAND ID MSG STYLE BREAK"
/// (RBN_AUTOBREAK, refused for band "Z"), "cbn -841 BAND L T R B"
/// (RBN_CHEVRONPUSHED's chevron, a popup menu shown below it until it
/// is closed, then "cmenu N").
class ChevronPanel : Panel
{
    public static IntPtr Watched;
    [DllImport("user32.dll")]
    static extern IntPtr CreatePopupMenu();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern bool AppendMenu(IntPtr menu, uint flags, UIntPtr id, string text);
    [DllImport("user32.dll")]
    static extern int TrackPopupMenu(IntPtr menu, uint flags, int x, int y, int reserved, IntPtr hwnd, IntPtr rect);
    [DllImport("user32.dll")]
    static extern bool DestroyMenu(IntPtr menu);
    [DllImport("user32.dll")]
    static extern bool ClientToScreen(IntPtr hwnd, ref Point point);

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x4E && Watched != IntPtr.Zero && Marshal.ReadIntPtr(m.LParam) == Watched)
        {
            int code = Marshal.ReadInt32(m.LParam, 2 * IntPtr.Size);
            int hdr = IntPtr.Size == 8 ? 24 : 12;
            IntPtr l = m.LParam;
            int band = Marshal.ReadInt32(l, hdr), id = Marshal.ReadInt32(l, hdr + 4);
            if (code == -839)
            {
                // NMREBARCHILDSIZE: uBand, wID, rcChild, rcBand.
                int left = Marshal.ReadInt32(l, hdr + 8), top = Marshal.ReadInt32(l, hdr + 12), right = Marshal.ReadInt32(l, hdr + 16), bottom = Marshal.ReadInt32(l, hdr + 20);
                Program.Log($"cbn -839 {band} {(char)id} {left} {top} {right} {bottom}");
                if (id == 'S')
                    Marshal.WriteInt32(l, hdr + 16, left + 150);
            }
            else if (code == -853)
            {
                // NMREBARAUTOBREAK: uBand, wID, lParam, uMsg, fStyleCurrent, fAutoBreak.
                int at = hdr + 8 + IntPtr.Size;
                Program.Log($"cbn -853 {band} {(char)id} {Marshal.ReadInt32(l, at)} {Marshal.ReadInt32(l, at + 4)} {Marshal.ReadInt32(l, at + 8)}");
                if (id == 'Z')
                    Marshal.WriteInt32(l, at + 8, 0);
            }
            else if (code == -841)
            {
                // NMREBARCHEVRON: uBand, wID, lParam, rc, lParamNM.
                int at = hdr + 8 + IntPtr.Size;
                int left = Marshal.ReadInt32(l, at), top = Marshal.ReadInt32(l, at + 4), right = Marshal.ReadInt32(l, at + 8), bottom = Marshal.ReadInt32(l, at + 12);
                Program.Log($"cbn -841 {band} {left} {top} {right} {bottom}");
                var menu = CreatePopupMenu();
                AppendMenu(menu, 0, (UIntPtr)1, "Wide");
                AppendMenu(menu, 0, (UIntPtr)2, "Wider");
                var corner = new Point(left, bottom);
                ClientToScreen(Watched, ref corner);
                int chosen = TrackPopupMenu(menu, 0x100, corner.X, corner.Y, 0, Handle, IntPtr.Zero); // TPM_RETURNCMD
                DestroyMenu(menu);
                Program.Log($"cmenu {chosen}");
            }
            else
                Program.Log($"cbn {code}");
        }
        base.WndProc(ref m);
    }
}

class UnicodeForm : Form
{
    const string Text1 = "Zażółć 😀 漢字";
    const string Text2 = "Żółw ąę 😀 漢字.txt";
    readonly ToolStrip strip = new ToolStrip();
    readonly StatusStrip status = new StatusStrip();
    readonly TreeView tree = new TreeView();
    readonly ListView details = new ListView();
    readonly DateTimePicker date = new DateTimePicker();
    readonly Panel statusHost = new Panel();
    readonly Panel toolHost = new NotifyPanel();
    readonly Panel chevronHost = new ChevronPanel();
    // #729: a WinForms ToolTip (tooltips_class32, TTF_SUBCLASS) on the tree.
    readonly ToolTip tips = new ToolTip();
    IntPtr rawStatus, rawTools, rawRebar, bandTools, dragRebar, chevronRebar, wideButton;

    [StructLayout(LayoutKind.Sequential)]
    struct TVITEM { public uint mask; public IntPtr hItem; public uint state, stateMask; public IntPtr pszText; public int cchTextMax, iImage, iSelectedImage, cChildren; public IntPtr lParam; }
    [StructLayout(LayoutKind.Sequential)]
    struct LVITEM { public uint mask; public int iItem, iSubItem; public uint state, stateMask; public IntPtr pszText; public int cchTextMax, iImage; public IntPtr lParam; public int iIndent, iGroupId; public uint cColumns; public IntPtr puColumns, piColFmt; public int iGroup; }
    [StructLayout(LayoutKind.Sequential)]
    struct LVCOLUMN { public uint mask; public int fmt, cx; public IntPtr pszText; public int cchTextMax, iSubItem, iImage, iOrder, cxMin, cxDefault, cxIdeal; }
    [StructLayout(LayoutKind.Sequential)]
    struct HDITEM { public uint mask; public int cxy; public IntPtr pszText, hbm; public int cchTextMax, fmt; public IntPtr lParam; public int iImage, iOrder; public uint type; public IntPtr pvFilter; public uint state; }
    [StructLayout(LayoutKind.Sequential)]
    struct TBBUTTON { public int iBitmap, idCommand; public byte fsState, fsStyle; public IntPtr dwData, iString; }
    [StructLayout(LayoutKind.Sequential)]
    struct TBBUTTONINFO { public uint cbSize, dwMask; public int idCommand, iImage; public byte fsState, fsStyle; public ushort cx; public IntPtr lParam, pszText; public int cchText; }
    [StructLayout(LayoutKind.Sequential)]
    struct REBARBANDINFO { public uint cbSize, fMask, fStyle; public int clrFore, clrBack; public IntPtr lpText; public uint cch; public int iImage; public IntPtr hwndChild; public uint cxMinChild, cyMinChild, cx; public IntPtr hbmBack; public uint wID, cyChild, cyMaxChild, cyIntegral, cxIdeal; public IntPtr lParam; public uint cxHeader; public int l, t, r, b; public uint uChevronState; }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr CreateWindowEx(int exStyle, string className, string title, int style, int x, int y, int width, int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, string lparam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowText(IntPtr hwnd, System.Text.StringBuilder text, int capacity);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref TVITEM lparam);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref LVITEM lparam);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref LVCOLUMN lparam);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref HDITEM lparam);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref TBBUTTON lparam);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref TBBUTTONINFO lparam);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref REBARBANDINFO lparam);
    const int WS_CHILD = 0x40000000, WS_VISIBLE = 0x10000000, CCS_NORESIZE = 0x4, CCS_NOPARENTALIGN = 0x8, CCS_NODIVIDER = 0x40, RBS_VARHEIGHT = 0x200, RBS_BANDBORDERS = 0x400, RBS_DBLCLKTOGGLE = 0x8000;
    [DllImport("uxtheme.dll", CharSet = CharSet.Unicode)]
    static extern int SetWindowTheme(IntPtr hwnd, string app, string idList);
    [DllImport("user32.dll")]
    static extern int GetWindowLong(IntPtr hwnd, int index);
    [DllImport("gdi32.dll")]
    static extern IntPtr CreateBitmap(int width, int height, uint planes, uint bitsPerPixel, int[] bits);
    [DllImport("user32.dll")]
    static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")]
    static extern int ReleaseDC(IntPtr hwnd, IntPtr hdc);
    [DllImport("gdi32.dll")]
    static extern IntPtr SelectObject(IntPtr hdc, IntPtr obj);
    [DllImport("gdi32.dll", CharSet = CharSet.Unicode)]
    static extern bool GetTextExtentPoint32W(IntPtr hdc, string text, int length, out Size size);
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")]
    static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref RECT lparam);
    [StructLayout(LayoutKind.Sequential)]
    struct RBHITTESTINFO { public int x, y; public uint flags; public int iBand; }
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wparam, ref RBHITTESTINFO lparam);
    /// The raw toolbar's and rebar's font (#750): Segoe UI at 14 points.
    readonly IntPtr bigFont = new Font("Segoe UI", 14f).ToHfont();
    const int TBSTYLE_LIST = 0x1000, TBSTYLE_FLAT = 0x800, TBSTYLE_TRANSPARENT = 0x8000, BTNS_SHOWTEXT = 0x40, BTNS_AUTOSIZE = 0x10;
    /// The raw toolbar's panel colour, which shows through the toolbar
    /// (TBSTYLE_TRANSPARENT, #769).
    public static readonly Color ToolHostColour = Color.FromArgb(0xC8, 0xE6, 0xFF);
    /// The rebar's text and background colours (COLORREFs, #779): dark
    /// red, orange.
    const int BandText = 0x0000C0, BandBack = 0x0078C8FF;

    /// A buffer of 256 UTF-16 characters, zeroed.
    static IntPtr Buffer()
    {
        var at = Marshal.AllocHGlobal(512);
        for (int i = 0; i < 512; i++) Marshal.WriteByte(at, i, 0);
        return at;
    }

    /// What a buffer holds, freed.
    static string Take(IntPtr at)
    {
        var text = Marshal.PtrToStringUni(at);
        Marshal.FreeHGlobal(at);
        return text;
    }

    static void Check(string name, string got, string want) => Program.Log($"wtext {name} {(got == want ? "same" : "differs")} {got}");

    public UnicodeForm()
    {
        Text = "OTW Unicode " + Text1;
        StartPosition = FormStartPosition.Manual;
        Location = new Point(40, 40);
        ClientSize = new Size(640, 640);
        strip.Items.Add(new ToolStripButton(Text1) { DisplayStyle = ToolStripItemDisplayStyle.Text, ToolTipText = Text2 });
        status.Items.Add(new ToolStripStatusLabel(Text1));
        tree.Location = new Point(10, 40);
        tree.Size = new Size(200, 120);
        var root = tree.Nodes.Add(Text1);
        root.Nodes.Add(Text2);
        root.Expand();
        tips.SetToolTip(tree, Text2);
        details.Location = new Point(220, 40);
        details.Size = new Size(410, 120);
        details.View = View.Details;
        details.Columns.Add(Text1, 200);
        details.Columns.Add("Kolumna ąę 漢", 180);
        details.Items.Add(new ListViewItem(new[] { Text2, "漢字 ż 😀" }));
        date.Location = new Point(10, 170);
        date.Width = 300;
        date.Format = DateTimePickerFormat.Custom;
        date.CustomFormat = "'Zażółć 漢字' yyyy-MM-dd";
        date.Value = new DateTime(2026, 12, 17);
        statusHost.Location = new Point(10, 210);
        statusHost.Size = new Size(620, 60);
        toolHost.Location = new Point(10, 280);
        toolHost.Size = new Size(620, 236);
        toolHost.BackColor = ToolHostColour;
        chevronHost.Location = new Point(10, 522);
        chevronHost.Size = new Size(620, 90);
        Controls.AddRange(new Control[] { strip, status, tree, details, date, statusHost, toolHost, chevronHost });
        KeyDown += (s, e) => { if (e.KeyCode == Keys.Escape) Close(); };
        KeyPreview = true;
        Shown += (s, e) =>
        {
            Program.Log("shown");
            // A raw status bar along its panel's bottom, two parts.
            rawStatus = CreateWindowEx(0, "msctls_statusbar32", "", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, statusHost.Handle, (IntPtr)600, IntPtr.Zero, IntPtr.Zero);
            var edges = Marshal.AllocHGlobal(8);
            Marshal.WriteInt32(edges, 0, 300);
            Marshal.WriteInt32(edges, 4, -1);
            SendMessage(rawStatus, 0x404, (IntPtr)2, edges); // SB_SETPARTS
            Marshal.FreeHGlobal(edges);
            SendMessage(rawStatus, 0x40B, IntPtr.Zero, Text1); // SB_SETTEXTW
            SendMessage(rawStatus, 0x40B, (IntPtr)1, "\t" + Text2);
            // A raw toolbar with text buttons (TBSTYLE_LIST) in its panel:
            // one names its text by a string pointer, one by TB_ADDSTRINGW's index.
            // #769: transparent: its panel's colour shows round its buttons.
            rawTools = CreateWindowEx(0, "ToolbarWindow32", "", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_FLAT | TBSTYLE_LIST | TBSTYLE_TRANSPARENT, 0, 0, 620, 46, toolHost.Handle, (IntPtr)601, IntPtr.Zero, IntPtr.Zero);
            // #750: the toolbar and the rebar in a big font (WM_SETFONT).
            SendMessage(rawTools, 0x30, bigFont, (IntPtr)1);
            SendMessage(rawTools, 0x41E, (IntPtr)Marshal.SizeOf<TBBUTTON>(), IntPtr.Zero); // TB_BUTTONSTRUCTSIZE
            int index = (int)SendMessage(rawTools, 0x44D, IntPtr.Zero, Text2 + "\0"); // TB_ADDSTRINGW
            var text = Marshal.StringToHGlobalUni(Text1);
            var first = new TBBUTTON { iBitmap = -2, idCommand = 701, fsState = 4, fsStyle = (byte)(BTNS_SHOWTEXT | BTNS_AUTOSIZE), iString = text };
            SendMessage(rawTools, 0x444, (IntPtr)1, ref first); // TB_ADDBUTTONSW
            var second = new TBBUTTON { iBitmap = -2, idCommand = 702, fsState = 4, fsStyle = (byte)(BTNS_SHOWTEXT | BTNS_AUTOSIZE), iString = (IntPtr)index };
            SendMessage(rawTools, 0x444, (IntPtr)1, ref second);
            Marshal.FreeHGlobal(text);
            // #769: the second button marked (TB_MARKBUTTON).
            Program.Log($"tmark {(int)SendMessage(rawTools, 0x406, (IntPtr)702, (IntPtr)1)} {(int)SendMessage(rawTools, 0x40E, (IntPtr)702, IntPtr.Zero)}");
            // A raw rebar with one band named in Unicode. #790: etched
            // lines between its bands and rows (RBS_BANDBORDERS), rows of
            // their own heights (RBS_VARHEIGHT).
            rawRebar = CreateWindowEx(0, "ReBarWindow32", "", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | RBS_VARHEIGHT | RBS_BANDBORDERS, 0, 50, 620, 82, toolHost.Handle, (IntPtr)602, IntPtr.Zero, IntPtr.Zero);
            // #779: unthemed, so that its bands' colours show (a themed
            // rebar draws the theme's background instead).
            SetWindowTheme(rawRebar, "", "");
            SendMessage(rawRebar, 0x30, bigFont, (IntPtr)1);
            // #779: its first band's label in the bar's text colour (RB_SETTEXTCOLOR).
            Program.Log($"rtextold {(int)SendMessage(rawRebar, 0x415, IntPtr.Zero, (IntPtr)BandText)}");
            var bandText = Marshal.StringToHGlobalUni(Text1);
            var band = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x4 | 0x100, lpText = bandText, wID = 1 }; // RBBIM_TEXT, RBBIM_ID
            SendMessage(rawRebar, 0x40A, (IntPtr)(-1), ref band); // RB_INSERTBANDW
            Marshal.FreeHGlobal(bandText);
            // #779, #780: a second band in the bar's background colour
            // (RB_SETBKCOLOR) holding a flat toolbar, which Windows makes
            // transparent: the band's colour shows round its button. A
            // third band tiled with a bitmap (hbmBack, RBBS_FIXEDBMP).
            // Both fixed (RBBS_FIXEDSIZE): the first keeps no gripper.
            SendMessage(rawRebar, 0x413, IntPtr.Zero, (IntPtr)BandBack); // RB_SETBKCOLOR
            bandTools = CreateWindowEx(0, "ToolbarWindow32", "", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_FLAT | TBSTYLE_LIST, 0, 0, 120, 24, rawRebar, (IntPtr)603, IntPtr.Zero, IntPtr.Zero);
            Program.Log($"tflat {((GetWindowLong(bandTools, -16) & TBSTYLE_TRANSPARENT) != 0 ? 1 : 0)}");
            SendMessage(bandTools, 0x41E, (IntPtr)Marshal.SizeOf<TBBUTTON>(), IntPtr.Zero); // TB_BUTTONSTRUCTSIZE
            var abText = Marshal.StringToHGlobalUni("Ab");
            var ab = new TBBUTTON { iBitmap = -2, idCommand = 711, fsState = 4, fsStyle = (byte)(BTNS_SHOWTEXT | BTNS_AUTOSIZE), iString = abText };
            SendMessage(bandTools, 0x444, (IntPtr)1, ref ab); // TB_ADDBUTTONSW
            Marshal.FreeHGlobal(abText);
            var toolBand = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x1 | 0x10 | 0x20 | 0x100, fStyle = 0x2, hwndChild = bandTools, cxMinChild = 120, cyMinChild = 24, wID = 2 }; // RBBIM_STYLE, CHILD, CHILDSIZE, ID; RBBS_FIXEDSIZE
            SendMessage(rawRebar, 0x40A, (IntPtr)(-1), ref toolBand);
            var tiles = new int[64];
            for (int i = 0; i < 64; i++) tiles[i] = ((i % 8) + (i / 8)) % 2 == 0 ? 0xFF0000 : 0x0000FF;
            var bitmapBand = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x1 | 0x20 | 0x80 | 0x100, fStyle = 0x2 | 0x20, hbmBack = CreateBitmap(8, 8, 1, 32, tiles), cxMinChild = 60, cyMinChild = 24, wID = 3 }; // RBBIM_BACKGROUND; RBBS_FIXEDBMP
            SendMessage(rawRebar, 0x40A, (IntPtr)(-1), ref bitmapBand);
            // #790: a fourth band on a row of its own (RBBS_BREAK), fixed
            // but with a gripper (RBBS_GRIPPERALWAYS), labelled.
            var rowText = Marshal.StringToHGlobalUni("Wiersz 2");
            var rowBand = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x1 | 0x4 | 0x20 | 0x100, fStyle = 0x1 | 0x2 | 0x80, lpText = rowText, cxMinChild = 0, cyMinChild = 20, wID = 4 }; // RBBS_BREAK | RBBS_FIXEDSIZE | RBBS_GRIPPERALWAYS
            SendMessage(rawRebar, 0x40A, (IntPtr)(-1), ref rowBand);
            Marshal.FreeHGlobal(rowText);
            // #791: a rebar whose bands are dragged: three movable bands
            // ("Aa", "Bb", "Cc" on a row of its own), unthemed, a
            // double click on a header toggling it (RBS_DBLCLKTOGGLE).
            dragRebar = CreateWindowEx(0, "ReBarWindow32", "", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | RBS_VARHEIGHT | RBS_BANDBORDERS | RBS_DBLCLKTOGGLE, 0, 140, 620, 90, toolHost.Handle, (IntPtr)604, IntPtr.Zero, IntPtr.Zero);
            SetWindowTheme(dragRebar, "", "");
            NotifyPanel.Watched = dragRebar;
            foreach (var (label, style) in new[] { ("Aa", 0u), ("Bb", 0u), ("Cc", 1u) }) // RBBS_BREAK
            {
                var at = Marshal.StringToHGlobalUni(label);
                var info = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x1 | 0x4 | 0x20 | 0x100, fStyle = style, lpText = at, cxMinChild = 60, cyMinChild = 20, wID = (uint)label[0] };
                SendMessage(dragRebar, 0x40A, (IntPtr)(-1), ref info);
                Marshal.FreeHGlobal(at);
            }
            DragReport("dstart");
            FormClosing += (_, _) => DragReport("dend");
            // #800: a rebar whose first band ("Sh") holds a button and is
            // narrower than its ideal size (a chevron, RBBS_USECHEVRON);
            // the second ("Br") does not fit beside it (an automatic
            // break), nor the third ("Zz") beside that (a break refused).
            chevronRebar = CreateWindowEx(0, "ReBarWindow32", "", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | RBS_VARHEIGHT | RBS_BANDBORDERS, 0, 0, 620, 90, chevronHost.Handle, (IntPtr)605, IntPtr.Zero, IntPtr.Zero);
            SetWindowTheme(chevronRebar, "", "");
            ChevronPanel.Watched = chevronRebar;
            wideButton = CreateWindowEx(0, "BUTTON", "Wide", WS_CHILD | WS_VISIBLE, 0, 0, 100, 22, chevronRebar, (IntPtr)606, IntPtr.Zero, IntPtr.Zero);
            foreach (var (label, child, min, ideal, style) in new[] { ("Sh", wideButton, 100u, 900u, 0x200u), ("Br", IntPtr.Zero, 480u, 0u, 0u), ("Zz", IntPtr.Zero, 200u, 0u, 0u) })
            {
                var at = Marshal.StringToHGlobalUni(label);
                // RBBIM_STYLE, TEXT, CHILD, CHILDSIZE, ID, IDEALSIZE.
                var info = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x1 | 0x4 | 0x20 | 0x100 | 0x200 | (child != IntPtr.Zero ? 0x10u : 0u), fStyle = style, lpText = at, hwndChild = child, cxMinChild = min, cyMinChild = 22, cxIdeal = ideal, wID = (uint)label[0] };
                SendMessage(chevronRebar, 0x40A, (IntPtr)(-1), ref info);
                Marshal.FreeHGlobal(at);
            }
            ChevronReport();
            Report();
        };
    }

    /// #800: the chevron rebar's rows, its bands' places ("cband N L T R
    /// B"), its button's ("cchild L T R B", the bar's client
    /// coordinates) and what RB_HITTEST finds 5 pixels from the right of
    /// its first band ("chit FLAGS BAND").
    void ChevronReport()
    {
        Program.Log($"crows {(int)SendMessage(chevronRebar, 0x40D, IntPtr.Zero, IntPtr.Zero)}");
        var first = new RECT();
        for (int i = 0; i < 3; i++)
        {
            var rect = new RECT();
            SendMessage(chevronRebar, 0x409, (IntPtr)i, ref rect); // RB_GETRECT
            if (i == 0) first = rect;
            Program.Log($"cband {i} {rect.Left} {rect.Top} {rect.Right} {rect.Bottom}");
        }
        GetWindowRect(wideButton, out var button);
        GetWindowRect(chevronRebar, out var bar);
        Program.Log($"cchild {button.Left - bar.Left} {button.Top - bar.Top} {button.Right - bar.Left} {button.Bottom - bar.Top}");
        var hit = new RBHITTESTINFO { x = first.Right - 7, y = (first.Top + first.Bottom) / 2 };
        SendMessage(chevronRebar, 0x408, IntPtr.Zero, ref hit);
        Program.Log($"chit {hit.x} {hit.y} {hit.flags} {hit.iBand}");
    }

    /// #791: the drag rebar's rows (RB_GETROWCOUNT), its bands' places
    /// (RB_GETRECT, the bar's client coordinates, wID) and what
    /// RB_HITTEST finds at points on its first row.
    void DragReport(string name)
    {
        Program.Log($"{name} rows {(int)SendMessage(dragRebar, 0x40D, IntPtr.Zero, IntPtr.Zero)}");
        for (int i = 0; i < 3; i++)
        {
            var rect = new RECT();
            SendMessage(dragRebar, 0x409, (IntPtr)i, ref rect); // RB_GETRECT
            var id = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x100 | 0x1 };
            SendMessage(dragRebar, 0x41C, (IntPtr)i, ref id);
            Program.Log($"{name} band {i} {rect.Left} {rect.Top} {rect.Right} {rect.Bottom} {(char)id.wID} {id.fStyle}");
        }
        foreach (var x in new[] { 3, 12, 100, 300 })
        {
            var hit = new RBHITTESTINFO { x = x, y = 10 };
            int band = (int)SendMessage(dragRebar, 0x408, IntPtr.Zero, ref hit); // RB_HITTEST
            Program.Log($"{name} hit {x} 10 {hit.flags} {hit.iBand} {band}");
        }
    }

    void Report()
    {
        // The tree's root (TVM_GETITEMW) and its child.
        var root = tree.Nodes[0];
        foreach (var (name, node, want) in new[] { ("tree0", root, Text1), ("tree1", root.Nodes[0], Text2) })
        {
            var item = new TVITEM { mask = 0x1 | 0x10, hItem = node.Handle, pszText = Buffer(), cchTextMax = 256 };
            SendMessage(tree.Handle, 0x113E, IntPtr.Zero, ref item); // TVM_GETITEMW
            Check(name, Take(item.pszText), want);
        }
        // The list's label and subitem (LVM_GETITEMTEXTW), its column
        // titles (LVM_GETCOLUMNW) and its header's (HDM_GETITEMW).
        foreach (var (name, sub, want) in new[] { ("item0", 0, Text2), ("item1", 1, "漢字 ż 😀") })
        {
            var item = new LVITEM { iSubItem = sub, pszText = Buffer(), cchTextMax = 256 };
            SendMessage(details.Handle, 0x1073, IntPtr.Zero, ref item); // LVM_GETITEMTEXTW
            Check(name, Take(item.pszText), want);
        }
        var header = SendMessage(details.Handle, 0x101F, IntPtr.Zero, IntPtr.Zero); // LVM_GETHEADER
        for (int i = 0; i < 2; i++)
        {
            var column = new LVCOLUMN { mask = 0x4, pszText = Buffer(), cchTextMax = 256 };
            SendMessage(details.Handle, 0x105F, (IntPtr)i, ref column); // LVM_GETCOLUMNW
            Check($"column{i}", Take(column.pszText), details.Columns[i].Text);
            var hd = new HDITEM { mask = 0x2, pszText = Buffer(), cchTextMax = 256 };
            SendMessage(header, 0x120B, (IntPtr)i, ref hd); // HDM_GETITEMW
            Check($"header{i}", Take(hd.pszText), details.Columns[i].Text);
        }
        // The raw status bar's parts (SB_GETTEXTW, SB_GETTEXTLENGTHW).
        for (int i = 0; i < 2; i++)
        {
            var at = Buffer();
            int got = (int)SendMessage(rawStatus, 0x40D, (IntPtr)i, at); // SB_GETTEXTW
            int length = (int)SendMessage(rawStatus, 0x40C, (IntPtr)i, IntPtr.Zero) & 0xFFFF; // SB_GETTEXTLENGTHW
            var want = i == 0 ? Text1 : "\t" + Text2;
            Check($"status{i}", Take(at), want);
            Program.Log($"slength{i} {got & 0xFFFF} {length} {want.Length}");
        }
        // The raw toolbar's buttons (TB_GETBUTTONTEXTW, TB_GETBUTTONINFOW).
        foreach (var (name, command, want) in new[] { ("tool0", 701, Text1), ("tool1", 702, Text2) })
        {
            var at = Buffer();
            int length = (int)SendMessage(rawTools, 0x44B, (IntPtr)command, at); // TB_GETBUTTONTEXTW
            Check(name, Take(at), want);
            Program.Log($"tlength {name} {length} {want.Length}");
            var info = new TBBUTTONINFO { cbSize = (uint)Marshal.SizeOf<TBBUTTONINFO>(), dwMask = 0x2, pszText = Buffer(), cchText = 256 };
            SendMessage(rawTools, 0x43F, (IntPtr)command, ref info); // TB_GETBUTTONINFOW
            Check(name + "info", Take(info.pszText), want);
        }
        // The rebar's band (RB_GETBANDINFOW).
        var band = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x4, lpText = Buffer(), cch = 256 };
        SendMessage(rawRebar, 0x41C, IntPtr.Zero, ref band); // RB_GETBANDINFOW
        Check("band", Take(band.lpText), Text1);
        // #750: the font each keeps (WM_GETFONT), the toolbar's button
        // size (TB_GETBUTTONSIZE) and the band's header (cxHeader) and the
        // bar's height (RB_GETBARHEIGHT), beside GDI's measures of the
        // labels in that font (GetTextExtentPoint32W).
        Program.Log($"tfont {(SendMessage(rawTools, 0x31, IntPtr.Zero, IntPtr.Zero) == bigFont ? "same" : "differs")}");
        Program.Log($"rfont {(SendMessage(rawRebar, 0x31, IntPtr.Zero, IntPtr.Zero) == bigFont ? "same" : "differs")}");
        int size = (int)SendMessage(rawTools, 0x43A, IntPtr.Zero, IntPtr.Zero);
        Program.Log($"tsize {size & 0xFFFF} {size >> 16}");
        // Where its buttons are on the screen (TB_GETITEMRECT beside the
        // toolbar's window), for the hot button's check (#751).
        GetWindowRect(rawTools, out var tools);
        for (int i = 0; i < 2; i++)
        {
            var item = new RECT();
            SendMessage(rawTools, 0x41D, (IntPtr)i, ref item); // TB_GETITEMRECT
            Program.Log($"tbutton{i} {tools.Left + item.Left} {tools.Top + item.Top} {tools.Left + item.Right} {tools.Top + item.Bottom}");
        }
        var screen = GetDC(IntPtr.Zero);
        var old = SelectObject(screen, bigFont);
        foreach (var (name, text) in new[] { ("textent1", Text1), ("textent2", Text2) })
        {
            GetTextExtentPoint32W(screen, text, text.Length, out var extent);
            Program.Log($"{name} {extent.Width} {extent.Height}");
        }
        SelectObject(screen, old);
        ReleaseDC(IntPtr.Zero, screen);
        var headerInfo = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x800 }; // RBBIM_HEADERSIZE
        SendMessage(rawRebar, 0x41C, IntPtr.Zero, ref headerInfo);
        Program.Log($"rheader {headerInfo.cxHeader} {(int)SendMessage(rawRebar, 0x41B, IntPtr.Zero, IntPtr.Zero)}");
        // #779: the bands' colours (RB_GETBANDINFOW's RBBIM_COLORS) and
        // where they are on the screen (RB_GETRECT), the band's toolbar's
        // button (TB_GETITEMRECT).
        GetWindowRect(rawRebar, out var bar);
        // #790: its rows (RB_GETROWCOUNT).
        Program.Log($"rrows {(int)SendMessage(rawRebar, 0x40D, IntPtr.Zero, IntPtr.Zero)}");
        for (int i = 0; i < 4; i++)
        {
            var colours = new REBARBANDINFO { cbSize = (uint)Marshal.SizeOf<REBARBANDINFO>(), fMask = 0x2 };
            SendMessage(rawRebar, 0x41C, (IntPtr)i, ref colours);
            var rect = new RECT();
            SendMessage(rawRebar, 0x409, (IntPtr)i, ref rect); // RB_GETRECT
            Program.Log($"rband{i} {bar.Left + rect.Left} {bar.Top + rect.Top} {bar.Left + rect.Right} {bar.Top + rect.Bottom} {colours.clrFore} {colours.clrBack}");
        }
        GetWindowRect(bandTools, out var inBand);
        var abRect = new RECT();
        SendMessage(bandTools, 0x41D, IntPtr.Zero, ref abRect);
        Program.Log($"fbutton {inBand.Left + abRect.Left} {inBand.Top + abRect.Top} {inBand.Left + abRect.Right} {inBand.Top + abRect.Bottom} {inBand.Right} {inBand.Bottom}");
        // The date picker's text (WM_GETTEXT).
        var shown = new System.Text.StringBuilder(256);
        GetWindowText(date.Handle, shown, 256);
        Check("date", shown.ToString(), "Zażółć 漢字 2026-12-17");
        var places = new (string, Control)[] { ("form", this), ("strip", strip), ("status", status), ("tree", tree), ("details", details), ("date", date), ("rawstatus", statusHost), ("rawtools", toolHost) };
        foreach (var (name, control) in places)
        {
            var at = control.PointToScreen(Point.Empty);
            Program.Log($"{name} {at.X} {at.Y} {control.ClientSize.Width} {control.ClientSize.Height}");
        }
    }
}
