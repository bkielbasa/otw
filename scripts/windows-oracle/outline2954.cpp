// What GdipWindingModeOutline makes of a path (#2954): SumatraPDF calls
// it (GraphicsPath::Outline) on the rectangles of a text selection or a
// search hit before it draws their border.
//
//   cl /nologo /W3 /EHsc /MT outline2954.cpp gdiplus.lib
//
// Prints for each case `CASE: status S fill F count N` and then the
// points of the path after the call, `  X Y type T` each (type in hex).
#include <windows.h>
#include <gdiplus.h>
#include <stdio.h>

using namespace Gdiplus;

static void show(const char *name, GraphicsPath &path, Status status)
{
    int count = path.GetPointCount();
    printf("%s: status %d fill %d count %d\n", name, (int)status, (int)path.GetFillMode(), count);
    if (count <= 0) return;
    PointF *points = new PointF[count];
    BYTE *types = new BYTE[count];
    path.GetPathPoints(points, count);
    path.GetPathTypes(types, count);
    for (int i = 0; i < count; i++) printf("  %.3f %.3f type %02x\n", points[i].X, points[i].Y, types[i]);
    delete[] points;
    delete[] types;
}

static void rects(const char *name, FillMode mode, const RectF *list, int count, Matrix *matrix, REAL flatness)
{
    GraphicsPath path(mode);
    for (int i = 0; i < count; i++) path.AddRectangle(list[i]);
    Status status = path.Outline(matrix, flatness);
    show(name, path, status);
}

int main()
{
    GdiplusStartupInput input;
    ULONG_PTR token;
    GdiplusStartup(&token, &input, NULL);
    {
        const RectF one[] = {RectF(10, 20, 100, 50)};
        rects("one rectangle", FillModeWinding, one, 1, NULL, 0.2f);
        const RectF stacked[] = {RectF(0, 0, 100, 20), RectF(0, 20, 80, 20)};
        rects("two stacked, touching", FillModeWinding, stacked, 2, NULL, 0.2f);
        const RectF lines[] = {RectF(0, 0, 200, 16), RectF(0, 16, 150, 16), RectF(0, 32, 180, 16)};
        rects("three lines, touching", FillModeWinding, lines, 3, NULL, 0.2f);
        const RectF lapping[] = {RectF(0, 0, 200, 18), RectF(0, 16, 150, 18)};
        rects("two lines, overlapping", FillModeWinding, lapping, 2, NULL, 0.2f);
        const RectF crossing[] = {RectF(0, 0, 100, 100), RectF(50, 50, 100, 100)};
        rects("two overlapping at a corner", FillModeWinding, crossing, 2, NULL, 0.2f);
        rects("two overlapping at a corner, alternate", FillModeAlternate, crossing, 2, NULL, 0.2f);
        const RectF nested[] = {RectF(0, 0, 100, 100), RectF(25, 25, 50, 50)};
        rects("nested", FillModeWinding, nested, 2, NULL, 0.2f);
        rects("nested, alternate", FillModeAlternate, nested, 2, NULL, 0.2f);
        const RectF apart[] = {RectF(0, 0, 10, 10), RectF(20, 0, 10, 10)};
        rects("two apart", FillModeWinding, apart, 2, NULL, 0.2f);
        const RectF same[] = {RectF(0, 0, 10, 10), RectF(0, 0, 10, 10)};
        rects("the same twice", FillModeWinding, same, 2, NULL, 0.2f);
        Matrix doubled(2, 0, 0, 2, 5, 7);
        rects("two stacked, matrix 2 2 +5 +7", FillModeWinding, stacked, 2, &doubled, 0.2f);
        rects("two stacked, flatness 0", FillModeWinding, stacked, 2, NULL, 0.0f);
    }
    {
        // A rectangle with one inside it drawn the other way round.
        GraphicsPath path(FillModeWinding);
        path.AddRectangle(RectF(0, 0, 100, 100));
        const PointF hole[] = {PointF(25, 25), PointF(25, 75), PointF(75, 75), PointF(75, 25)};
        path.AddPolygon(hole, 4);
        Status status = path.Outline(NULL, 0.2f);
        show("a hole", path, status);
    }
    {
        GraphicsPath path(FillModeWinding);
        Status status = path.Outline(NULL, 0.2f);
        show("empty", path, status);
    }
    {
        GraphicsPath path(FillModeWinding);
        const PointF open[] = {PointF(0, 0), PointF(100, 0), PointF(100, 100)};
        path.AddLines(open, 3);
        Status status = path.Outline(NULL, 0.2f);
        show("an open figure of two lines", path, status);
    }
    {
        GraphicsPath path(FillModeWinding);
        const PointF triangle[] = {PointF(0, 0), PointF(100, 0), PointF(50, 80)};
        path.AddPolygon(triangle, 3);
        path.AddRectangle(RectF(40, 20, 100, 20));
        Status status = path.Outline(NULL, 0.2f);
        show("a triangle and a rectangle across it", path, status);
    }
    {
        GraphicsPath path(FillModeWinding);
        path.AddEllipse(RectF(0, 0, 100, 50));
        Status status = path.Outline(NULL, 0.2f);
        int count = path.GetPointCount();
        RectF bounds;
        path.GetBounds(&bounds);
        BYTE types[4096];
        int beziers = 0;
        if (count > 0 && count <= 4096) {
            path.GetPathTypes(types, count);
            for (int i = 0; i < count; i++) if ((types[i] & 7) == 3) beziers++;
        }
        printf("an ellipse: status %d fill %d count %d beziers %d bounds %.3f %.3f %.3f %.3f\n", (int)status, (int)path.GetFillMode(), count, beziers, bounds.X, bounds.Y,
               bounds.Width, bounds.Height);
    }
    GdiplusShutdown(token);
    return 0;
}
