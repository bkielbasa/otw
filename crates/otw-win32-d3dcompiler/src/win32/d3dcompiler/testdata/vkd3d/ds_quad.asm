ds_5_0
dcl_input_control_point_count 4
dcl_tessellator_domain domain_quad
dcl_output_siv o0.xyzw, position
dcl_output o1.xyzw
dcl_input vpc6.xyzw
dcl_input vDomainLocation.xy
dcl_input vicp[4][0].xy
dcl_temps 2
add r0.xy, vicp[1][0].xyxx, -vicp[0][0].xyxx
mul r0.xy, vDomainLocation.x, r0.xyxx
add r0.xy, vicp[0][0].xyxx, r0.xyxx
add r0.zw, vicp[3][0].xxxy, -vicp[2][0].xxxy
mul r0.zw, vDomainLocation.x, r0.xxzw
add r0.zw, vicp[2][0].xxxy, r0.xxzw
add r0.zw, r0.xxzw, -r0.xxxy
mul r0.zw, vDomainLocation.y, r0.xxzw
add r0.xy, r0.xyxx, r0.zwzz
mul r0.z, vDomainLocation.x, l(4.00000006e-01)
add r0.w, -vDomainLocation.x, l(1.00000000e+00)
mul r0.z, r0.z, r0.w
add r0.w, -vDomainLocation.y, l(1.00000000e+00)
mul r0.z, r0.z, r0.w
add r0.z, r0.y, r0.z
mov r1.x, r0.x
mov r1.y, r0.z
mov r1.z, l(5.00000000e-01)
mov r1.w, l(1.00000000e+00)
mov o0.xyzw, r1.xyzw
mov o1.xyzw, vpc6.xyzw
ret
