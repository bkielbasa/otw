#!/usr/bin/env python3
"""Generate scripts/win32-metadata/x64-args.txt: which arguments of each
Win32 function are pointers or pointer-sized on x64 (#2123).

    scripts/win32-pointers.py WINMD [--root DIR] [--out FILE] [--version V]
    scripts/win32-pointers.py --self-test

A 64-bit program's pointers may lie above 4 GiB; OTW's handlers that read
an argument as 32 bits cut them (#1919, #2028). Which arguments are
pointers is in Microsoft's Win32 metadata: `Windows.Win32.winmd`, an
ECMA-335 metadata file in the Microsoft.Windows.SDK.Win32Metadata NuGet
package, released at https://github.com/microsoft/win32metadata/releases.
This script reads it with a small ECMA-335 table reader (`Metadata`) and
writes one line per function of a DLL OTW serves:

    DLL NAME KINDS RET

KINDS has one letter per argument, RET the return value's (`-` void):

    p  a pointer the function reads      o  a pointer it writes
    b  a pointer it reads and writes     h  a handle or other pointer-
    z  a pointer-sized integer              sized typedef (HWND, HANDLE,
       (SIZE_T, ULONG_PTR, INT_PTR)         LPARAM, WPARAM, LRESULT)
    s  a structure by value of more than 8 bytes (x64 passes its address)
    v  a structure by value of up to 8 bytes (in a register)
    q  a 64-bit integer (not a pointer)  i  an integer of 32 bits or less
    f  a float or a double

Only names, positions and kinds are kept: no documentation text. The
winmd is not kept in the repository.

Without --out it writes two tables more (docs/win32-metadata.md):
x86-args.txt, the x86 calls that are not one stdcall dword per argument
(#2127, `x86_functions`), and x64-structs.txt, the x64 and x86 offsets of
the structures OTW's functions take by pointer and its layouts name
(#2125, `structure_lines`).

Source and licence: generated from Windows.Win32.winmd of Microsoft's
Win32 metadata (https://github.com/microsoft/win32metadata), whose
README says the metadata assemblies are under the MIT License; its
copyright and permission notice is MIT_NOTICE below, and the generated
file carries it.

To regenerate: download the package's .nupkg from the release page (it
is a zip), take Windows.Win32.winmd out of it and run

    scripts/win32-pointers.py PATH/Windows.Win32.winmd --version 71.0.60-preview
"""

import argparse
import importlib.util
import os
import struct
import sys

MIT_NOTICE = """MIT License

Copyright (c) Microsoft Corporation.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE"""

OUT = "scripts/win32-metadata/x64-args.txt"
# The x86 calls that are not one stdcall dword per argument (#2127) and
# the structures OTW's functions take by pointer (#2125).
OUT_X86 = "scripts/win32-metadata/x86-args.txt"
OUT_STRUCTS = "scripts/win32-metadata/x64-structs.txt"

# ECMA-335 II.24.2.6: the coded indices (their tables, in tag order;
# None an unused tag) and the tables' columns. A column is "2"/"4"/"1"
# (a constant's bytes), "s"/"g"/"b" (a #Strings/#GUID/#Blob index), a
# table number (an index into it) or a coded index's name.
CODED = {
    "TypeDefOrRef": [0x02, 0x01, 0x1B],
    "HasConstant": [0x04, 0x08, 0x17],
    "HasCustomAttribute": [0x06, 0x04, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x00, 0x0E, 0x17, 0x14, 0x11,
                           0x1A, 0x1B, 0x20, 0x23, 0x26, 0x27, 0x28, 0x2A, 0x2C, 0x2B],
    "HasFieldMarshal": [0x04, 0x08],
    "HasDeclSecurity": [0x02, 0x06, 0x20],
    "MemberRefParent": [0x02, 0x01, 0x1A, 0x06, 0x1B],
    "HasSemantics": [0x14, 0x17],
    "MethodDefOrRef": [0x06, 0x0A],
    "MemberForwarded": [0x04, 0x06],
    "Implementation": [0x26, 0x23, 0x27],
    "CustomAttributeType": [None, None, 0x06, 0x0A, None],
    "ResolutionScope": [0x00, 0x1A, 0x23, 0x01],
    "TypeOrMethodDef": [0x02, 0x06],
}
TABLES = {
    0x00: ("Module", ["2", "s", "g", "g", "g"]),
    0x01: ("TypeRef", ["ResolutionScope", "s", "s"]),
    0x02: ("TypeDef", ["4", "s", "s", "TypeDefOrRef", 0x04, 0x06]),
    0x03: ("FieldPtr", [0x04]),
    0x04: ("Field", ["2", "s", "b"]),
    0x05: ("MethodPtr", [0x06]),
    0x06: ("MethodDef", ["4", "2", "2", "s", "b", 0x08]),
    0x07: ("ParamPtr", [0x08]),
    0x08: ("Param", ["2", "2", "s"]),
    0x09: ("InterfaceImpl", [0x02, "TypeDefOrRef"]),
    0x0A: ("MemberRef", ["MemberRefParent", "s", "b"]),
    0x0B: ("Constant", ["1", "1", "HasConstant", "b"]),
    0x0C: ("CustomAttribute", ["HasCustomAttribute", "CustomAttributeType", "b"]),
    0x0D: ("FieldMarshal", ["HasFieldMarshal", "b"]),
    0x0E: ("DeclSecurity", ["2", "HasDeclSecurity", "b"]),
    0x0F: ("ClassLayout", ["2", "4", 0x02]),
    0x10: ("FieldLayout", ["4", 0x04]),
    0x11: ("StandAloneSig", ["b"]),
    0x12: ("EventMap", [0x02, 0x14]),
    0x13: ("EventPtr", [0x14]),
    0x14: ("Event", ["2", "s", "TypeDefOrRef"]),
    0x15: ("PropertyMap", [0x02, 0x17]),
    0x16: ("PropertyPtr", [0x17]),
    0x17: ("Property", ["2", "s", "b"]),
    0x18: ("MethodSemantics", ["2", 0x06, "HasSemantics"]),
    0x19: ("MethodImpl", [0x02, "MethodDefOrRef", "MethodDefOrRef"]),
    0x1A: ("ModuleRef", ["s"]),
    0x1B: ("TypeSpec", ["b"]),
    0x1C: ("ImplMap", ["2", "MemberForwarded", "s", 0x1A]),
    0x1D: ("FieldRVA", ["4", 0x04]),
    0x1E: ("EncLog", ["4", "4"]),
    0x1F: ("EncMap", ["4"]),
    0x20: ("Assembly", ["4", "2", "2", "2", "2", "4", "b", "s", "s"]),
    0x21: ("AssemblyProcessor", ["4"]),
    0x22: ("AssemblyOS", ["4", "4", "4"]),
    0x23: ("AssemblyRef", ["2", "2", "2", "2", "4", "b", "s", "s", "b"]),
    0x24: ("AssemblyRefProcessor", ["4", 0x23]),
    0x25: ("AssemblyRefOS", ["4", "4", "4", 0x23]),
    0x26: ("File", ["4", "s", "b"]),
    0x27: ("ExportedType", ["4", "4", "s", "s", "Implementation"]),
    0x28: ("ManifestResource", ["4", "4", "s", "Implementation"]),
    0x29: ("NestedClass", [0x02, 0x02]),
    0x2A: ("GenericParam", ["2", "2", "TypeOrMethodDef", "s"]),
    0x2B: ("MethodSpec", ["MethodDefOrRef", "b"]),
    0x2C: ("GenericParamConstraint", [0x2A, "TypeDefOrRef"]),
}
TABLE_NO = {name: no for no, (name, _) in TABLES.items()}


def coded_bits(tags):
    return max(1, (len(tags) - 1).bit_length())


def compressed(data, at):
    """An ECMA-335 compressed unsigned integer at `at`: (value, next)."""
    b = data[at]
    if b < 0x80:
        return b, at + 1
    if b < 0xC0:
        return ((b & 0x3F) << 8) | data[at + 1], at + 2
    return ((b & 0x1F) << 24) | (data[at + 1] << 16) | (data[at + 2] << 8) | data[at + 3], at + 4


def metadata_root(data):
    """The metadata root's offset in a PE file's bytes (or 0 for a bare
    metadata root, as the self-test writes)."""
    if data[:4] == b"BSJB":
        return 0
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    sections, optional = struct.unpack_from("<H", data, pe + 6)[0], struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    directories = opt + (112 if struct.unpack_from("<H", data, opt)[0] == 0x20B else 96)
    cli_rva = struct.unpack_from("<I", data, directories + 14 * 8)[0]

    def offset(rva):
        for i in range(sections):
            s = opt + optional + 40 * i
            size, va, _, raw = struct.unpack_from("<IIII", data, s + 8)
            if va <= rva < va + size:
                return rva - va + raw
        raise ValueError(f"RVA {rva:#x} is in no section")

    cli = offset(cli_rva)
    return offset(struct.unpack_from("<I", data, cli + 8)[0])


class Metadata:
    """The tables (rows of column values, 1-based like the indices) and
    the heaps of an ECMA-335 metadata file."""

    def __init__(self, data):
        root = metadata_root(data)
        if data[root:root + 4] != b"BSJB":
            raise ValueError("no ECMA-335 metadata root")
        length = struct.unpack_from("<I", data, root + 12)[0]
        at = root + 16 + length + 2
        count = struct.unpack_from("<H", data, at)[0]
        at += 2
        streams = {}
        for _ in range(count):
            offset, size = struct.unpack_from("<II", data, at)
            end = data.index(b"\0", at + 8)
            streams[data[at + 8:end].decode()] = data[root + offset:root + offset + size]
            at = (end + 4) & ~3
        self.strings, self.blobs = streams.get("#Strings", b""), streams.get("#Blob", b"")
        tables = streams.get("#~") or streams["#-"]
        heaps = tables[6]
        valid = struct.unpack_from("<Q", tables, 8)[0]
        at = 24
        rows = {}
        for no in range(64):
            if valid >> no & 1:
                rows[no] = struct.unpack_from("<I", tables, at)[0]
                at += 4
        self.rows = rows
        sizes = {"s": 4 if heaps & 1 else 2, "g": 4 if heaps & 2 else 2, "b": 4 if heaps & 4 else 2,
                 "1": 1, "2": 2, "4": 4}

        def size(column):
            if isinstance(column, int):
                return 2 if rows.get(column, 0) < 1 << 16 else 4
            if column in sizes:
                return sizes[column]
            tags = CODED[column]
            most = max(rows.get(t, 0) for t in tags if t is not None)
            return 2 if most < 1 << (16 - coded_bits(tags)) else 4

        self.table = {}
        for no in sorted(rows):
            if no not in TABLES:
                raise ValueError(f"table {no:#x} is not an ECMA-335 table")
            name, columns = TABLES[no]
            widths = [size(c) for c in columns]
            found = [None]
            for _ in range(rows[no]):
                row = []
                for column, width in zip(columns, widths):
                    value = int.from_bytes(tables[at:at + width], "little")
                    at += width
                    if isinstance(column, str) and column in CODED:
                        tags = CODED[column]
                        bits = coded_bits(tags)
                        value = (tags[value & ((1 << bits) - 1)], value >> bits)
                    row.append(value)
                found.append(row)
            self.table[name] = found

    def rows_of(self, name):
        return self.table.get(name, [None])

    def string(self, at):
        return self.strings[at:self.strings.index(b"\0", at)].decode("utf-8")

    def blob(self, at):
        size, start = compressed(self.blobs, at)
        return self.blobs[start:start + size]

    def run(self, table, row, column, list_table):
        """The rows `row`'s list column `column` in `table` owns."""
        rows = self.rows_of(table)
        first = rows[row][column]
        last = rows[row + 1][column] if row + 1 < len(rows) else len(self.rows_of(list_table))
        return range(first, last)


# ECMA-335 II.23.1.16: the element types.
PRIMITIVE = {0x02: ("i", 1), 0x03: ("i", 2), 0x04: ("i", 1), 0x05: ("i", 1), 0x06: ("i", 2), 0x07: ("i", 2),
             0x08: ("i", 4), 0x09: ("i", 4), 0x0A: ("q", 8), 0x0B: ("q", 8), 0x0C: ("f", 4), 0x0D: ("f", 8),
             0x18: ("z", 8), 0x19: ("z", 8)}
POINTERS = {0x0E, 0x0F, 0x10, 0x12, 0x1B, 0x1C, 0x1D, 0x14}


def type_sig(data, at):
    """A type in a signature at `at`: ((element, token or inner type), next).
    `element` is the element type; a VALUETYPE's / CLASS's token is
    (table, row); custom modifiers are skipped."""
    while data[at] in (0x1F, 0x20, 0x45):
        if data[at] == 0x45:
            at += 1
        else:
            _, at = compressed(data, at + 1)
    element = data[at]
    at += 1
    if element in (0x11, 0x12):
        coded, at = compressed(data, at)
        return (element, ([0x02, 0x01, 0x1B][coded & 3], coded >> 2)), at
    if element in (0x0F, 0x10, 0x1D, 0x45):
        inner, at = type_sig(data, at)
        return (element, inner), at
    if element == 0x14:
        inner, at = type_sig(data, at)
        _, at = compressed(data, at)
        sizes, at = compressed(data, at)
        dims = []
        for _ in range(sizes):
            n, at = compressed(data, at)
            dims.append(n)
        bounds, at = compressed(data, at)
        for _ in range(bounds):
            _, at = compressed(data, at)
        return (element, (inner, dims)), at
    if element == 0x1B:
        _, at = method_sig(data, at)
        return (element, None), at
    if element in (0x13, 0x1E):
        _, at = compressed(data, at)
        return (element, None), at
    if element == 0x15:
        inner, at = type_sig(data, at)
        n, at = compressed(data, at)
        for _ in range(n):
            _, at = type_sig(data, at)
        return (element, inner), at
    return (element, None), at


def method_sig(data, at=0):
    """A method signature: ((return type, [parameter types]), next)."""
    convention = data[at]
    at += 1
    if convention & 0x10:
        _, at = compressed(data, at)
    count, at = compressed(data, at)
    ret, at = type_sig(data, at)
    params = []
    for _ in range(count):
        if data[at] == 0x41:
            at += 1
        p, at = type_sig(data, at)
        params.append(p)
    return (ret, params), at


class Types:
    """The TypeDefs by name, the kinds and x64 sizes of types."""

    def __init__(self, md, arch=2):
        """`arch`: the architecture (SupportedArchitectureAttribute's flag,
        x64 2, x86 1) whose structure a name means when the metadata has
        one per architecture (CONTEXT)."""
        self.md = md
        typedefs = md.rows_of("TypeDef")
        enclosing = {row[0]: row[1] for row in md.rows_of("NestedClass")[1:]}
        self.key_of = {}
        for i in range(1, len(typedefs)):
            self.key_of[i] = self._key(i, enclosing)
        self.layout = {row[2]: (row[0], row[1]) for row in md.rows_of("ClassLayout")[1:]}
        self.offset = {row[1]: row[0] for row in md.rows_of("FieldLayout")[1:]}
        self.attrs = {}
        self.arch_of = {}
        for parent, ctor, value in md.rows_of("CustomAttribute")[1:]:
            if parent[0] == 0x02:
                name = self.attribute_name(ctor)
                self.attrs.setdefault(parent[1], set()).add(name)
                if name == "SupportedArchitectureAttribute":
                    self.arch_of[parent[1]] = struct.unpack_from("<i", md.blob(value), 2)[0]
        # A nested type (an anonymous union) is its outermost type's
        # architecture's.
        def outermost(i):
            while i in enclosing:
                i = enclosing[i]
            return i
        self.by_key = {}
        for i, k in self.key_of.items():
            if k not in self.by_key or self.arch_of.get(outermost(i), arch) & arch:
                self.by_key[k] = i
        self._sizes = {}

    def _key(self, i, enclosing):
        _, name, namespace = self.md.rows_of("TypeDef")[i][:3]
        if i in enclosing:
            return (self._key(enclosing[i], enclosing), self.md.string(name))
        return (self.md.string(namespace), self.md.string(name))

    def ref_key(self, row):
        scope, name, namespace = self.md.rows_of("TypeRef")[row]
        if scope[0] == 0x01:
            return (self.ref_key(scope[1]), self.md.string(name))
        return (self.md.string(namespace), self.md.string(name))

    def attribute_name(self, ctor):
        table, row = ctor
        if table == 0x0A:
            parent = self.md.rows_of("MemberRef")[row][0]
            if parent[0] == 0x01:
                return self.ref_key(parent[1])[1]
        return ""

    def resolve(self, token):
        """A token's (key, TypeDef row or None)."""
        table, row = token
        if table == 0x02:
            # (A structure one per architecture, TBBUTTON, named in one
            # that is not: the architecture's own.)
            return self.key_of[row], self.by_key.get(self.key_of[row], row)
        if table == 0x01:
            key = self.ref_key(row)
            return key, self.by_key.get(key)
        return None, None

    def fields(self, row):
        md = self.md
        for f in md.run("TypeDef", row, 4, "Field"):
            flags, name, sig = md.rows_of("Field")[f]
            if flags & 0x10:
                continue
            blob = md.blob(sig)
            t, _ = type_sig(blob, 1)
            yield f, md.string(name), t

    def extends(self, row):
        base = self.md.rows_of("TypeDef")[row][3]
        if base[1] == 0:
            return None
        return self.resolve(base)[0]

    def size_align(self, t, pointer=8):
        """A type's (size, alignment); `pointer` is the pointer size (8 on
        x64, 4 on x86)."""
        element, inner = t
        if element in PRIMITIVE:
            size = PRIMITIVE[element][1]
            if element in (0x18, 0x19):
                size = pointer
            return size, size
        if element in POINTERS and element != 0x14:
            return pointer, pointer
        if element == 0x14:
            size, align = self.size_align(inner[0], pointer)
            count = 1
            for d in inner[1]:
                count *= d
            return size * count, align
        if element == 0x11:
            key, row = self.resolve(inner)
            if key == ("System", "Guid"):
                return 16, 4
            if row is None:
                return pointer, pointer
            return self.struct_size(row, pointer)
        return pointer, pointer

    def struct_size(self, row, pointer=8):
        return self.struct_layout(row, pointer)[:2]

    def struct_layout(self, row, pointer=8):
        """A structure's (size, alignment, [(field, offset, field's type)])
        for the pointer size."""
        key = (row, pointer)
        if key in self._sizes:
            return self._sizes[key]
        self._sizes[key] = (pointer, pointer, [])
        if self.extends(row) == ("System", "Enum"):
            sizes = [self.size_align(t, pointer) for _, name, t in self.fields(row)]
            result = (sizes[0] if sizes else (4, 4)) + ([],)
        else:
            packing, class_size = self.layout.get(row, (0, 0))
            explicit = self.md.rows_of("TypeDef")[row][0] & 0x18 == 0x10
            end, align = 0, 1
            placed = []
            for f, name, t in self.fields(row):
                size, a = self.size_align(t, pointer)
                if packing:
                    a = min(a, packing)
                at = self.offset.get(f, 0) if explicit else (end + a - 1) // a * a
                end = max(end, at + size) if explicit else at + size
                align = max(align, a)
                placed.append((name, at, t))
            size = max(class_size, (end + align - 1) // align * align)
            result = (size, align, placed)
        self._sizes[key] = result
        return result

    def kind(self, t):
        """The letter of a parameter's or a return value's type (see the
        module's docstring), before in/out."""
        element, inner = t
        if element == 0x01:
            return "-"
        if element in PRIMITIVE:
            return PRIMITIVE[element][0]
        if element in POINTERS:
            return "p"
        if element == 0x11:
            key, row = self.resolve(inner)
            if key == ("System", "Guid"):
                return "s"
            if row is None:
                return "v"
            if self.extends(row) == ("System", "Enum"):
                return next((self.kind(t) for _, _, t in self.fields(row)), "i")
            fields = list(self.fields(row))
            if "NativeTypedefAttribute" in self.attrs.get(row, set()) and len(fields) == 1:
                # HWND, HANDLE, LPARAM (an IntPtr or a void*): a handle;
                # PWSTR, BSTR (a char*, a ushort*): a pointer; BOOL: an int.
                field = fields[0][2]
                if field[0] in (0x18, 0x19) or (field[0] == 0x0F and field[1][0] == 0x01):
                    return "h"
                return self.kind(field)
            size, _ = self.struct_size(row)
            return "s" if size > 8 or size not in (1, 2, 4, 8) else "v"
        return "p"


# Param flags (ECMA-335 II.23.1.13).
PARAM_IN, PARAM_OUT = 0x1, 0x2
# win32metadata's SupportedArchitectureAttribute's flags.
X64 = 2


def architectures(md, types):
    """{MethodDef row: the architecture flags it is limited to}."""
    found = {}
    for parent, ctor, value in md.rows_of("CustomAttribute")[1:]:
        if parent[0] == 0x06 and types.attribute_name(ctor) == "SupportedArchitectureAttribute":
            blob = md.blob(value)
            found[parent[1]] = struct.unpack_from("<i", blob, 2)[0]
    return found


def functions(md):
    """(dll, name, kinds, ret) of each imported function the metadata
    describes for x64."""
    types = Types(md)
    arch = architectures(md, types)
    methods = md.rows_of("MethodDef")
    params = md.rows_of("Param")
    modules = md.rows_of("ModuleRef")
    found = {}
    for flags, member, name, module in md.rows_of("ImplMap")[1:]:
        if member[0] != 0x06:
            continue
        row = member[1]
        if arch.get(row, X64) & X64 == 0:
            continue
        sig = methods[row][4]
        (ret, args), _ = method_sig(md.blob(sig))
        directions = {}
        for p in md.run("MethodDef", row, 5, "Param"):
            pflags, sequence, _ = params[p]
            directions[sequence] = pflags
        kinds = ""
        for i, t in enumerate(args, 1):
            k = types.kind(t)
            if k == "p":
                d = directions.get(i, 0) & (PARAM_IN | PARAM_OUT)
                k = {PARAM_OUT: "o", PARAM_IN | PARAM_OUT: "b"}.get(d, "p")
            kinds += k
        dll = md.string(modules[module][0])
        if not dll.lower().endswith((".dll", ".drv", ".exe", ".sys", ".cpl", ".ocx")):
            dll += ".dll"
        found[(dll.lower(), md.string(name))] = types.kind(ret)[0] if ret else "-", kinds
    return sorted((dll, name, kinds, ret) for (dll, name), (ret, kinds) in found.items())


# ImplMap's calling convention (ECMA-335 II.23.1.8): WINAPI (stdcall on
# x86) and cdecl; a VARARG signature (II.23.2.1) is cdecl too.
CALL_CONV_MASK, CALL_CONV_CDECL = 0x700, 0x200
SIG_VARARG = 0x5
X86 = 1


def x86_functions(md):
    """(dll, name, dwords, convention) of each imported function the
    metadata describes for x86: the stack dwords its arguments take (a
    double, a 64-bit integer or an 8-byte structure by value two, a larger
    structure by value all of its own) and `s` (stdcall: the callee pops
    them), `c` (cdecl: the caller does) or `v` (varargs, cdecl)."""
    types = Types(md, X86)
    arch = architectures(md, types)
    methods = md.rows_of("MethodDef")
    modules = md.rows_of("ModuleRef")
    found = {}
    for flags, member, name, module in md.rows_of("ImplMap")[1:]:
        if member[0] != 0x06:
            continue
        row = member[1]
        if arch.get(row, X86) & X86 == 0:
            continue
        blob = md.blob(methods[row][4])
        (_, args), _ = method_sig(blob)
        dwords = sum(max(1, (types.size_align(t, 4)[0] + 3) // 4) for t in args)
        if blob[0] & 0xF == SIG_VARARG:
            convention = "v"
        elif flags & CALL_CONV_MASK == CALL_CONV_CDECL:
            convention = "c"
        else:
            convention = "s"
        dll = md.string(modules[module][0])
        if not dll.lower().endswith((".dll", ".drv", ".exe", ".sys", ".cpl", ".ocx")):
            dll += ".dll"
        found[(dll.lower(), md.string(name))] = (dwords, convention)
    return sorted((dll, name, dwords, conv) for (dll, name), (dwords, conv) in found.items())


def pointed_structures(md, types, wanted):
    """The TypeDef rows of the structures the functions named in `wanted`
    take by pointer (x64's view of the metadata), by name."""
    methods = md.rows_of("MethodDef")
    found = {}
    for _, member, name, _ in md.rows_of("ImplMap")[1:]:
        if member[0] != 0x06 or md.string(name) not in wanted:
            continue
        (_, args), _ = method_sig(md.blob(methods[member[1]][4]))
        for element, inner in args:
            if element != 0x0F or inner[0] != 0x11:
                continue
            key, row = types.resolve(inner[1])
            if row is None or types.extends(row) != ("System", "ValueType"):
                continue
            if "NativeTypedefAttribute" in types.attrs.get(row, set()) or not isinstance(key[0], str):
                continue
            found.setdefault(key[1], row)
    return found


def named_structures(types, names):
    """The TypeDef rows of the top-level structures named in `names`
    (OTW's layouts' names: those a window message carries are no
    function's argument), by name."""
    found = {}
    for key, row in sorted(types.by_key.items(), key=lambda item: item[1]):
        if isinstance(key[0], str) and key[1] in names and types.extends(row) == ("System", "ValueType") \
                and "NativeTypedefAttribute" not in types.attrs.get(row, set()):
            found.setdefault(key[1], row)
    return found


def flat_fields(types, row, pointer, prefix="", base=0, depth=0):
    """{path: (offset, size)} of a structure's fields, those of the
    structures and unions it holds by value inside it (`pt.x`)."""
    out = {}
    _, _, placed = types.struct_layout(row, pointer)
    for name, at, t in placed:
        size, _ = types.size_align(t, pointer)
        path = prefix + name
        out[path] = (base + at, size)
        if t[0] == 0x11 and depth < 6:
            key, inner = types.resolve(t[1])
            if inner is not None and key != ("System", "Guid") and types.extends(inner) == ("System", "ValueType") \
                    and "NativeTypedefAttribute" not in types.attrs.get(inner, set()):
                out.update(flat_fields(types, inner, pointer, path + ".", base + at, depth + 1))
    return out


def structure_lines(md, wanted, version, named=()):
    """The x64 structure table's lines (#2125): for each structure the
    functions in `wanted` take by pointer, and each one `named`, `NAME
    SIZE64 SIZE32`, then `NAME.FIELD OFFSET64 SIZE64 OFFSET32 SIZE32` per
    field (`-` where x86 has no such field)."""
    t64, t32 = Types(md, X64), Types(md, X86)
    header = [
        "# The x64 (and x86) sizes and field offsets of the structures the",
        "# functions OTW implements take by pointer and those OTW's layouts",
        "# name (#2125): NAME SIZE64 SIZE32,",
        "# then NAME.FIELD OFFSET64 SIZE64 OFFSET32 SIZE32 (a structure or union",
        "# held inside another has its fields as NAME.FIELD.INNER). Generated by",
        f"# scripts/win32-pointers.py from Windows.Win32.winmd of Microsoft's Win32 metadata {version}",
        "# (https://github.com/microsoft/win32metadata), under the MIT License;",
        "# names and numbers only. Do not edit.",
        "#",
    ] + ["# " + line if line else "#" for line in MIT_NOTICE.splitlines()]
    out = []
    structures = named_structures(t64, set(named))
    structures.update(pointed_structures(md, t64, wanted))
    for name, row in sorted(structures.items()):
        size64 = t64.struct_size(row, 8)[0]
        row32 = t32.by_key.get(t64.key_of[row], row)
        size32 = t32.struct_size(row32, 4)[0]
        fields32 = flat_fields(t32, row32, 4)
        out.append(f"{name} {size64} {size32}")
        for path, (at, size) in flat_fields(t64, row, 8).items():
            at32, size32 = fields32.get(path, ("-", "-"))
            out.append(f"{name}.{path} {at} {size} {at32} {size32}")
    return header + out


def read_structures(path):
    """{name: (size64, size32, {field: (offset64, size64, offset32, size32)})}
    of a generated structure table; x86's `-` is None."""
    found = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            parts = line.split()
            number = [None if p == "-" else int(p) for p in parts[1:]]
            if len(parts) == 3:
                found[parts[0]] = (number[0], number[1], {})
            else:
                name, _, field = parts[0].partition(".")
                found[name][2][field] = tuple(number)
    return found


def x86_table_lines(rows86, rows64, dlls, host, version):
    """The x86 table's lines: only the functions whose x86 call is not one
    stdcall dword per argument of x64-args.txt (`DLL NAME DWORDS CONV`),
    and `DLL NAME - -` for those x86 does not have."""
    header = [
        "# How many stack dwords each Win32 function's arguments take on x86 and",
        "# who pops them (#2127), for the functions whose call is not one stdcall",
        "# dword per argument of x64-args.txt: DLL, function, the dwords, `s`",
        "# stdcall (the function pops them), `c` cdecl or `v` varargs (the caller",
        "# does); `- -` a function x86 does not have. Only the DLLs OTW serves.",
        "# Generated by scripts/win32-pointers.py from Windows.Win32.winmd of",
        f"# Microsoft's Win32 metadata {version}",
        "# (https://github.com/microsoft/win32metadata), under the MIT License;",
        "# names and numbers only. Do not edit.",
        "#",
    ] + ["# " + line if line else "#" for line in MIT_NOTICE.splitlines()]
    x64 = {(dll, name): kinds for dll, name, kinds, _ in rows64}
    x86 = {(dll, name): (dwords, conv) for dll, name, dwords, conv in rows86}
    out = []
    for (dll, name) in set(x64) | set(x86):
        served_as = (host(dll) or dll).lower()
        if served_as not in dlls:
            continue
        if (dll, name) not in x86:
            out.append(f"{served_as} {name} - -")
            continue
        dwords, conv = x86[(dll, name)]
        if conv != "s" or (dll, name) not in x64 or dwords != len(x64[(dll, name)]):
            out.append(f"{served_as} {name} {dwords} {conv}")
    return header + sorted(set(out))


def read_x86_table(path):
    """{(dll, name): (dwords, convention)} of a generated x86 table; None
    for a function x86 does not have."""
    found = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            dll, name, dwords, conv = line.split()
            found[(dll, name)] = None if dwords == "-" else (int(dwords), conv)
    return found


def load_script(root, name):
    path = os.path.join(root, "scripts", name)
    spec = importlib.util.spec_from_file_location(name[:-3].replace("-", "_"), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def load_inventory(root):
    return load_script(root, "api-inventory.py")


def served(root):
    """The lowercase names of the DLLs OTW serves, and api-inventory's
    module (for `api_set_host`)."""
    inventory = load_inventory(root)
    with_functions, _ = inventory.builtin_dlls(root)
    return {d.lower() for d in with_functions}, inventory


def table_lines(rows, dlls, host, version):
    header = [
        "# Which arguments of each Win32 function are pointers or pointer-sized on",
        "# x64 (#2123): DLL, function, one letter per argument, the return value's",
        "# letter (scripts/win32-pointers.py's docstring has the letters). Only the",
        "# DLLs OTW serves. Generated by scripts/win32-pointers.py from",
        f"# Windows.Win32.winmd of Microsoft's Win32 metadata {version}",
        "# (https://github.com/microsoft/win32metadata), under the MIT License;",
        "# names, positions and kinds only. Do not edit.",
        "#",
    ] + ["# " + line if line else "#" for line in MIT_NOTICE.splitlines()]
    out = []
    for dll, name, kinds, ret in rows:
        served_as = (host(dll) or dll).lower()
        if served_as in dlls:
            out.append(f"{served_as} {name} {kinds or '.'} {ret}")
    return header + sorted(set(out))


def read_table(path):
    """{(dll, name): (kinds, ret)} of a generated table; `kinds` is "" for
    a function with no arguments."""
    found = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            dll, name, kinds, ret = line.split()
            found[(dll, name)] = ("" if kinds == "." else kinds, ret)
    return found


# The self-test's metadata writer: a bare metadata root (no PE around it)
# with the tables given, enough to check the reader against.
def write_metadata(tables, strings, blobs):
    """`tables` {table number: [row values]}; a coded index value is
    (table, row). Index widths are all 2 (the self-test's tables are small)."""
    out = bytearray()
    valid = 0
    for no in sorted(tables):
        valid |= 1 << no
    head = struct.pack("<IBBBBQQ", 0, 2, 0, 0, 1, valid, 0)
    head += b"".join(struct.pack("<I", len(tables[no])) for no in sorted(tables))
    out += head
    for no in sorted(tables):
        _, columns = TABLES[no]
        for row in tables[no]:
            for column, value in zip(columns, row):
                if column in ("1", "2", "4"):
                    out += value.to_bytes(int(column), "little")
                elif isinstance(column, str) and column in CODED:
                    tags = CODED[column]
                    out += struct.pack("<H", value[1] << coded_bits(tags) | tags.index(value[0]))
                else:
                    out += struct.pack("<H", value)
    streams = [("#~", bytes(out)), ("#Strings", strings), ("#Blob", blobs)]
    version = b"v4.0.30319\0\0"
    root = struct.pack("<IHHII", 0x424A5342, 1, 1, 0, len(version)) + version + struct.pack("<HH", 0, len(streams))
    headers_size = sum(8 + ((len(n) + 4) & ~3) for n, _ in streams)
    offset = len(root) + headers_size
    headers, body = b"", b""
    for name, data in streams:
        padded = data + b"\0" * (-len(data) % 4)
        raw = name.encode() + b"\0"
        headers += struct.pack("<II", offset + len(body), len(padded)) + raw + b"\0" * (-len(raw) % 4)
        body += padded
    return root + headers + body


class Heap:
    def __init__(self, blob=False):
        self.data, self.blob, self.at = bytearray(b"\0"), blob, {}

    def add(self, value):
        if value not in self.at:
            self.at[value] = len(self.data)
            self.data += (bytes([len(value)]) + value) if self.blob else value.encode() + b"\0"
        return self.at[value]


def self_test():
    assert compressed(b"\x03", 0) == (3, 1)
    assert compressed(b"\x80\x80", 0) == (0x80, 2)
    assert compressed(b"\xC0\x00\x40\x00", 0) == (0x4000, 4)
    s, b = Heap(), Heap(blob=True)
    # Types: 1 <Module>, 2 HWND (NativeTypedef, IntPtr Value), 3 RECT (4
    # ints), 4 POINT (2 ints), 5 MODE (an enum of u2), 6 Apis.
    typedefs = [
        [0, s.add("<Module>"), 0, (0x02, 0), 1, 1],
        [0x100109, s.add("HWND"), s.add("W"), (0x01, 1), 1, 1],
        [0x100109, s.add("RECT"), s.add("W"), (0x01, 1), 2, 1],
        [0x100109, s.add("POINT"), s.add("W"), (0x01, 1), 6, 1],
        [0x101, s.add("MODE"), s.add("W"), (0x01, 2), 8, 1],
        [0x181, s.add("Apis"), s.add("W"), (0x01, 3), 9, 1],
    ]
    i4 = b.add(b"\x06\x08")
    fields = [[6, s.add("Value"), b.add(b"\x06\x18")]] + [[6, s.add(n), i4] for n in "lrtb"] + \
        [[6, s.add(n), i4] for n in "xy"] + [[0x606, s.add("value__"), b.add(b"\x06\x07")]]
    typerefs = [[(0x00, 1), s.add("ValueType"), s.add("System")], [(0x00, 1), s.add("Enum"), s.add("System")],
                [(0x00, 1), s.add("Object"), s.add("System")],
                [(0x00, 1), s.add("NativeTypedefAttribute"), s.add("M")],
                [(0x00, 1), s.add("SupportedArchitectureAttribute"), s.add("M")]]
    # DrawIt(HWND, RECT* in, POINT* out, POINT by value, MODE, ulong, RECT by value) -> HWND
    sig = bytes([0, 7, 0x11, 2 << 2, 0x11, 2 << 2, 0x0F, 0x11, 3 << 2, 0x0F, 0x11, 4 << 2,
                 0x11, 4 << 2, 0x11, 5 << 2, 0x0B, 0x11, 3 << 2])
    x86only = bytes([0, 1, 0x01, 0x18])
    methods = [[0, 0, 0x96, s.add("DrawIt"), b.add(sig), 1], [0, 0, 0x96, s.add("OldIt"), b.add(x86only), 4],
               [0, 0, 0x96, s.add("NewIt"), b.add(x86only), 5]]
    params = [[1, 1, s.add("hwnd")], [1, 2, s.add("rect")], [2, 3, s.add("point")], [0, 1, s.add("p")]]
    memberrefs = [[(0x01, 4), s.add(".ctor"), b.add(b"\x20\x00\x01")],
                  [(0x01, 5), s.add(".ctor"), b.add(b"\x20\x01\x01\x08")]]
    attrs = [[(0x02, 2), (0x0A, 1), b.add(b"\x01\x00\x00\x00")],
             [(0x06, 2), (0x0A, 2), b.add(b"\x01\x00\x01\x00\x00\x00\x00\x00")],
             [(0x06, 3), (0x0A, 2), b.add(b"\x01\x00\x03\x00\x00\x00\x00\x00")]]
    modrefs = [[s.add("TEST.dll")]]
    implmap = [[0, (0x06, 1), s.add("DrawIt"), 1], [0, (0x06, 2), s.add("OldIt"), 1],
               [0, (0x06, 3), s.add("NewIt"), 1]]
    data = write_metadata({0x01: typerefs, 0x02: typedefs, 0x04: fields, 0x06: methods, 0x08: params,
                           0x0A: memberrefs, 0x0C: attrs, 0x1A: modrefs, 0x1C: implmap},
                          bytes(s.data), bytes(b.data))
    md = Metadata(data)
    assert len(md.rows_of("TypeDef")) == 7 and md.string(md.rows_of("TypeDef")[3][1]) == "RECT"
    types = Types(md)
    assert types.struct_size(3) == (16, 4) and types.struct_size(4) == (8, 4)
    assert types.struct_size(5) == (2, 2)
    got = functions(md)
    # HWND a handle, RECT* read, POINT* written, POINT in a register, the
    # enum and the u8 integers, RECT by value through its address; OldIt
    # is x86's only, NewIt also x64's.
    assert got == [("test.dll", "DrawIt", "hpoviqs", "h"), ("test.dll", "NewIt", "z", "-")], got
    lines = table_lines(got, {"test.dll"}, lambda dll: None, "0")
    assert lines[-2:] == ["test.dll DrawIt hpoviqs h", "test.dll NewIt z -"], lines[-2:]
    assert "MIT License" in "\n".join(lines)
    # x86: the POINT by value two dwords, the u8 two, the RECT four;
    # OldIt only x86's. The table keeps what is not one stdcall dword per
    # x64 argument, and says x86 lacks nothing here.
    rows86 = x86_functions(md)
    assert rows86 == [("test.dll", "DrawIt", 12, "s"), ("test.dll", "NewIt", 1, "s"), ("test.dll", "OldIt", 1, "s")], rows86
    lines86 = x86_table_lines(rows86, got, {"test.dll"}, lambda dll: None, "0")
    assert lines86[-2:] == ["test.dll DrawIt 12 s", "test.dll OldIt 1 s"], lines86[-2:]
    assert x86_table_lines(rows86[:1], got, {"test.dll"}, lambda dll: None, "0")[-1] == "test.dll NewIt - -"
    # The structures DrawIt takes by pointer, with x64's and x86's offsets.
    structs = structure_lines(md, {"DrawIt"}, "0")
    body = [l for l in structs if not l.startswith("#")]
    assert body == ["POINT 8 8", "POINT.x 0 4 0 4", "POINT.y 4 4 4 4",
                    "RECT 16 16", "RECT.l 0 4 0 4", "RECT.r 4 4 4 4", "RECT.t 8 4 8 4", "RECT.b 12 4 12 4"], body
    assert flat_fields(types, 3, 8)["b"] == (12, 4)
    print("win32-pointers self-test: ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("winmd", nargs="?")
    parser.add_argument("--root", default=".")
    parser.add_argument("--out")
    parser.add_argument("--version", default="(version not given)")
    parser.add_argument("--self-test", action="store_true")
    options = parser.parse_args()
    if options.self_test:
        self_test()
        return 0
    if not options.winmd:
        parser.error("give the path of Windows.Win32.winmd")
    with open(options.winmd, "rb") as f:
        md = Metadata(f.read())
    dlls, inventory = served(options.root)
    rows64 = functions(md)
    lines = table_lines(rows64, dlls, inventory.api_set_host, options.version)
    out = options.out or os.path.join(options.root, OUT)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print(f"win32-pointers: {sum(1 for l in lines if not l.startswith('#'))} functions -> {out}")
    if options.out:
        return 0
    x86 = x86_table_lines(x86_functions(md), rows64, dlls, inventory.api_set_host, options.version)
    implemented = inventory.Inventory.from_root(options.root).implemented_names()
    offsets = load_script(options.root, "struct-offsets.py")
    named = {candidate for name, *_ in offsets.layouts(options.root) for candidate in offsets.candidates(name)}
    structures = structure_lines(md, implemented, options.version, named)
    for path, lines, what in ((OUT_X86, x86, "x86 calls"), (OUT_STRUCTS, structures, "structure lines")):
        with open(os.path.join(options.root, path), "w", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")
        print(f"win32-pointers: {sum(1 for l in lines if not l.startswith('#'))} {what} -> {path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
