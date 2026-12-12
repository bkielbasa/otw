ps_4_0
dcl_temps 1
dcl_sampler s0
dcl_resource_texture2d (float,float,float,float) t0
dcl_output o0.xyzw
dcl_input_ps linear v1.xyzw
dcl_input_ps linear v2.xy
sample r0.xyzw, v2.xyxx, t0.xyzw, s0
mul o0.xyzw, v1.xyzw, r0.xyzw
ret
