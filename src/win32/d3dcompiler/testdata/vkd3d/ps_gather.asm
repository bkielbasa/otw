ps_5_0
dcl_constantBuffer cb0[1], immediateIndexed
dcl_sampler s0
dcl_sampler s1, comparisonMode
dcl_resource_texture2d (float,float,float,float) t0
dcl_resource_texture2d (float,float,float,float) t1
dcl_output o0.xyzw
dcl_output o1.xyzw
dcl_output o2.xyzw
dcl_output o3.xyzw
dcl_output o4.xyzw
dcl_output o5.xyzw
dcl_input_ps linear v0.xyzw
gather4 o0.xyzw, v0.xyxx, t0.xyzw, s0.x
gather4(1,-1,0) o1.xyzw, v0.xyxx, t1.xyzw, s0.y
gather4_po o2.xyzw, v0.xyxx, cb0[0].xyxx, t0.xyzw, s0.w
gather4_c o3.xyzw, v0.xyxx, t0.xyzw, s1.x, cb0[0].z
gather4_po_c o4.xyzw, v0.xyxx, cb0[0].xyxx, t0.xyzw, s1.x, cb0[0].z
gather4_c(-2,3,0) o5.xyzw, v0.xyxx, t0.xyzw, s1.x, cb0[0].z
ret
