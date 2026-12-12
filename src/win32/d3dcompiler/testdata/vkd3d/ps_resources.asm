ps_4_1
dcl_sampler s0
dcl_sampler s1, comparisonMode
dcl_resource_texture2d (float,float,float,float) t0
dcl_output o0.xyzw
dcl_input_ps_siv linear v0.xyzw, position
dcl_input_ps linear v1.xy
dcl_temps 4
resinfo_uint r0.xyzw, l(0), t0.xyzw
sample_l r1.xyzw, v1.xyxx, t0.xyzw, s0, l(2.00000000e+00)
ftoi r2.xy, v0.xyxx
mov r2.xy, r2.xyxx
mov r2.z, l(0)
mov r2.xyz, r2.xyzx
ld r2.xyzw, r2.xyxz, t0.xyzw
sample_c_lz r3.xyzw, v1.xyxx, t0.xyzw, s1, l(5.00000000e-01)
add r1.xyzw, r1.xyzw, r2.xyzw
add r1.xyzw, r1.xyzw, r3.x
utof r0.xy, r0.xyxx
mov r0.xy, r0.xyxx
mov r0.z, l(0)
mov r0.w, l(0)
mov r0.xyzw, r0.xyzw
add o0.xyzw, r1.xyzw, r0.xyzw
ret
