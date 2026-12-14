gs_4_0
dcl_inputprimitive pointlist
dcl_outputtopology trianglestrip
dcl_maxout 4
dcl_input v[1][0].xy
dcl_input v[1][0].zw
dcl_output_siv o0.xyzw, position
dcl_output o1.xy
dcl_temps 1
mul r0.xy, v[0][0].zwzz, l(-1.00000000e+00, 1.00000000e+00, 0.00000000e+00, 0.00000000e+00)
add r0.xy, v[0][0].xyxx, r0.xyxx
mov r0.xy, r0.xyxx
mov r0.z, l(5.00000000e-01)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xy, l(0, 0, 0, 0)
emit
add r0.xy, v[0][0].xyxx, v[0][0].zwzz
mov r0.xy, r0.xyxx
mov r0.z, l(5.00000000e-01)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xy, l(1.00000000e+00, 0, 0, 0)
emit
mul r0.xy, v[0][0].zwzz, l(-1.00000000e+00, -1.00000000e+00, 0.00000000e+00, 0.00000000e+00)
add r0.xy, v[0][0].xyxx, r0.xyxx
mov r0.xy, r0.xyxx
mov r0.z, l(5.00000000e-01)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xy, l(0, 1.00000000e+00, 0, 0)
emit
mul r0.xy, v[0][0].zwzz, l(1.00000000e+00, -1.00000000e+00, 0.00000000e+00, 0.00000000e+00)
add r0.xy, v[0][0].xyxx, r0.xyxx
mov r0.xy, r0.xyxx
mov r0.z, l(5.00000000e-01)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xy, l(1.00000000e+00, 1.00000000e+00, 0, 0)
emit
cut
ret
