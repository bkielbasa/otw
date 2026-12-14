cs_5_0
dcl_thread_group 8, 8, 1
dcl_constantBuffer cb0[1], immediateIndexed
dcl_uav_typed_texture2d (float,float,float,float) u0
dcl_uav_structured u1, 4
dcl_tgsm_structured g0, 4, 8
dcl_input vThreadID.xyz
dcl_input vThreadIDInGroup.xyz
dcl_input vThreadGroupID.xyz
dcl_input vThreadIDInGroupFlattened.x
dcl_temps 2
ieq r0.x, vThreadIDInGroup.y, l(0)
if_nz r0.x
    imul null, r0.x, vThreadIDInGroup.x, l(32)
    store_structured g0.x, vThreadIDInGroup.x, l(0), r0.x
endif
sync_g_t
ult r0.x, vThreadID.x, cb0[0].x
ult r0.y, vThreadID.y, cb0[0].y
and r0.x, r0.x, r0.y
if_nz r0.x
    ineg r0.x, vThreadIDInGroup.x
    iadd r0.x, r0.x, l(7)
    ld_structured r0.x, r0.x, l(0), g0.x
    utof r0.x, r0.x
    div r0.x, r0.x, l(2.55000000e+02)
    iadd r0.y, vThreadGroupID.x, vThreadGroupID.y
    and r0.y, r0.y, l(1)
    mov r1.x, r0.x
    utof r0.x, r0.y
    mov r1.y, r0.x
    mov r1.z, l(5.00000000e-01)
    mov r1.w, l(1.00000000e+00)
    mov r0.xyzw, r1.xyzw
    store_uav_typed u0.xyzw, vThreadID.xyxx, r0.xyzw
endif
atomic_iadd u1, l(0, 0, 0, 0), l(1)
ieq r0.x, vThreadIDInGroupFlattened.x, l(63)
if_nz r0.x
    imul null, r0.x, vThreadGroupID.y, l(64)
    iadd r0.x, vThreadGroupID.x, r0.x
    iadd r0.x, r0.x, l(1)
    atomic_umax u1, l(1, 0, 0, 0), r0.x
endif
ret
