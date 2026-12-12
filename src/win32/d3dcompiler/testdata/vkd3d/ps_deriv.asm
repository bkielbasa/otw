ps_4_0
dcl_output o0.xyzw
dcl_input_ps linear v1.xy
dcl_temps 2
mul r0.x, v1.x, v1.x
dsx r0.y, v1.x
dsy r0.zw, v1.xxyx
dsx r0.x, r0.x
mov r1.x, r0.y
mov r1.y, r0.z
mov r1.z, r0.x
mov r1.w, r0.w
mov o0.xyzw, r1.xyzw
ret
