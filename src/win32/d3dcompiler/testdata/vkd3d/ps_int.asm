ps_5_0
dcl_output o0.xyzw
dcl_input_ps constant v1.xyzw
dcl_input_ps constant v2.xy
dcl_temps 3
countbits r0.x, v1.x
firstbit_hi r0.y, v1.y
xor r0.z, r0.y, l(31)
ieq r0.y, r0.y, l(-1)
movc r0.y, r0.y, l(0xffffffff), r0.z
iadd r0.x, r0.x, r0.y
mov r0.x, r0.x
xor r1.x, v1.x, v1.y
ushr r1.x, r1.x, l(2)
mov r0.y, r1.x
ishl r1.x, v1.z, l(3)
firstbit_lo r1.y, v1.z
iadd r1.x, r1.x, r1.y
mov r0.z, r1.x
imul null, r1.x, v2.x, v2.y
ishr r1.y, v2.x, l(1)
iadd r1.x, r1.x, r1.y
udiv r2.x, null, v1.w, l(3)
iadd r1.x, r1.x, r2.x
udiv null, r2.x, v1.w, l(3)
iadd r1.x, r1.x, r2.x
mov r0.w, r1.x
mov o0.xyzw, r0.xyzw
ret
