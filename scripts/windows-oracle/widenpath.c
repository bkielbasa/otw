/* WidenPath on real Windows (#325): for each case below, build a path,
 * widen it with the case's pen and print GetPath's points and types.
 *
 * Built and run on a GitHub Actions Windows runner (see README.md in this
 * folder); its output is Rust source, the cases with what Windows made of
 * them, kept as crates/otw-win32-core/src/win32/gdipath/widen_windows.rs.
 *
 *     cl /nologo /W3 widenpath.c gdi32.lib user32.lib
 *     widenpath.exe > widen_windows.rs
 */
#include <windows.h>
#include <stdio.h>

enum { EXT, PLAIN, EXT_COSMETIC, EXT_USER, EXT_USER_ODD };
enum { F_POLYLINE, F_POLYGON, F_POLYLINE_CLOSE, F_POLYBEZIER, F_RECT, F_ELLIPSE, F_TWO, F_OPEN_PATH, F_ROUNDRECT, F_CHORD, F_PIE, F_ARC };
enum { MAP_NONE, MAP_ISO2, MAP_ANISO21, MAP_WORLD2, MAP_ADVANCED };
static const char *pen_names[] = { "Ext", "Plain", "ExtCosmetic", "ExtUser", "ExtUserOdd" };
static const char *figure_names[] = { "Polyline", "Polygon", "PolylineClose", "PolyBezier", "Rectangle", "Ellipse", "Two", "Open", "RoundRect", "Chord", "Pie", "Arc" };
static const char *map_names[] = { "None", "Iso2", "Aniso21", "World2", "Advanced" };

typedef struct {
    const char *name;
    int pen;
    DWORD style;
    int width;
    int miter; /* 0: the default (10) */
    int map;
    int figure;
    int n;
    POINT pts[8];
} Case;

#define G PS_GEOMETRIC
#define FLAT PS_ENDCAP_FLAT
#define SQUARE PS_ENDCAP_SQUARE
#define ROUND PS_ENDCAP_ROUND
#define MITER PS_JOIN_MITER
#define BEVEL PS_JOIN_BEVEL
#define JROUND PS_JOIN_ROUND

#define L_SMALL 3, { { 10, 10 }, { 20, 10 }, { 20, 20 } }
#define L_BIG 3, { { 20, 20 }, { 100, 20 }, { 100, 100 } }
#define ACUTE 3, { { 10, 10 }, { 100, 10 }, { 10, 18 } }
#define ZIGZAG 5, { { 10, 10 }, { 40, 10 }, { 40, 40 }, { 70, 40 }, { 70, 10 } }
#define SQUARE_SMALL 4, { { 10, 10 }, { 20, 10 }, { 20, 20 }, { 10, 20 } }
#define SQUARE_BIG 4, { { 20, 20 }, { 80, 20 }, { 80, 80 }, { 20, 80 } }

static const Case cases[] = {
    /* An L of 4 and of 10: every cap with every join. */
    { "l4_flat_miter", EXT, G | FLAT | MITER, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_flat_bevel", EXT, G | FLAT | BEVEL, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_flat_round", EXT, G | FLAT | JROUND, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_square_miter", EXT, G | SQUARE | MITER, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_square_bevel", EXT, G | SQUARE | BEVEL, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_square_round", EXT, G | SQUARE | JROUND, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_round_miter", EXT, G | ROUND | MITER, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_round_bevel", EXT, G | ROUND | BEVEL, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l4_round_round", EXT, G | ROUND | JROUND, 4, 0, MAP_NONE, F_POLYLINE, L_SMALL },
    { "l10_flat_miter", EXT, G | FLAT | MITER, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_flat_bevel", EXT, G | FLAT | BEVEL, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_flat_round", EXT, G | FLAT | JROUND, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_square_miter", EXT, G | SQUARE | MITER, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_square_bevel", EXT, G | SQUARE | BEVEL, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_square_round", EXT, G | SQUARE | JROUND, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_round_miter", EXT, G | ROUND | MITER, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_round_bevel", EXT, G | ROUND | BEVEL, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l10_round_round", EXT, G | ROUND | JROUND, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    /* Odd and small widths. */
    { "l1_flat_miter", EXT, G | FLAT | MITER, 1, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l2_flat_miter", EXT, G | FLAT | MITER, 2, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l3_flat_miter", EXT, G | FLAT | MITER, 3, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l5_flat_miter", EXT, G | FLAT | MITER, 5, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l7_square_bevel", EXT, G | SQUARE | BEVEL, 7, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l3_round_round", EXT, G | ROUND | JROUND, 3, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "l15_round_round", EXT, G | ROUND | JROUND, 15, 0, MAP_NONE, F_POLYLINE, L_BIG },
    /* One segment: horizontal, vertical, diagonal; every cap. */
    { "h8_flat", EXT, G | FLAT, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 50, 10 } } },
    { "h8_square", EXT, G | SQUARE, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 50, 10 } } },
    { "h8_round", EXT, G | ROUND, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 50, 10 } } },
    { "v8_flat", EXT, G | FLAT, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 10, 50 } } },
    { "d8_flat", EXT, G | FLAT, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 50, 40 } } },
    { "d8_square", EXT, G | SQUARE, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 50, 40 } } },
    { "d8_round", EXT, G | ROUND, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 50, 40 } } },
    { "d8_flat_back", EXT, G | FLAT, 8, 0, MAP_NONE, F_POLYLINE, 2, { { 50, 40 }, { 10, 10 } } },
    /* Sharp, obtuse, zigzag, collinear, repeated point, U-turn. */
    { "acute_miter", EXT, G | FLAT | MITER, 4, 0, MAP_NONE, F_POLYLINE, ACUTE },
    { "acute_miter100", EXT, G | FLAT | MITER, 4, 100, MAP_NONE, F_POLYLINE, ACUTE },
    { "acute_bevel", EXT, G | FLAT | BEVEL, 4, 0, MAP_NONE, F_POLYLINE, ACUTE },
    { "acute_round", EXT, G | FLAT | JROUND, 4, 0, MAP_NONE, F_POLYLINE, ACUTE },
    { "obtuse_miter", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 10, 10 }, { 50, 10 }, { 90, 30 } } },
    { "obtuse_round", EXT, G | FLAT | JROUND, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 10, 10 }, { 50, 10 }, { 90, 30 } } },
    { "zigzag_miter", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, ZIGZAG },
    { "zigzag_round", EXT, G | ROUND | JROUND, 6, 0, MAP_NONE, F_POLYLINE, ZIGZAG },
    { "collinear", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 20 }, { 40, 20 }, { 60, 20 } } },
    { "repeated", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 20 }, { 20, 20 }, { 60, 20 } } },
    { "uturn", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 20 }, { 60, 20 }, { 20, 20 } } },
    /* U-turns each way (#429: which side is the inner one). */
    { "uturn_round", EXT, G | FLAT | JROUND, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 20 }, { 60, 20 }, { 20, 20 } } },
    { "uturn_west", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 20 }, { 20, 20 }, { 60, 20 } } },
    { "uturn_west_round", EXT, G | FLAT | JROUND, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 20 }, { 20, 20 }, { 60, 20 } } },
    { "uturn_south", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 20 }, { 20, 60 }, { 20, 20 } } },
    { "uturn_south_round", EXT, G | FLAT | JROUND, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 20 }, { 20, 60 }, { 20, 20 } } },
    { "uturn_north", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 60 }, { 20, 20 }, { 20, 60 } } },
    { "uturn_north_round", EXT, G | FLAT | JROUND, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 60 }, { 20, 20 }, { 20, 60 } } },
    { "uturn_diagonal", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 20, 20 }, { 50, 60 }, { 20, 20 } } },
    { "uturn_diagonal_back", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 50, 60 }, { 20, 20 }, { 50, 60 } } },
    { "uturn_40_0", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 100, 60 }, { 60, 60 } } },
    { "uturn_40_10", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 100, 70 }, { 60, 60 } } },
    { "uturn_40_30", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 100, 90 }, { 60, 60 } } },
    { "uturn_30_40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 90, 100 }, { 60, 60 } } },
    { "uturn_10_40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 70, 100 }, { 60, 60 } } },
    { "uturn_0_40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 60, 100 }, { 60, 60 } } },
    { "uturn_m10_40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 50, 100 }, { 60, 60 } } },
    { "uturn_m30_40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 30, 100 }, { 60, 60 } } },
    { "uturn_m40_30", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 20, 90 }, { 60, 60 } } },
    { "uturn_m40_10", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 20, 70 }, { 60, 60 } } },
    { "uturn_m40_0", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 20, 60 }, { 60, 60 } } },
    { "uturn_m40_m10", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 20, 50 }, { 60, 60 } } },
    { "uturn_m40_m30", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 20, 30 }, { 60, 60 } } },
    { "uturn_m30_m40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 30, 20 }, { 60, 60 } } },
    { "uturn_m10_m40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 50, 20 }, { 60, 60 } } },
    { "uturn_0_m40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 60, 20 }, { 60, 60 } } },
    { "uturn_10_m40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 70, 20 }, { 60, 60 } } },
    { "uturn_30_m40", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 90, 20 }, { 60, 60 } } },
    { "uturn_40_m30", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 100, 30 }, { 60, 60 } } },
    { "uturn_40_m10", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYLINE, 3, { { 60, 60 }, { 100, 50 }, { 60, 60 } } },
    { "flat_closed_round", PLAIN, PS_SOLID, 10, 0, MAP_NONE, F_POLYGON, 2, { { 60, 40 }, { 40, 40 } } },
    /* Closed figures. */
    { "square4_miter", EXT, G | FLAT | MITER, 4, 0, MAP_NONE, F_POLYGON, SQUARE_SMALL },
    { "square10_miter", EXT, G | FLAT | MITER, 10, 0, MAP_NONE, F_POLYGON, SQUARE_BIG },
    { "square10_bevel", EXT, G | FLAT | BEVEL, 10, 0, MAP_NONE, F_POLYGON, SQUARE_BIG },
    { "square10_round", EXT, G | ROUND | JROUND, 10, 0, MAP_NONE, F_POLYGON, SQUARE_BIG },
    { "square10_closefigure", EXT, G | FLAT | MITER, 10, 0, MAP_NONE, F_POLYLINE_CLOSE, SQUARE_BIG },
    { "triangle6_miter", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_POLYGON, 3, { { 20, 20 }, { 80, 20 }, { 50, 70 } } },
    { "rectangle6", EXT, G | FLAT | MITER, 6, 0, MAP_NONE, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    { "ellipse6", EXT, G | ROUND | JROUND, 6, 0, MAP_NONE, F_ELLIPSE, 2, { { 20, 20 }, { 80, 60 } } },
    { "bezier6", EXT, G | FLAT | JROUND, 6, 0, MAP_NONE, F_POLYBEZIER, 4, { { 10, 10 }, { 30, 60 }, { 70, -20 }, { 90, 30 } } },
    { "two_figures", EXT, G | FLAT | MITER, 4, 0, MAP_NONE, F_TWO, 4, { { 10, 10 }, { 40, 10 }, { 10, 30 }, { 40, 50 } } },
    /* Dashes. */
    { "dash4", EXT, G | PS_DASH | FLAT | MITER, 4, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "dot4", EXT, G | PS_DOT | FLAT | MITER, 4, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "dashdot10", EXT, G | PS_DASHDOT | ROUND | JROUND, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "dash10_corner", EXT, G | PS_DASH | FLAT | MITER, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "dash6_square", EXT, G | PS_DASH | SQUARE | BEVEL, 6, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "dot4_round", EXT, G | PS_DOT | ROUND | JROUND, 4, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 50, 10 } } },
    { "dashdotdot4", EXT, G | PS_DASHDOTDOT | FLAT | MITER, 4, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 90, 10 } } },
    { "dash_polygon", EXT, G | PS_DASH | FLAT | MITER, 4, 0, MAP_NONE, F_POLYGON, SQUARE_BIG },
    { "dash_two_figures", EXT, G | PS_DASH | FLAT | MITER, 4, 0, MAP_NONE, F_TWO, 4, { { 10, 10 }, { 30, 10 }, { 10, 30 }, { 50, 30 } } },
    { "userstyle_odd", EXT_USER_ODD, G | PS_USERSTYLE | FLAT | MITER, 4, 0, MAP_NONE, F_POLYLINE, 2, { { 10, 10 }, { 110, 10 } } },
    { "userstyle4", EXT_USER, G | PS_USERSTYLE | FLAT | MITER, 4, 0, MAP_NONE, F_POLYLINE, L_BIG },
    /* Square caps with round joins, a closed figure with round joins and square caps. */
    { "l10_square_round_join_closed", EXT, G | SQUARE | JROUND, 10, 0, MAP_NONE, F_POLYGON, 3, { { 20, 20 }, { 80, 20 }, { 50, 70 } } },
    /* Pens of CreatePen, and a cosmetic ExtCreatePen one. */
    { "plain_default", PLAIN, PS_SOLID, 1, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "plain_zero", PLAIN, PS_SOLID, 0, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "plain10", PLAIN, PS_SOLID, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "plain10_dash", PLAIN, PS_DASH, 10, 0, MAP_NONE, F_POLYLINE, L_BIG },
    { "plain_insideframe10", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    /* PS_INSIDEFRAME shapes (#429): odd and even widths, a geometric pen,
       an Ellipse, a Polygon (not moved in), a backwards box, mappings, a pen
       as wide as the box. */
    { "plain_insideframe9", PLAIN, PS_INSIDEFRAME, 9, 0, MAP_NONE, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    { "plain_insideframe1", PLAIN, PS_INSIDEFRAME, 1, 0, MAP_NONE, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    { "ext_insideframe10", EXT, G | PS_INSIDEFRAME | FLAT | MITER, 10, 0, MAP_NONE, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    { "ext_insideframe7", EXT, G | PS_INSIDEFRAME | FLAT | MITER, 7, 0, MAP_NONE, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    { "plain_insideframe10_back", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_RECT, 2, { { 80, 60 }, { 20, 20 } } },
    { "plain_insideframe10_ellipse", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_ELLIPSE, 2, { { 20, 20 }, { 80, 60 } } },
    { "plain_insideframe9_ellipse", PLAIN, PS_INSIDEFRAME, 9, 0, MAP_NONE, F_ELLIPSE, 2, { { 20, 20 }, { 80, 60 } } },
    { "plain_insideframe10_polygon", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_POLYGON, SQUARE_BIG },
    { "plain_insideframe5_iso2", PLAIN, PS_INSIDEFRAME, 5, 0, MAP_ISO2, F_RECT, 2, { { 10, 10 }, { 40, 30 } } },
    { "plain_insideframe5_aniso21", PLAIN, PS_INSIDEFRAME, 5, 0, MAP_ANISO21, F_RECT, 2, { { 10, 10 }, { 40, 30 } } },
    { "plain_insideframe5_world2", PLAIN, PS_INSIDEFRAME, 5, 0, MAP_WORLD2, F_RECT, 2, { { 10, 10 }, { 40, 30 } } },
    { "plain_insideframe10_advanced", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_ADVANCED, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    { "plain_insideframe40", PLAIN, PS_INSIDEFRAME, 40, 0, MAP_NONE, F_RECT, 2, { { 20, 20 }, { 80, 60 } } },
    /* RoundRect (the third point the corners' size), Chord, Pie and Arc
       (the third and fourth points the radials) with PS_INSIDEFRAME, and
       with a plain pen to compare. */
    { "plain10_roundrect", PLAIN, PS_SOLID, 10, 0, MAP_NONE, F_ROUNDRECT, 3, { { 20, 20 }, { 80, 60 }, { 20, 16 } } },
    { "plain_insideframe10_roundrect", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_ROUNDRECT, 3, { { 20, 20 }, { 80, 60 }, { 20, 16 } } },
    { "plain_insideframe9_roundrect", PLAIN, PS_INSIDEFRAME, 9, 0, MAP_NONE, F_ROUNDRECT, 3, { { 20, 20 }, { 80, 60 }, { 20, 16 } } },
    { "plain_insideframe10_chord", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_CHORD, 4, { { 20, 20 }, { 80, 60 }, { 80, 20 }, { 20, 60 } } },
    { "plain_insideframe10_pie", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_PIE, 4, { { 20, 20 }, { 80, 60 }, { 80, 20 }, { 20, 60 } } },
    { "plain_insideframe10_arc", PLAIN, PS_INSIDEFRAME, 10, 0, MAP_NONE, F_ARC, 4, { { 20, 20 }, { 80, 60 }, { 80, 20 }, { 20, 60 } } },
    { "cosmetic", EXT_COSMETIC, PS_COSMETIC | PS_SOLID, 1, 0, MAP_NONE, F_POLYLINE, L_BIG },
    /* Under a mapping. */
    { "iso2", EXT, G | FLAT | MITER, 4, 0, MAP_ISO2, F_POLYLINE, L_SMALL },
    { "aniso21", EXT, G | FLAT | MITER, 4, 0, MAP_ANISO21, F_POLYLINE, L_SMALL },
    { "world2", EXT, G | FLAT | MITER, 4, 0, MAP_WORLD2, F_POLYLINE, L_SMALL },
    { "iso2_round", EXT, G | ROUND | JROUND, 4, 0, MAP_ISO2, F_POLYLINE, L_SMALL },
    /* A path still open. */
    { "open_path", EXT, G | FLAT | MITER, 4, 0, MAP_NONE, F_OPEN_PATH, L_SMALL },
};

static HPEN make_pen(const Case *c)
{
    LOGBRUSH lb = { BS_SOLID, RGB(0, 0, 0), 0 };
    static const DWORD user[] = { 20, 10 };
    static const DWORD odd[] = { 10, 5, 20 };
    switch (c->pen) {
    case EXT:
        return ExtCreatePen(c->style, c->width, &lb, 0, NULL);
    case EXT_USER:
        return ExtCreatePen(c->style, c->width, &lb, 2, user);
    case EXT_USER_ODD: /* three entries: dashes and gaps swap each time round */
        return ExtCreatePen(c->style, c->width, &lb, 3, odd);
    case EXT_COSMETIC:
        return ExtCreatePen(c->style, 1, &lb, 0, NULL);
    default:
        return CreatePen(c->style, c->width, RGB(0, 0, 0));
    }
}

static void draw(HDC hdc, const Case *c)
{
    const POINT *p = c->pts;
    switch (c->figure) {
    case F_POLYLINE:
    case F_OPEN_PATH:
        Polyline(hdc, p, c->n);
        break;
    case F_POLYGON:
        Polygon(hdc, p, c->n);
        break;
    case F_POLYLINE_CLOSE:
        Polyline(hdc, p, c->n);
        CloseFigure(hdc);
        break;
    case F_POLYBEZIER:
        PolyBezier(hdc, p, c->n);
        break;
    case F_RECT:
        Rectangle(hdc, p[0].x, p[0].y, p[1].x, p[1].y);
        break;
    case F_ELLIPSE:
        Ellipse(hdc, p[0].x, p[0].y, p[1].x, p[1].y);
        break;
    case F_ROUNDRECT:
        RoundRect(hdc, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y);
        break;
    case F_CHORD:
        Chord(hdc, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y);
        break;
    case F_PIE:
        Pie(hdc, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y);
        break;
    case F_ARC:
        Arc(hdc, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y);
        break;
    case F_TWO:
        MoveToEx(hdc, p[0].x, p[0].y, NULL);
        LineTo(hdc, p[1].x, p[1].y);
        MoveToEx(hdc, p[2].x, p[2].y, NULL);
        LineTo(hdc, p[3].x, p[3].y);
        break;
    }
}

static void map(HDC hdc, int how)
{
    XFORM x = { 2, 0, 0, 2, 0, 0 };
    switch (how) {
    case MAP_ISO2:
        SetMapMode(hdc, MM_ANISOTROPIC);
        SetWindowExtEx(hdc, 1, 1, NULL);
        SetViewportExtEx(hdc, 2, 2, NULL);
        break;
    case MAP_ANISO21:
        SetMapMode(hdc, MM_ANISOTROPIC);
        SetWindowExtEx(hdc, 1, 1, NULL);
        SetViewportExtEx(hdc, 2, 1, NULL);
        break;
    case MAP_WORLD2:
        SetGraphicsMode(hdc, GM_ADVANCED);
        SetWorldTransform(hdc, &x);
        break;
    case MAP_ADVANCED: /* GM_ADVANCED, the identity */
        SetGraphicsMode(hdc, GM_ADVANCED);
        break;
    }
}

int main(void)
{
    static POINT pts[4096];
    static BYTE types[4096];
    RTL_OSVERSIONINFOW v = { sizeof(v) };
    LONG(WINAPI * get_version)(RTL_OSVERSIONINFOW *) =
        (LONG(WINAPI *)(RTL_OSVERSIONINFOW *))GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlGetVersion");
    size_t i;
    int k;
    get_version(&v); /* GetVersionEx says 6.2 to a program without a manifest */
    printf("// Generated by scripts/windows-oracle/widenpath.c on Windows %lu.%lu.%lu (#325).\n", v.dwMajorVersion, v.dwMinorVersion,
           v.dwBuildNumber);
    printf("// Do not edit: run it again (scripts/windows-oracle/README.md).\n\n");
    printf("pub const CASES: &[Case] = &[\n");
    for (i = 0; i < sizeof(cases) / sizeof(cases[0]); i++) {
        const Case *c = &cases[i];
        HDC hdc = CreateCompatibleDC(NULL);
        HPEN pen = make_pen(c), old;
        BOOL ok;
        DWORD error = 0;
        int n = -1;
        if (c->miter)
            SetMiterLimit(hdc, (FLOAT)c->miter, NULL);
        map(hdc, c->map);
        old = SelectObject(hdc, pen);
        BeginPath(hdc);
        draw(hdc, c);
        if (c->figure != F_OPEN_PATH)
            EndPath(hdc);
        SetLastError(0xdeadbeef);
        ok = WidenPath(hdc);
        if (!ok)
            error = GetLastError();
        else
            n = GetPath(hdc, pts, types, 4096);
        printf("    Case {\n        name: \"%s\",\n        pen: Pen::%s,\n        style: 0x%lx,\n        width: %d,\n        miter: %d,\n"
               "        map: Map::%s,\n        figure: Figure::%s,\n        points: &[",
               c->name, pen_names[c->pen], (unsigned long)c->style, c->width, c->miter, map_names[c->map], figure_names[c->figure]);
        for (k = 0; k < c->n; k++)
            printf("%s(%ld, %ld)", k ? ", " : "", c->pts[k].x, c->pts[k].y);
        printf("],\n");
        if (!ok) {
            printf("        windows: Err(%lu),\n", (unsigned long)error);
        } else {
            printf("        windows: Ok(&[");
            for (k = 0; k < n; k++)
                printf("%s(%ld, %ld, %u)", k == 0 ? "\n            " : k % 6 ? ", " : ",\n            ", pts[k].x, pts[k].y, types[k]);
            printf("\n        ]),\n");
        }
        printf("    },\n");
        SelectObject(hdc, old);
        DeleteObject(pen);
        DeleteDC(hdc);
    }
    printf("];\n");
    return 0;
}
