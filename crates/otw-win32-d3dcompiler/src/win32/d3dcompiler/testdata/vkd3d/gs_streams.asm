gs_5_0
dcl_inputprimitive pointlist
dcl_outputtopology pointlist
dcl_maxout 4
dcl_stream m0
dcl_stream m1
dcl_input v[1][0].xy
dcl_input v[1][1].xyzw
dcl_input primID
dcl_output_siv o0.xyzw, position
dcl_output o1.xyzw
dcl_output o0.xyzw
dcl_temps 2
add r0.xy, v[0][0].xyxx, l(-2.00000003e-01, -2.00000003e-01, 0.00000000e+00, 0.00000000e+00)
mov r0.xy, r0.xyxx
mov r0.z, l(5.00000000e-01)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xyzw, v[0][1].xyzw
emit_stream m0
add r0.xy, v[0][0].xyxx, l(0.00000000e+00, 2.00000003e-01, 0.00000000e+00, 0.00000000e+00)
mov r0.xy, r0.xyxx
mov r0.z, l(5.00000000e-01)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xyzw, v[0][1].xyzw
emit_stream m0
add r0.xy, v[0][0].xyxx, l(2.00000003e-01, -2.00000003e-01, 0.00000000e+00, 0.00000000e+00)
mov r0.xy, r0.xyxx
mov r0.z, l(5.00000000e-01)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
mov o1.xyzw, v[0][1].xyzw
emit_stream m0
mov r0.xy, v[0][0].xyxx
utof r1.x, primID
mov r0.z, r1.x
mov r0.w, l(7.00000000e+00)
mov o0.xyzw, r0.xyzw
emit_stream m1
ret
