vs_4_0
dcl_constantBuffer cb0[1], immediateIndexed
dcl_output_siv o0.xyzw, position
dcl_output o1.xyzw
dcl_output o2.xy
dcl_input v0.xyz
dcl_input v1.xyzw
dcl_input v2.xy
dcl_temps 1
add r0.xy, v0.xyxx, cb0[0].xyxx
mov r0.xy, r0.xyxx
mov r0.z, v0.z
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xyzw, v1.xyzw
mov o2.xy, v2.xyxx
ret
