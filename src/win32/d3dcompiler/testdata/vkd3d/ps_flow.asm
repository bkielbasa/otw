ps_4_0
dcl_constantBuffer cb0[1], immediateIndexed
dcl_output o0.xyzw
dcl_input_ps linear v1.xy
dcl_temps 2
lt r0.x, v1.x, cb0[0].y
discard_nz r0.x
mov r0.x, l(0)
mov r0.y, l(0)
loop
    mov r0.z, r0.y
    ige r0.z, r0.z, cb0[0].x
    if_nz r0.z
        break
    endif
    mov r0.z, r0.x
    add r0.z, r0.z, v1.y
    mov r0.x, r0.z
    lt r0.z, l(1.00000000e+01), r0.z
    if_nz r0.z
        break
    endif
    mov r0.z, r0.y
    iadd r0.z, r0.z, l(1)
    mov r0.y, r0.z
endloop
mov r0.x, r0.x
mov r0.x, r0.x
mov r0.y, l(0)
mov r0.z, l(0)
mov r0.w, l(1.00000000e+00)
lt r1.x, l(5.00000000e-01), v1.y
if_nz r1.x
    mov r0.y, l(1.00000000e+00)
else
    mov r0.y, l(2.50000000e-01)
endif
mov o0.xyzw, r0.xyzw
ret
