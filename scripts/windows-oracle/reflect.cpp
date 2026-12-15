// What D3DReflect on Windows says of a shader with interfaces and classes
// (#418): every constant buffer, variable and type (with the type's
// interfaces, base class and subtype), the interface slots and bindings.
//
// Built and run on a GitHub Actions Windows runner (README.md):
//     cl /nologo /EHsc reflect.cpp d3dcompiler.lib dxguid.lib
//     reflect.exe shader.dxbc > shader.reflect.txt
#include <windows.h>
#include <d3dcompiler.h>
#include <d3d11shader.h>
#include <stdio.h>
#include <vector>
#include <string>

static std::vector<ID3D11ShaderReflectionType *> seen;

static std::string type_name(ID3D11ShaderReflectionType *t)
{
    D3D11_SHADER_TYPE_DESC d;
    if (!t)
        return "(null)";
    if (FAILED(t->GetDesc(&d)))
        return "(invalid)";
    return d.Name ? d.Name : "(no name)";
}

static void type(ID3D11ShaderReflectionType *t, int depth)
{
    D3D11_SHADER_TYPE_DESC d;
    std::string pad(depth * 2, ' ');
    HRESULT hr = t->GetDesc(&d);
    if (FAILED(hr)) {
        printf("%stype: GetDesc 0x%08lx\n", pad.c_str(), (unsigned long)hr);
        return;
    }
    bool known = false;
    for (auto *s : seen)
        known |= s == t;
    if (!known)
        seen.push_back(t);
    printf("%stype %s: class %u kind %u rows %u columns %u elements %u members %u offset %u\n", pad.c_str(), d.Name ? d.Name : "(no name)",
           d.Class, d.Type, d.Rows, d.Columns, d.Elements, d.Members, d.Offset);
    UINT n = t->GetNumInterfaces();
    printf("%s  interfaces %u:", pad.c_str(), n);
    for (UINT i = 0; i < n; i++)
        printf(" %s", type_name(t->GetInterfaceByIndex(i)).c_str());
    printf("\n%s  interface[%u] (past the end): %s\n", pad.c_str(), n, type_name(t->GetInterfaceByIndex(n)).c_str());
    printf("%s  base class: %s\n", pad.c_str(), type_name(t->GetBaseClass()).c_str());
    printf("%s  subtype: %s\n", pad.c_str(), type_name(t->GetSubType()).c_str());
    for (UINT i = 0; i < d.Members; i++) {
        printf("%s  member %u %s:\n", pad.c_str(), i, t->GetMemberTypeName(i) ? t->GetMemberTypeName(i) : "(null)");
        type(t->GetMemberTypeByIndex(i), depth + 2);
    }
    ID3D11ShaderReflectionType *base = t->GetBaseClass();
    if (base && depth < 8) {
        printf("%s  base class in full:\n", pad.c_str());
        type(base, depth + 2);
    }
    for (UINT i = 0; i < n && depth < 8; i++) {
        printf("%s  interface %u in full:\n", pad.c_str(), i);
        type(t->GetInterfaceByIndex(i), depth + 2);
    }
}

int main(int argc, char **argv)
{
    if (argc < 2) {
        fprintf(stderr, "usage: reflect FILE.dxbc\n");
        return 2;
    }
    FILE *f = fopen(argv[1], "rb");
    if (!f) {
        perror(argv[1]);
        return 1;
    }
    std::vector<unsigned char> code;
    int c;
    while ((c = fgetc(f)) != EOF)
        code.push_back((unsigned char)c);
    fclose(f);

    ID3D11ShaderReflection *r = nullptr;
    HRESULT hr = D3DReflect(code.data(), code.size(), IID_ID3D11ShaderReflection, (void **)&r);
    printf("D3DReflect 0x%08lx\n", (unsigned long)hr);
    if (FAILED(hr))
        return 1;
    D3D11_SHADER_DESC sd;
    r->GetDesc(&sd);
    printf("version 0x%x creator \"%s\" flags 0x%x cbuffers %u bound %u inputs %u outputs %u instructions %u temps %u\n", sd.Version,
           sd.Creator, sd.Flags, sd.ConstantBuffers, sd.BoundResources, sd.InputParameters, sd.OutputParameters, sd.InstructionCount,
           sd.TempRegisterCount);
    printf("interface slots %u\n", r->GetNumInterfaceSlots());
    for (UINT i = 0; i < sd.BoundResources; i++) {
        D3D11_SHADER_INPUT_BIND_DESC b;
        r->GetResourceBindingDesc(i, &b);
        printf("binding %u %s: type %u point %u count %u flags 0x%x return %u dimension %u samples %u\n", i, b.Name, b.Type, b.BindPoint,
               b.BindCount, b.uFlags, b.ReturnType, b.Dimension, b.NumSamples);
    }
    for (UINT i = 0; i < sd.ConstantBuffers; i++) {
        ID3D11ShaderReflectionConstantBuffer *cb = r->GetConstantBufferByIndex(i);
        D3D11_SHADER_BUFFER_DESC bd;
        cb->GetDesc(&bd);
        printf("cbuffer %u %s: type %u variables %u size %u flags 0x%x\n", i, bd.Name, bd.Type, bd.Variables, bd.Size, bd.uFlags);
        for (UINT k = 0; k < bd.Variables; k++) {
            ID3D11ShaderReflectionVariable *v = cb->GetVariableByIndex(k);
            D3D11_SHADER_VARIABLE_DESC vd;
            v->GetDesc(&vd);
            printf("  variable %u %s: offset %u size %u flags 0x%x default %s texture %d+%u sampler %d+%u\n", k, vd.Name, vd.StartOffset,
                   vd.Size, vd.uFlags, vd.DefaultValue ? "yes" : "no", (int)vd.StartTexture, vd.TextureSize, (int)vd.StartSampler,
                   vd.SamplerSize);
            printf("    interface slot(0) %d slot(1) %d slot(2) %d\n", (int)v->GetInterfaceSlot(0), (int)v->GetInterfaceSlot(1),
                   (int)v->GetInterfaceSlot(2));
            type(v->GetType(), 2);
        }
    }
    printf("implements (row type implements column interface):\n");
    for (size_t a = 0; a < seen.size(); a++)
        for (size_t b = 0; b < seen.size(); b++) {
            D3D11_SHADER_TYPE_DESC da, db;
            seen[a]->GetDesc(&da);
            seen[b]->GetDesc(&db);
            if (db.Class != D3D_SVC_INTERFACE_CLASS && db.Class != D3D_SVC_INTERFACE_POINTER)
                continue;
            HRESULT h = seen[a]->ImplementsInterface(seen[b]);
            HRESULT o = seen[a]->IsOfType(seen[b]);
            printf("  %s / %s: implements 0x%08lx of type 0x%08lx\n", da.Name ? da.Name : "?", db.Name ? db.Name : "?", (unsigned long)h,
                   (unsigned long)o);
        }
    r->Release();
    return 0;
}
