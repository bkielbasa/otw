vs_4_0
dcl_constantBuffer cb0[5], immediateIndexed
dcl_output_siv o0.xyzw, position
dcl_output o1.xyzw
dcl_input v0.xyz
dcl_input v1.xyzw
dcl_temps 2
mul r0.x, v0.x, cb0[0].x
mul r0.y, v0.y, cb0[0].y
add r0.x, r0.x, r0.y
mul r0.y, v0.z, cb0[0].z
add r0.x, r0.x, r0.y
add r0.x, r0.x, cb0[0].w
mul r0.y, v0.x, cb0[1].x
mul r0.z, v0.y, cb0[1].y
add r0.y, r0.y, r0.z
mul r0.z, v0.z, cb0[1].z
add r0.y, r0.y, r0.z
add r0.y, r0.y, cb0[1].w
mul r0.z, v0.x, cb0[2].x
mul r0.w, v0.y, cb0[2].y
add r0.z, r0.z, r0.w
mul r0.w, v0.z, cb0[2].z
add r0.z, r0.z, r0.w
add r0.z, r0.z, cb0[2].w
mul r0.w, v0.x, cb0[3].x
mul r1.x, v0.y, cb0[3].y
add r0.w, r0.w, r1.x
mul r1.x, v0.z, cb0[3].z
add r0.w, r0.w, r1.x
add r0.w, r0.w, cb0[3].w
mov r1.x, r0.x
mov r1.y, r0.y
mov r1.z, r0.z
mov r1.w, r0.w
mov o0.xyzw, r1.xyzw
mul o1.xyzw, v1.xyzw, cb0[4].xyzw
ret
