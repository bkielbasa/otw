cs_5_0
dcl_thread_group 1, 1, 1
dcl_temps 1
dcl_sampler s0
dcl_sampler s1, comparisonMode
dcl_resource_texture2d (float,float,float,float) t0
dcl_uav_structured u0, 16
gather4 r0.xyzw, l(5.00000000e-01, 5.00000000e-01, 0.00000000e+00, 0.00000000e+00), t0.xyzw, s0.x
mul r0.xyzw, r0.xyzw, l(2.55000000e+02, 2.55000000e+02, 2.55000000e+02, 2.55000000e+02)
round_ne r0.xyzw, r0.xyzw
ftou r0.xyzw, r0.xyzw
store_structured u0.x, l(0), l(0), r0.x
store_structured u0.x, l(0), l(4), r0.y
store_structured u0.x, l(0), l(8), r0.z
store_structured u0.x, l(0), l(12), r0.w
gather4(1,0,0) r0.xyzw, l(5.00000000e-01, 5.00000000e-01, 0.00000000e+00, 0.00000000e+00), t0.xyzw, s0.y
mul r0.xyzw, r0.xyzw, l(2.55000000e+02, 2.55000000e+02, 2.55000000e+02, 2.55000000e+02)
round_ne r0.xyzw, r0.xyzw
ftou r0.xyzw, r0.xyzw
store_structured u0.x, l(1), l(0), r0.x
store_structured u0.x, l(1), l(4), r0.y
store_structured u0.x, l(1), l(8), r0.z
store_structured u0.x, l(1), l(12), r0.w
gather4_c r0.xyzw, l(5.00000000e-01, 5.00000000e-01, 0.00000000e+00, 0.00000000e+00), t0.xyzw, s1.x, l(1.56862751e-01)
ftou r0.xyzw, r0.xyzw
store_structured u0.x, l(2), l(0), r0.x
store_structured u0.x, l(2), l(4), r0.y
store_structured u0.x, l(2), l(8), r0.z
store_structured u0.x, l(2), l(12), r0.w
gather4 r0.xyzw, l(5.00000000e-01, 5.00000000e-01, 0.00000000e+00, 0.00000000e+00), t0.xyzw, s0.w
mul r0.xyzw, r0.xyzw, l(2.55000000e+02, 2.55000000e+02, 2.55000000e+02, 2.55000000e+02)
round_ne r0.xyzw, r0.xyzw
ftou r0.xyzw, r0.xyzw
store_structured u0.x, l(3), l(0), r0.x
store_structured u0.x, l(3), l(4), r0.y
store_structured u0.x, l(3), l(8), r0.z
store_structured u0.x, l(3), l(12), r0.w
ret
