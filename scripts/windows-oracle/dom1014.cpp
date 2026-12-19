/* Windows.Data.Xml.Dom's DOM as toast programs fill a template in
 * (#1014), through the raw ABI interfaces (no C++/WinRT):
 * - the IIDs of IXmlNode, IXmlElement, IXmlNodeList, IXmlNamedNodeMap,
 *   IXmlText, IXmlCharacterData, IXmlAttribute, IXmlNodeSelector and the
 *   collections' IVectorView/IIterable/IIterator of IXmlNode;
 * - which interfaces each kind of node, a node list and an attribute map
 *   answer to, and their runtime class names;
 * - GetTemplateContent(ToastImageAndText04) filled in as the classic
 *   C++ sample does (GetElementsByTagName("text").Item(i).AppendChild(
 *   CreateTextNode(..)); the image's src attribute through
 *   Attributes.GetNamedItem and an appended text node), as the C#
 *   sample does (NodeValue of a boxed string), and with SetAttribute;
 *   GetXml after each;
 * - a node's name, type and value by kind; Item past the end; whether a
 *   node list is live; whether the same node comes back as the same
 *   pointer; InnerText, GetXml of an element; SelectSingleNode.
 * Build: cl /nologo /EHsc dom1014.cpp runtimeobject.lib
 * Output: inline in crates/otw-win32-com/src/win32/toast/tests.rs.
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <roapi.h>
#include <winstring.h>
#include <wrl/client.h>
#include <wrl/wrappers/corewrappers.h>
#include <windows.ui.notifications.h>
#include <windows.data.xml.dom.h>
#include <windows.foundation.h>
#include <stdio.h>

using namespace ABI::Windows::UI::Notifications;
using namespace ABI::Windows::Data::Xml::Dom;
using namespace ABI::Windows::Foundation;
using namespace ABI::Windows::Foundation::Collections;
using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Wrappers::HStringReference;

static void guid(const char *name, REFIID g) {
    printf("iid %s %08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x\n", name, g.Data1, g.Data2, g.Data3, g.Data4[0], g.Data4[1], g.Data4[2], g.Data4[3], g.Data4[4], g.Data4[5], g.Data4[6], g.Data4[7]);
}

typedef IVectorView<IXmlNode *> NodeView;
typedef IIterable<IXmlNode *> NodeIterable;
typedef IIterator<IXmlNode *> NodeIterator;

struct Named { const char *name; IID iid; };
static Named list[] = {
    {"IInspectable", __uuidof(IInspectable)},
    {"IAgileObject", __uuidof(IAgileObject)},
    {"IXmlDocument", __uuidof(IXmlDocument)},
    {"IXmlDocumentIO", __uuidof(IXmlDocumentIO)},
    {"IXmlNode", __uuidof(IXmlNode)},
    {"IXmlNodeSerializer", __uuidof(IXmlNodeSerializer)},
    {"IXmlNodeSelector", __uuidof(IXmlNodeSelector)},
    {"IXmlElement", __uuidof(IXmlElement)},
    {"IXmlAttribute", __uuidof(IXmlAttribute)},
    {"IXmlText", __uuidof(IXmlText)},
    {"IXmlCharacterData", __uuidof(IXmlCharacterData)},
    {"IXmlNodeList", __uuidof(IXmlNodeList)},
    {"IXmlNamedNodeMap", __uuidof(IXmlNamedNodeMap)},
    {"IVectorView<IXmlNode>", __uuidof(NodeView)},
    {"IIterable<IXmlNode>", __uuidof(NodeIterable)},
    {"IIterator<IXmlNode>", __uuidof(NodeIterator)},
    {"IXmlDocumentFragment", __uuidof(IXmlDocumentFragment)},
    {"IXmlComment", __uuidof(IXmlComment)},
    {"IPropertyValue", __uuidof(IPropertyValue)},
};

static void iids() {
    for (auto &e : list) guid(e.name, e.iid);
}

static void answers(const char *what, IUnknown *o) {
    if (!o) { printf("%s: null\n", what); return; }
    printf("%s answers:", what);
    for (auto &e : list) {
        IUnknown *u = nullptr;
        if (SUCCEEDED(o->QueryInterface(e.iid, (void **)&u)) && u) {
            printf(" %s", e.name);
            u->Release();
        }
    }
    printf("\n");
    ComPtr<IInspectable> i;
    if (SUCCEEDED(o->QueryInterface(IID_PPV_ARGS(&i)))) {
        HSTRING name = nullptr;
        HRESULT h = i->GetRuntimeClassName(&name);
        printf("%s GetRuntimeClassName %08lx \"%ls\"\n", what, h, name ? WindowsGetStringRawBuffer(name, nullptr) : L"");
        WindowsDeleteString(name);
    }
}

static const wchar_t *raw(HSTRING s) { return s ? WindowsGetStringRawBuffer(s, nullptr) : L"(null)"; }

static void xml_of(const char *name, IUnknown *node) {
    ComPtr<IXmlNodeSerializer> s;
    if (!node || FAILED(node->QueryInterface(IID_PPV_ARGS(&s)))) { printf("%s: no IXmlNodeSerializer\n", name); return; }
    HSTRING text = nullptr;
    HRESULT h = s->GetXml(&text);
    printf("%s GetXml %08lx [%ls]\n", name, h, raw(text));
    WindowsDeleteString(text);
    text = nullptr;
    h = s->get_InnerText(&text);
    printf("%s InnerText %08lx [%ls]\n", name, h, raw(text));
    WindowsDeleteString(text);
}

/* A node's name, type and value (the boxed value's type and string). */
static void describe(const char *what, IXmlNode *node) {
    if (!node) { printf("%s: null node\n", what); return; }
    HSTRING name = nullptr;
    HRESULT h1 = node->get_NodeName(&name);
    NodeType type = (NodeType)-1;
    HRESULT h2 = node->get_NodeType(&type);
    ComPtr<IInspectable> value;
    HRESULT h3 = node->get_NodeValue(&value);
    printf("%s NodeName %08lx [%ls] NodeType %08lx %d NodeValue %08lx %s", what, h1, raw(name), h2, (int)type, h3, value ? "object" : "null");
    WindowsDeleteString(name);
    if (value) {
        ComPtr<IPropertyValue> pv;
        if (SUCCEEDED(value.As(&pv))) {
            PropertyType t;
            pv->get_Type(&t);
            HSTRING s = nullptr;
            HRESULT h = pv->GetString(&s);
            printf(" IPropertyValue type %d GetString %08lx [%ls]", (int)t, h, raw(s));
            WindowsDeleteString(s);
        } else {
            printf(" (no IPropertyValue)");
        }
        answers("  value", value.Get());
    }
    printf("\n");
}

static ComPtr<IXmlNode> item(IXmlNodeList *nodes, UINT32 i) {
    ComPtr<IXmlNode> node;
    HRESULT h = nodes->Item(i, &node);
    printf("Item(%u) %08lx %s\n", i, h, node ? "node" : "null");
    return node;
}

static ComPtr<IXmlText> text_node(IXmlDocument *doc, const wchar_t *text) {
    ComPtr<IXmlText> t;
    HRESULT h = doc->CreateTextNode(HStringReference(text).Get(), &t);
    printf("CreateTextNode(%ls) %08lx\n", text, h);
    return t;
}

static ComPtr<IXmlDocument> template_of(IToastNotificationManagerStatics *manager, ToastTemplateType kind) {
    ComPtr<IXmlDocument> doc;
    HRESULT h = manager->GetTemplateContent(kind, &doc);
    printf("GetTemplateContent(%d) %08lx\n", (int)kind, h);
    return doc;
}

int main() {
    HRESULT h = RoInitialize(RO_INIT_MULTITHREADED);
    printf("RoInitialize %08lx\n", h);
    iids();
    ComPtr<IToastNotificationManagerStatics> manager;
    h = RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotificationManager).Get(), IID_PPV_ARGS(&manager));
    printf("manager %08lx\n", h);
    if (!manager) return 1;

    // ── The C++ sample's way ──
    printf("== round sample-cpp\n");
    ComPtr<IXmlDocument> doc = template_of(manager.Get(), ToastTemplateType_ToastImageAndText04);
    answers("document", doc.Get());
    {
        ComPtr<IXmlNode> as_node;
        doc.As(&as_node);
        describe("document", as_node.Get());
        ComPtr<IXmlElement> root;
        h = doc->get_DocumentElement(&root);
        printf("DocumentElement %08lx\n", h);
        answers("element", root.Get());
        ComPtr<IXmlNode> root_node;
        root.As(&root_node);
        describe("element", root_node.Get());
        HSTRING tag = nullptr;
        root->get_TagName(&tag);
        printf("TagName [%ls]\n", raw(tag));
        WindowsDeleteString(tag);
        ComPtr<IXmlNode> parent;
        h = root_node->get_ParentNode(&parent);
        printf("element ParentNode %08lx %s same-as-document %d\n", h, parent ? "node" : "null", parent.Get() == as_node.Get());
        ComPtr<IXmlDocument> owner;
        h = root_node->get_OwnerDocument(&owner);
        printf("element OwnerDocument %08lx same %d\n", h, owner.Get() == doc.Get());
        ComPtr<IXmlNode> owner_node;
        h = as_node->get_OwnerDocument(&owner);
        printf("document OwnerDocument %08lx %s\n", h, owner ? "doc" : "null");
        ComPtr<IXmlNamedNodeMap> no_attrs;
        h = as_node->get_Attributes(&no_attrs);
        printf("document Attributes %08lx %s\n", h, no_attrs ? "map" : "null");
    }
    ComPtr<IXmlNodeList> texts;
    h = doc->GetElementsByTagName(HStringReference(L"text").Get(), &texts);
    printf("GetElementsByTagName(text) %08lx\n", h);
    answers("nodelist", texts.Get());
    UINT32 n = 0;
    h = texts->get_Length(&n);
    printf("Length %08lx %u\n", h, n);
    for (UINT32 i = 0; i < n; i++) {
        ComPtr<IXmlNode> t = item(texts.Get(), i);
        wchar_t line[32];
        swprintf(line, 32, L"Line %u", i);
        ComPtr<IXmlText> words = text_node(doc.Get(), line);
        ComPtr<IXmlNode> words_node, appended;
        words.As(&words_node);
        h = t->AppendChild(words_node.Get(), &appended);
        printf("AppendChild %08lx same %d\n", h, appended.Get() == words_node.Get());
        if (i == 0) {
            answers("element-text", t.Get());
            answers("textnode", words.Get());
            describe("textnode", words_node.Get());
            describe("text-element", t.Get());
            HSTRING data = nullptr;
            ComPtr<IXmlCharacterData> cd;
            words.As(&cd);
            if (cd) { cd->get_Data(&data); printf("Data [%ls]\n", raw(data)); WindowsDeleteString(data); }
            ComPtr<IXmlNode> again = item(texts.Get(), 0);
            printf("Item(0) twice same pointer %d\n", again.Get() == t.Get());
            ComPtr<IXmlNode> first;
            t->get_FirstChild(&first);
            printf("FirstChild same as appended %d\n", first.Get() == words_node.Get());
            ComPtr<IXmlNode> parent;
            words_node->get_ParentNode(&parent);
            ComPtr<IUnknown> u1, u2;
            parent.As(&u1);
            t.As(&u2);
            printf("text's ParentNode same IUnknown %d same pointer %d\n", u1.Get() == u2.Get(), parent.Get() == t.Get());
            xml_of("text-element", t.Get());
            ComPtr<IXmlNamedNodeMap> attrs;
            t->get_Attributes(&attrs);
            answers("attrmap", attrs.Get());
            UINT32 an = 0;
            attrs->get_Length(&an);
            printf("attributes Length %u\n", an);
            ComPtr<IXmlNode> id;
            attrs->Item(0, &id);
            answers("attribute", id.Get());
            describe("attribute", id.Get());
            ComPtr<IXmlNode> missing;
            h = attrs->GetNamedItem(HStringReference(L"nope").Get(), &missing);
            printf("GetNamedItem(nope) %08lx %s\n", h, missing ? "node" : "null");
        }
    }
    {
        ComPtr<IXmlNode> past;
        h = texts->Item(n, &past);
        printf("Item(past end) %08lx %s\n", h, past ? "node" : "null");
        ComPtr<NodeView> view;
        texts.As(&view);
        if (view) {
            ComPtr<IXmlNode> at;
            h = view->GetAt(n, &at);
            printf("GetAt(past end) %08lx %s\n", h, at ? "node" : "null");
            h = view->GetAt(1, &at);
            printf("GetAt(1) %08lx %s\n", h, at ? "node" : "null");
            unsigned size = 0;
            view->get_Size(&size);
            printf("Size %u\n", size);
        }
        ComPtr<NodeIterable> it;
        texts.As(&it);
        if (it) {
            ComPtr<NodeIterator> cursor;
            h = it->First(&cursor);
            answers("iterator", cursor.Get());
            boolean has = false;
            int count = 0;
            cursor->get_HasCurrent(&has);
            while (has) { count++; cursor->MoveNext(&has); }
            printf("iterated %d\n", count);
            ComPtr<IXmlNode> cur;
            h = cursor->get_Current(&cur);
            printf("Current at end %08lx %s\n", h, cur ? "node" : "null");
        }
    }
    {
        ComPtr<IXmlNodeList> images;
        doc->GetElementsByTagName(HStringReference(L"image").Get(), &images);
        ComPtr<IXmlNode> image = item(images.Get(), 0);
        ComPtr<IXmlNamedNodeMap> attrs;
        image->get_Attributes(&attrs);
        ComPtr<IXmlNode> src;
        h = attrs->GetNamedItem(HStringReference(L"src").Get(), &src);
        printf("GetNamedItem(src) %08lx\n", h);
        describe("src-before", src.Get());
        ComPtr<IXmlText> path = text_node(doc.Get(), L"file:///C:/a.png");
        ComPtr<IXmlNode> path_node, appended;
        path.As(&path_node);
        h = src->AppendChild(path_node.Get(), &appended);
        printf("attribute AppendChild %08lx\n", h);
        describe("src-after", src.Get());
        xml_of("image", image.Get());
    }
    xml_of("sample-cpp", doc.Get());

    // Live or not: a new <text> appended to the binding.
    {
        ComPtr<IXmlNodeList> bindings;
        doc->GetElementsByTagName(HStringReference(L"binding").Get(), &bindings);
        ComPtr<IXmlNode> binding = item(bindings.Get(), 0);
        ComPtr<IXmlElement> fresh;
        h = doc->CreateElement(HStringReference(L"text").Get(), &fresh);
        printf("CreateElement %08lx\n", h);
        ComPtr<IXmlNode> fresh_node, appended;
        fresh.As(&fresh_node);
        describe("fresh", fresh_node.Get());
        ComPtr<IXmlNode> parent;
        fresh_node->get_ParentNode(&parent);
        printf("fresh ParentNode %s\n", parent ? "node" : "null");
        h = binding->AppendChild(fresh_node.Get(), &appended);
        printf("binding AppendChild %08lx\n", h);
        UINT32 len = 0;
        texts->get_Length(&len);
        printf("old list Length after append %u (live if %u)\n", len, n + 1);
        // Moving a node: appended again elsewhere.
        ComPtr<IXmlNode> first_text = item(texts.Get(), 0);
        h = binding->AppendChild(first_text.Get(), &appended);
        printf("AppendChild of a node in the tree %08lx\n", h);
        xml_of("moved", doc.Get());
        // A node of another document.
        ComPtr<IXmlDocument> other = template_of(manager.Get(), ToastTemplateType_ToastText01);
        ComPtr<IXmlText> foreign = text_node(other.Get(), L"foreign");
        ComPtr<IXmlNode> foreign_node;
        foreign.As(&foreign_node);
        h = binding->AppendChild(foreign_node.Get(), &appended);
        printf("AppendChild of another document's node %08lx\n", h);
        h = binding->AppendChild(nullptr, &appended);
        printf("AppendChild(null) %08lx\n", h);
        ComPtr<IXmlNode> removed;
        h = binding->RemoveChild(fresh_node.Get(), &removed);
        printf("RemoveChild %08lx same %d\n", h, removed.Get() == fresh_node.Get());
        h = binding->RemoveChild(fresh_node.Get(), &removed);
        printf("RemoveChild again %08lx\n", h);
        ComPtr<IXmlNode> kids;
        BOOLEAN has = 0;
        binding->HasChildNodes((boolean *)&has);
        printf("HasChildNodes %d\n", has);
    }

    // ── The C# sample's way: NodeValue of a boxed string ──
    printf("== round sample-cs\n");
    doc = template_of(manager.Get(), ToastTemplateType_ToastImageAndText02);
    {
        ComPtr<IPropertyValueStatics> values;
        h = RoGetActivationFactory(HStringReference(RuntimeClass_Windows_Foundation_PropertyValue).Get(), IID_PPV_ARGS(&values));
        ComPtr<IXmlNodeList> images;
        doc->GetElementsByTagName(HStringReference(L"image").Get(), &images);
        ComPtr<IXmlNode> image = item(images.Get(), 0);
        ComPtr<IXmlNamedNodeMap> attrs;
        image->get_Attributes(&attrs);
        ComPtr<IXmlNode> src;
        attrs->GetNamedItem(HStringReference(L"src").Get(), &src);
        ComPtr<IInspectable> boxed;
        values->CreateString(HStringReference(L"file:///C:/b.png").Get(), &boxed);
        h = src->put_NodeValue(boxed.Get());
        printf("attribute put_NodeValue %08lx\n", h);
        describe("src", src.Get());
        ComPtr<IXmlNodeList> texts2;
        doc->GetElementsByTagName(HStringReference(L"text").Get(), &texts2);
        ComPtr<IXmlNode> t = item(texts2.Get(), 0);
        h = t->put_NodeValue(boxed.Get());
        printf("element put_NodeValue %08lx\n", h);
        ComPtr<IInspectable> number;
        values->CreateInt32(5, &number);
        h = src->put_NodeValue(number.Get());
        printf("attribute put_NodeValue(int) %08lx\n", h);
        describe("src-int", src.Get());
        h = src->put_NodeValue(nullptr);
        printf("attribute put_NodeValue(null) %08lx\n", h);
        describe("src-null", src.Get());
        // InnerText on an element.
        ComPtr<IXmlNodeSerializer> s;
        t.As(&s);
        h = s->put_InnerText(HStringReference(L"Inner").Get());
        printf("element put_InnerText %08lx\n", h);
        xml_of("text1", t.Get());
    }
    xml_of("sample-cs", doc.Get());

    // ── SetAttribute and SelectSingleNode ──
    printf("== round attributes\n");
    doc = template_of(manager.Get(), ToastTemplateType_ToastImageAndText01);
    {
        ComPtr<IXmlNodeList> images;
        doc->GetElementsByTagName(HStringReference(L"IMAGE").Get(), &images);
        UINT32 len = 9;
        images->get_Length(&len);
        printf("GetElementsByTagName(IMAGE) Length %u\n", len);
        doc->GetElementsByTagName(HStringReference(L"*").Get(), &images);
        images->get_Length(&len);
        printf("GetElementsByTagName(*) Length %u\n", len);
        doc->GetElementsByTagName(HStringReference(L"image").Get(), &images);
        ComPtr<IXmlNode> image = item(images.Get(), 0);
        ComPtr<IXmlElement> e;
        image.As(&e);
        h = e->SetAttribute(HStringReference(L"src").Get(), HStringReference(L"C:\\c.png").Get());
        printf("SetAttribute %08lx\n", h);
        h = e->SetAttribute(HStringReference(L"placement").Get(), HStringReference(L"appLogoOverride").Get());
        printf("SetAttribute new %08lx\n", h);
        HSTRING v = nullptr;
        h = e->GetAttribute(HStringReference(L"missing").Get(), &v);
        printf("GetAttribute(missing) %08lx [%ls] %s\n", h, raw(v), v ? "string" : "null-hstring");
        WindowsDeleteString(v);
        v = nullptr;
        h = e->GetAttribute(HStringReference(L"src").Get(), &v);
        printf("GetAttribute(src) %08lx [%ls]\n", h, raw(v));
        WindowsDeleteString(v);
        h = e->SetAttribute(HStringReference(L"").Get(), HStringReference(L"x").Get());
        printf("SetAttribute(empty name) %08lx\n", h);
        h = e->RemoveAttribute(HStringReference(L"id").Get());
        printf("RemoveAttribute %08lx\n", h);
        h = e->RemoveAttribute(HStringReference(L"id").Get());
        printf("RemoveAttribute again %08lx\n", h);
        ComPtr<IXmlNodeSelector> sel;
        doc.As(&sel);
        ComPtr<IXmlNode> found;
        h = sel->SelectSingleNode(HStringReference(L"//text[@id='1']").Get(), &found);
        printf("SelectSingleNode %08lx %s\n", h, found ? "node" : "null");
        h = sel->SelectSingleNode(HStringReference(L"//nothing").Get(), &found);
        printf("SelectSingleNode(none) %08lx %s\n", h, found ? "node" : "null");
        ComPtr<IXmlNodeList> all;
        h = sel->SelectNodes(HStringReference(L"/toast/visual/binding/*").Get(), &all);
        all->get_Length(&len);
        printf("SelectNodes %08lx Length %u\n", h, len);
        ComPtr<IXmlNode> el;
        image.As(&el);
        ComPtr<IXmlNode> next;
        h = el->get_NextSibling(&next);
        describe("image-next", next.Get());
        ComPtr<IXmlNode> prev;
        h = el->get_PreviousSibling(&prev);
        printf("PreviousSibling %08lx %s\n", h, prev ? "node" : "null");
        HSTRING local = nullptr;
        ComPtr<IInspectable> name;
        h = el->get_LocalName(&name);
        printf("LocalName %08lx %s\n", h, name ? "object" : "null");
        if (name) { ComPtr<IPropertyValue> pv; name.As(&pv); if (pv) { pv->GetString(&local); printf("LocalName [%ls]\n", raw(local)); WindowsDeleteString(local); } }
        ComPtr<IInspectable> ns;
        h = el->get_NamespaceUri(&ns);
        printf("NamespaceUri %08lx %s\n", h, ns ? "object" : "null");
    }
    xml_of("attributes", doc.Get());
    printf("done\n");
    return 0;
}
