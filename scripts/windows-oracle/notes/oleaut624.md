---
program: oleaut624.c
issues: [624]
prints: "oleaut32 on the paths a script host, an event sink, a library importing another and an old automation server ..."
kept_as:
  - crates/otw-win32-core/src/win32/nt6/testdata/oleaut624-windows.txt
---

# oleaut624: `oleaut624.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `oleaut624.c` | oleaut32 on the paths a script host, an event sink, a library importing another and an old automation server take (#624), on libraries it makes with ICreateTypeLib2: CreateDispTypeInfo's description through DispGetIDsOfNames and DispInvoke (named and positional arguments, counts, kinds) and its GetTypeComp; ITypeComp::Bind and BindType of a library and a pure dispinterface, with LHashValOfNameSys' hash and with 0; ITypeInfo::Invoke, DispInvoke and CreateStdDispatch's Invoke of a pure dispinterface's member; GetRefTypeInfo of an imported type with its library registered, unregistered and deleted; DispGetParam. What it showed: a pure dispinterface's member is DISP_E_MEMBERNOTFOUND and the object is asked nothing (Wine calls its IDispatch); fewer arguments than the parameters that are not optional, or more than all, is DISP_E_BADPARAMCOUNT before any named DISPID is looked at; CreateDispTypeInfo's coclass and interface have no ITypeComp (E_NOTIMPL); Bind's mismatch is TYPE_E_TYPEMISMATCH 0x80028CA0 and the hash may be 0; an import whose library is not registered is TYPE_E_CANTLOADLIBRARY even with its file there; DispGetParam takes a named argument before a positional one. 32- and 64-bit the same but for cbSizeVft | `crates/otw-win32-core/src/win32/nt6/testdata/oleaut624-windows.txt` (64-bit), pinned by `nt6::typecomp::tests` (`a_script_host_binds_names_and_invokes_with_named_arguments`, `create_disp_type_info_answers_dispatch_calls_as_windows_does`, `disp_get_param_finds_named_then_positional_arguments_and_converts_them`, `a_registered_library_importing_another_finds_its_types_there`, `an_event_sink_is_advised_on_the_controls_connection_point_and_fired_with_invoke`) and `nt6::typeinfo::tests::invoke_of_a_pure_dispinterface_finds_no_member_and_asks_the_object_nothing` |

Runs 50512535032 (did not build: `bind` is winsock's), 50512631796 and
50512760828 (2026-12-19, Windows Server 2025 10.0.26100, image
windows-2025-vs2026 20261213.340.1, a trimmed copy of this workflow on
branch `ci-624` building `oleaut624.c` for x64 and x86): #624. The second
run's DispGetParam lines are wrong (its result VARIANT had a bad type, so
every conversion failed with DISP_E_BADVARTYPE); the third's output is kept.
