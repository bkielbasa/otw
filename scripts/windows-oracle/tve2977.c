/* tve2977.c: TVM_EXPAND with TVE_COLLAPSERESET (#2977), on ctl2222.h and
   ctl2304.h, in comctl32 versions 5 and 6, x86 and x64.

   Measures:
   - states: expanded (via TVM_EXPAND and via TVIS_EXPANDED at insert),
     collapsed after having been expanded (TVIS_EXPANDEDONCE), collapsed
     never expanded, leaf without children (state 0, 0x40, 0x20, 0x60),
     explicit cChildren = 1 with and without children, I_CHILDRENCALLBACK
     answering 0 or 1 with and without children, invalid/root handles,
     and the Dev-C++ / Delphi refill sequence (insert -> expand ->
     TVE_COLLAPSE | TVE_COLLAPSERESET -> insert again -> expand again);
   - flags: 0x8000 (TVE_COLLAPSERESET alone), 0x8001 (TVE_COLLAPSE |
     TVE_COLLAPSERESET), 0x8002 (TVE_EXPAND | TVE_COLLAPSERESET),
     0x8003 (TVE_TOGGLE | TVE_COLLAPSERESET) and 0x8004 across expanded
     (0x60 and 0x20) and collapsed (0x40 and 0) items;
   - nested: multi-level children and grandchildren (expanded and
     collapsed), TVN_DELETEITEM order, and refusing TVN_ITEMEXPANDING;
   - selection: selection on none, the item itself, a sibling before or
     after, a direct child, the only child, a grandchild (its parent
     expanded or collapsed), refusing TVN_SELCHANGING, compared with
     plain TVE_COLLAPSE, plus TVGN_DROPHILITE, TVM_SETINSERTMARK, scroll
     bars and Unicode notifications. */
#include "ctl2222.h"
#include "ctl2304.h"

static HWND tree;
static WNDPROC orig_parent_proc;
static int cb_children = -1;

static LRESULT CALLBACK parent_hook(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NOTIFY && cb_children >= 0) {
        NMHDR *hdr = (NMHDR *)l;
        if (hdr->code == TVN_GETDISPINFOA || hdr->code == TVN_GETDISPINFOW) {
            NMTVDISPINFOA *di = (NMTVDISPINFOA *)hdr;
            TVITEMA *it = &di->item;
            if (!cp_real_paint)
                printf("    notify %s %s item %s mask %x -> children %d\n",
                       cp_hname(hdr->hwndFrom), cp_code_name(hdr->code),
                       cp_hname(it->hItem), it->mask, cb_children);
            if (it->mask & TVIF_CHILDREN) it->cChildren = cb_children;
            return 0;
        }
    }
    return CallWindowProcA(orig_parent_proc, h, m, w, l);
}

#define NO_CHILDREN_FIELD (-99)

static HTREEITEM add_ex(const char *name, HTREEITEM parent, const char *text,
                        int children, UINT state, LPARAM lparam) {
    TVINSERTSTRUCTA is;
    HTREEITEM h;
    memset(&is, 0, sizeof is);
    is.hParent = parent;
    is.hInsertAfter = TVI_LAST;
    is.item.mask = TVIF_TEXT | TVIF_PARAM;
    is.item.pszText = (LPSTR)text;
    is.item.lParam = lparam;
    if (children != NO_CHILDREN_FIELD) {
        is.item.mask |= TVIF_CHILDREN;
        is.item.cChildren = children;
    }
    if (state) {
        is.item.mask |= TVIF_STATE;
        is.item.state = state;
        is.item.stateMask = state;
    }
    h = (HTREEITEM)SendMessageA(tree, TVM_INSERTITEMA, 0, (LPARAM)&is);
    cp_handle(h, name);
    return h;
}

static HTREEITEM add(const char *name, HTREEITEM parent, const char *text, LPARAM lparam) {
    return add_ex(name, parent, text, NO_CHILDREN_FIELD, 0, lparam);
}

static void set_state(HTREEITEM h, UINT mask, UINT state) {
    TVITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = TVIF_HANDLE | TVIF_STATE;
    it.hItem = h;
    it.stateMask = mask;
    it.state = state;
    SendMessageA(tree, TVM_SETITEMA, 0, (LPARAM)&it);
}

static HWND make_tree(int id) {
    cg_mark();
    return cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA,
                     WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT,
                     10, 10, 220, 200, id);
}

static void status(const char *tag, HTREEITEM h) {
    TVITEMA it;
    HTREEITEM child, sel, drop;
    memset(&it, 0, sizeof it);
    it.mask = TVIF_HANDLE | TVIF_STATE | TVIF_CHILDREN;
    it.hItem = h;
    it.stateMask = 0xFFFF;
    SendMessageA(tree, TVM_GETITEMA, 0, (LPARAM)&it);
    child = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CHILD, (LPARAM)h);
    sel = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CARET, 0);
    drop = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_DROPHILITE, 0);
    printf("    %s: state %x children %d child %s count %d selection %s",
           tag, it.state, it.cChildren, cp_hname(child),
           (int)SendMessageA(tree, TVM_GETCOUNT, 0, 0), cp_hname(sel));
    if (drop) printf(" drop %s", cp_hname(drop));
    printf("\n");
}

static void children_line(const char *tag, HTREEITEM parent) {
    HTREEITEM h = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CHILD, (LPARAM)parent);
    printf("    %s:", tag);
    if (!h) printf(" (none)");
    while (h) {
        printf(" %s", cp_hname(h));
        h = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_NEXT, (LPARAM)h);
    }
    printf("\n");
}

/* ---- states ---- */

static void section_states(void) {
    HTREEITEM root, kid1, kid2;
    cp_section("states");

    /* 1. Expanded via TVM_EXPAND (0x60), then refill (Dev-C++ pattern),
          then a second TVE_COLLAPSERESET when empty. */
    printf("  expanded 0x60 and refill:\n");
    tree = make_tree(600);
    root = add("root", TVI_ROOT, "Project", 100);
    add("kid1", root, "a.cpp", 101);
    add("kid2", root, "b.cpp", 102);
    add("other", TVI_ROOT, "Other", 103);
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, root);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after reset", root);
    children_line("root children", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after second reset", root);
    add("kid3", root, "a.cpp", 104);
    add("kid4", root, "b.cpp", 105);
    status("after refill", root);
    children_line("refilled children", root);
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, root);
    status("after re-expand", root);
    cg_drop(tree);

    /* 2. Inserted with TVIS_EXPANDED (0x20, without TVIS_EXPANDEDONCE). */
    printf("  inserted expanded 0x20:\n");
    tree = make_tree(601);
    root = add_ex("root", TVI_ROOT, "Root", NO_CHILDREN_FIELD, TVIS_EXPANDED, 100);
    add("kid1", root, "Kid 1", 101);
    add("kid2", root, "Kid 2", 102);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after reset", root);
    cg_drop(tree);

    /* 3. Expanded once then collapsed (0x40), still holding children. */
    printf("  collapsed after expand 0x40:\n");
    tree = make_tree(602);
    root = add("root", TVI_ROOT, "Root", 100);
    add("kid1", root, "Kid 1", 101);
    add("kid2", root, "Kid 2", 102);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)root);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after reset", root);
    add("kid3", root, "Kid 3", 103);
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, root);
    status("after re-expand", root);
    cg_drop(tree);

    /* 4. Collapsed, never expanded (0x0), holding children (Dev-C++ before expand). */
    printf("  collapsed never expanded 0x0 with children:\n");
    tree = make_tree(603);
    root = add("root", TVI_ROOT, "Project", 100);
    add("kid1", root, "a.cpp", 101);
    add("kid2", root, "b.cpp", 102);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after reset", root);
    children_line("root children", root);
    cg_drop(tree);

    /* 5. Collapsed with TVIS_EXPANDEDONCE (0x40) after its only child was deleted. */
    printf("  collapsed 0x40 without children:\n");
    tree = make_tree(604);
    root = add("root", TVI_ROOT, "Root", 100);
    kid1 = add("kid1", root, "Kid 1", 101);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)root);
    SendMessageA(tree, TVM_DELETEITEM, 0, (LPARAM)kid1);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after reset", root);
    cg_drop(tree);

    /* 6. Leaf without children: state 0, state 0x20, state 0x60. */
    printf("  leaf cChildren 0 states 0, 0x20, 0x60:\n");
    tree = make_tree(605);
    root = add("leaf0", TVI_ROOT, "Leaf 0", 100);
    kid1 = add_ex("leaf20", TVI_ROOT, "Leaf 20", NO_CHILDREN_FIELD, TVIS_EXPANDED, 101);
    kid2 = add_ex("leaf60", TVI_ROOT, "Leaf 60", NO_CHILDREN_FIELD, TVIS_EXPANDED | TVIS_EXPANDEDONCE, 102);
    cp_flush();
    status("leaf0 before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("leaf0 after", root);
    status("leaf20 before", kid1);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, kid1);
    status("leaf20 after", kid1);
    status("leaf60 before", kid2);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, kid2);
    status("leaf60 after", kid2);
    cg_drop(tree);

    /* 7a. Explicit cChildren = 1, no child items: state 0, 0x20, 0x40, 0x60. */
    printf("  explicit cChildren 1 without children:\n");
    tree = make_tree(606);
    root = add_ex("c0", TVI_ROOT, "C0", 1, 0, 100);
    kid1 = add_ex("c20", TVI_ROOT, "C20", 1, TVIS_EXPANDED, 101);
    kid2 = add_ex("c60", TVI_ROOT, "C60", 1, TVIS_EXPANDED | TVIS_EXPANDEDONCE, 102);
    cp_flush();
    status("c0 before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("c0 after", root);
    status("c20 before", kid1);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, kid1);
    status("c20 after", kid1);
    status("c60 before", kid2);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, kid2);
    status("c60 after", kid2);
    cg_drop(tree);

    /* 7b. Explicit cChildren = 1 WITH child items: expanded, reset, and
           compare with TVM_DELETEITEM of the last child. */
    printf("  explicit cChildren 1 with children:\n");
    tree = make_tree(607);
    root = add_ex("root", TVI_ROOT, "Root", 1, 0, 100);
    add("kid1", root, "Kid 1", 101);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    cp_flush();
    status("before reset", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after reset", root);
    kid1 = add_ex("delroot", TVI_ROOT, "DelRoot", 1, 0, 102);
    kid2 = add("delkid", kid1, "DelKid", 103);
    SendMessageA(tree, TVM_DELETEITEM, 0, (LPARAM)kid2);
    status("after TVM_DELETEITEM of last child", kid1);
    cg_drop(tree);

    /* 8. I_CHILDRENCALLBACK: without children (answering 0 and 1), and
          with a child expanded (answering 1). */
    printf("  callback cChildren:\n");
    tree = make_tree(608);
    cb_children = 0;
    root = add_ex("cb0", TVI_ROOT, "CB0", I_CHILDRENCALLBACK, 0, 100);
    cp_flush();
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("cb0 after", root);
    cb_children = 1;
    kid1 = add_ex("cb1_empty", TVI_ROOT, "CB1E", I_CHILDRENCALLBACK, 0, 101);
    cp_flush();
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, kid1);
    status("cb1_empty after", kid1);
    kid2 = add_ex("cb1_full", TVI_ROOT, "CB1F", I_CHILDRENCALLBACK, 0, 102);
    add("cbkid", kid2, "CBKid", 103);
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, kid2);
    cp_flush();
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, kid2);
    status("cb1_full after", kid2);
    cb_children = -1;
    cg_drop(tree);

    /* 9. Null and TVI_ROOT handles. */
    printf("  invalid handles:\n");
    tree = make_tree(609);
    add("root", TVI_ROOT, "Root", 100);
    cp_flush();
    __try {
        SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("    0 faulted %lx\n", GetExceptionCode());
    }
    __try {
        SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, TVI_ROOT);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("    TVI_ROOT faulted %lx\n", GetExceptionCode());
    }
    cg_drop(tree);
}

/* ---- flags ---- */

static void try_flag(const char *label, int initial_mode, UINT flag) {
    HTREEITEM root;
    printf("  flag 0x%x on %s:\n", flag, label);
    tree = make_tree(620);
    root = add_ex("root", TVI_ROOT, "Root", NO_CHILDREN_FIELD,
                  initial_mode == 2 ? TVIS_EXPANDED : 0, 100);
    add("kid1", root, "Kid 1", 101);
    add("kid2", root, "Kid 2", 102);
    if (initial_mode == 1 || initial_mode == 3)
        SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    if (initial_mode == 3)
        SendMessageA(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)root);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, flag, root);
    status("after", root);
    cg_drop(tree);
}

static void section_flags(void) {
    static const UINT flags[5] = {0x8000, 0x8001, 0x8002, 0x8003, 0x8004};
    static const char *modes[4] = {"collapsed 0", "expanded 0x60", "expanded 0x20", "collapsed 0x40"};
    int f, m;
    cp_section("flags");
    for (f = 0; f < 5; f++)
        for (m = 0; m < 4; m++)
            try_flag(modes[m], m, flags[f]);
}

/* ---- nested & cancel ---- */

static void section_nested(void) {
    HTREEITEM root, kid1, g1, kid2;
    cp_section("nested");

    printf("  nested all expanded:\n");
    tree = make_tree(640);
    root = add("root", TVI_ROOT, "Root", 100);
    kid1 = add("kid1", root, "Kid 1", 101);
    g1 = add("g1", kid1, "G 1", 102);
    add("gg1", g1, "GG 1", 103);
    add("g2", kid1, "G 2", 104);
    kid2 = add("kid2", root, "Kid 2", 105);
    add("g3", kid2, "G 3", 106);
    add("other", TVI_ROOT, "Other", 107);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)kid1);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)g1);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)kid2);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after", root);
    cg_drop(tree);

    printf("  nested mixed collapsed:\n");
    tree = make_tree(641);
    root = add("root", TVI_ROOT, "Root", 100);
    kid1 = add("kid1", root, "Kid 1", 101);
    add("g1", kid1, "G 1", 102);
    kid2 = add("kid2", root, "Kid 2", 105);
    add("g3", kid2, "G 3", 106);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)kid2);
    SendMessageA(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)kid2);
    cp_flush();
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after", root);
    cg_drop(tree);

    /* Refusing TVN_ITEMEXPANDINGA on 0x60 vs 0x20. */
    printf("  refuse TVN_ITEMEXPANDINGA on expanded 0x60:\n");
    tree = make_tree(642);
    root = add("root", TVI_ROOT, "Root", 100);
    add("kid1", root, "Kid 1", 101);
    add("kid2", root, "Kid 2", 102);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    cp_flush();
    cp_refuse_code = TVN_ITEMEXPANDINGA;
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    cp_refuse_code = 0;
    status("after", root);
    cg_drop(tree);

    printf("  refuse TVN_ITEMEXPANDINGA on expanded 0x20:\n");
    tree = make_tree(643);
    root = add_ex("root", TVI_ROOT, "Root", NO_CHILDREN_FIELD, TVIS_EXPANDED, 100);
    add("kid1", root, "Kid 1", 101);
    add("kid2", root, "Kid 2", 102);
    cp_flush();
    cp_refuse_code = TVN_ITEMEXPANDINGA;
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    cp_refuse_code = 0;
    status("after", root);
    cg_drop(tree);

    printf("  refuse TVN_ITEMEXPANDINGA on plain TVE_COLLAPSE 0x20:\n");
    tree = make_tree(644);
    root = add_ex("root", TVI_ROOT, "Root", NO_CHILDREN_FIELD, TVIS_EXPANDED, 100);
    add("kid1", root, "Kid 1", 101);
    cp_flush();
    cp_refuse_code = TVN_ITEMEXPANDINGA;
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE, root);
    cp_refuse_code = 0;
    status("after", root);
    cg_drop(tree);
}

/* ---- selection ---- */

static void try_sel(const char *which, UINT how, int kid1_open, int root_mode, UINT refuse) {
    HTREEITEM first, root, kid1, leaf, kid2, last, sel = 0;
    printf("  sel %s, how 0x%x, kid1 %s, root %s%s:\n",
           which, how, kid1_open ? "open" : "shut",
           root_mode == 0 ? "0x60" : root_mode == 1 ? "0x20" : "0x40",
           refuse ? ", refuse selchanging" : "");
    tree = make_tree(660);
    first = add("first", TVI_ROOT, "First", 200);
    root = add_ex("root", TVI_ROOT, "Root", NO_CHILDREN_FIELD,
                  root_mode == 1 ? TVIS_EXPANDED : 0, 100);
    kid1 = add("kid1", root, "Kid 1", 101);
    leaf = add("leaf", kid1, "Leaf", 102);
    kid2 = add("kid2", root, "Kid 2", 103);
    last = add("last", TVI_ROOT, "Last", 201);
    if (root_mode != 1)
        SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    if (kid1_open)
        SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)kid1);
    if (!strcmp(which, "first")) sel = first;
    else if (!strcmp(which, "root")) sel = root;
    else if (!strcmp(which, "kid1")) sel = kid1;
    else if (!strcmp(which, "leaf")) sel = leaf;
    else if (!strcmp(which, "kid2") || !strcmp(which, "kid2_state")) sel = kid2;
    else if (!strcmp(which, "last")) sel = last;
    if (sel) SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)sel);
    if (root_mode == 2) {
        SendMessageA(tree, TVM_EXPAND, TVE_COLLAPSE, (LPARAM)root);
        /* Also test when TVIS_SELECTED was put on kid2 while root is collapsed. */
        if (!strcmp(which, "kid2_state")) {
            set_state(root, TVIS_SELECTED, 0);
            SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, 0);
            set_state(kid2, TVIS_SELECTED, TVIS_SELECTED);
        }
    }
    cp_flush();
    printf("    ready\n");
    status("before", root);
    cp_refuse_code = refuse;
    SENDP(tree, TVM_EXPAND, how, root);
    cp_refuse_code = 0;
    status("after", root);
    cg_drop(tree);
}

static void section_selection(void) {
    HTREEITEM root, kid1, kid2;
    cp_section("selection");

    try_sel("none", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, 0);
    try_sel("first", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, 0);
    try_sel("last", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, 0);
    try_sel("root", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, 0);
    try_sel("kid1", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, 0);
    try_sel("kid2", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, 0);
    try_sel("leaf", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, 0);
    try_sel("kid2", TVE_COLLAPSE | TVE_COLLAPSERESET, 0, 1, 0);
    try_sel("kid2", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 0, TVN_SELCHANGINGA);
    /* Compare plain TVE_COLLAPSE on kid2 and leaf, plus collapsed root afterwards. */
    try_sel("kid2", TVE_COLLAPSE, 1, 0, 0);
    try_sel("leaf", TVE_COLLAPSE, 1, 0, 0);
    try_sel("kid2", TVE_COLLAPSE, 0, 1, 0);
    try_sel("kid2", TVE_COLLAPSE, 0, 1, TVN_SELCHANGINGA);
    try_sel("kid2", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 2, 0);
    try_sel("kid2_state", TVE_COLLAPSE | TVE_COLLAPSERESET, 1, 2, 0);

    /* Only child selected under root. */
    printf("  sel only child:\n");
    tree = make_tree(669);
    root = add("root", TVI_ROOT, "Root", 100);
    kid1 = add("only", root, "Only", 101);
    add("last", TVI_ROOT, "Last", 201);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)kid1);
    cp_flush();
    printf("    ready\n");
    status("before", root);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    status("after", root);
    cg_drop(tree);

    /* Drop target, insert mark, scroll bars, and Unicode notifications. */
    printf("  drop, insert mark, scroll and unicode:\n");
    tree = make_tree(670);
    root = add("root", TVI_ROOT, "Root", 100);
    kid1 = add("kid1", root, "A very wide child label that forces a horizontal scroll bar in a 220px tree view window easily", 101);
    kid2 = add("kid2", root, "Kid 2", 102);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_DROPHILITE, (LPARAM)kid2);
    SendMessageA(tree, TVM_SETINSERTMARK, TRUE, (LPARAM)kid1);
    cp_flush();
    printf("    before style scroll %lx\n", GetWindowLongA(tree, GWL_STYLE) & (WS_HSCROLL | WS_VSCROLL));
    status("before", root);
    SendMessageA(tree, CCM_SETUNICODEFORMAT, TRUE, 0);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE | TVE_COLLAPSERESET, root);
    printf("    after style scroll %lx\n", GetWindowLongA(tree, GWL_STYLE) & (WS_HSCROLL | WS_VSCROLL));
    status("after", root);
    cg_drop(tree);
}

int main(void) {
    cp_init("tve2977");
    orig_parent_proc = (WNDPROC)SetWindowLongPtrA(cp_parent, GWLP_WNDPROC, (LONG_PTR)parent_hook);
    cp_handle(TVI_ROOT, "TVI_ROOT");
    section_states();
    section_flags();
    section_nested();
    section_selection();
    cp_done();
    return 0;
}
