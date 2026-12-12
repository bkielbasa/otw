vs_4_0
dcl_constantBuffer cb0[8], immediateIndexed
dcl_output_siv o0.xyzw, position
dcl_output o1.xyzw
dcl_output o2.xyzw
dcl_output o3.xyzw
dcl_input_sgv v0.x, vertex_id
dcl_input v1.x
dcl_temps 2
dcl_indexableTemp x0[4], 4
dcl_indexableTemp x1[6], 4
mov x0[0].x, l(-1.00000000e+00)
mov x0[0].y, l(-1.00000000e+00)
mov x0[1].x, l(1.00000000e+00)
mov x0[1].y, l(-1.00000000e+00)
mov x0[2].x, l(-1.00000000e+00)
mov x0[2].y, l(1.00000000e+00)
mov x0[3].x, l(1.00000000e+00)
mov x0[3].y, l(1.00000000e+00)
and r0.x, v0.x, l(3)
mov r0.xy, x0[r0.x + 0].xyxx
mov r0.xy, r0.xyxx
mov r0.z, l(0)
mov r0.w, l(1.00000000e+00)
mov o0.xyzw, r0.xyzw
iadd r0.x, v0.x, v1.x
and r0.x, r0.x, l(7)
mov r0.y, l(0)
loop
    mov r0.z, r0.y
    ige r0.z, r0.z, l(6)
    if_nz r0.z
        break
    endif
    mov r0.z, r0.y
    imul null, r1.x, r0.z, v1.x
    mov r0.z, r0.y
    itof r0.w, r1.x
    mov x1[r0.z + 0].x, r0.w
    mov r0.z, r0.y
    iadd r0.z, r0.z, l(1)
    mov r0.y, r0.z
endloop
udiv null, r1.x, v0.x, l(6)
mov r0.y, x1[r1.x + 0].x
iadd r0.z, v0.x, l(1)
udiv null, r1.x, r0.z, l(6)
mov r0.z, x1[r1.x + 0].x
mov r1.x, r0.y
mov r1.y, r0.z
mov r1.z, l(0)
mov r1.w, l(0)
mov o2.xyzw, r1.xyzw
switch v1.x
    case l(0)
    mov r1.xyzw, l(1.00000000e+00, 1.00000000e+00, 1.00000000e+00, 1.00000000e+00)
    break
    case l(1)
    mov r1.xyzw, l(2.00000000e+00, 2.00000000e+00, 2.00000000e+00, 2.00000000e+00)
    break
    default
    mov r1.xyzw, l(3.00000000e+00, 3.00000000e+00, 3.00000000e+00, 3.00000000e+00)
    break
endswitch
mov o3.xyzw, r1.xyzw
mov o1.xyzw, cb0[r0.x + 0].xyzw
ret
