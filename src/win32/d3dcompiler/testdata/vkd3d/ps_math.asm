ps_4_0
dcl_output o0.xyzw
dcl_input_ps linear v1.xyzw
dcl_temps 2
sincos r0.x, null, v1.x
sincos null, r1.x, v1.y
add r0.x, r0.x, r1.x
mov r0.x, r0.x
exp r1.x, v1.z
log r1.y, v1.w
add r1.x, r1.x, r1.y
frc r1.y, v1.x
add r1.x, r1.x, r1.y
mov r0.y, r1.x
round_ne r1.x, v1.y
round_ni r1.y, v1.z
add r1.x, r1.x, r1.y
round_pi r1.y, v1.w
add r1.x, r1.x, r1.y
round_z r1.y, -v1.x
add r1.x, r1.x, r1.y
mov r0.z, r1.x
rsq r1.x, v1.w
sqrt r1.y, v1.z
add r1.x, r1.x, r1.y
mul r1.y, v1.x, l(3.00000000e+00)
mov_sat r1.y, r1.y
add r1.x, r1.x, r1.y
lt r1.y, v1.y, v1.x
movc r1.y, r1.y, l(5), l(7)
itof r1.y, r1.y
add r1.x, r1.x, r1.y
max r1.y, v1.x, v1.y
add r1.x, r1.x, r1.y
min r1.y, v1.z, v1.w
add r1.x, r1.x, r1.y
add r1.x, r1.x, |v1.x|
dp3 r1.y, v1.xyzx, v1.yzwy
add r1.x, r1.x, r1.y
div r1.y, v1.x, v1.w
add r1.x, r1.x, r1.y
mov r0.w, r1.x
mov o0.xyzw, r0.xyzw
ret
