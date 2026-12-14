ps_4_0
dcl_constantBuffer cb0[1], immediateIndexed
dcl_sampler s0
dcl_resource_texture2d (float,float,float,float) t0
dcl_output o0.xyzw
dcl_input_ps linear v1.xy
dcl_temps 1
sample r0.xyzw, v1.xyxx, t0.xyzw, s0
mul r0.xyz, r0.xyzx, cb0[0].x
mov r0.xyz, r0.xyzx
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
ret
