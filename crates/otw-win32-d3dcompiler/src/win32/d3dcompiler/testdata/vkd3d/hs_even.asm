hs_5_0
hs_decls
dcl_input_control_point_count 4
dcl_output_control_point_count 4
dcl_tessellator_domain domain_quad
dcl_tessellator_partitioning partitioning_fractional_even
dcl_tessellator_output_primitive output_point
hs_control_point_phase
dcl_output o0.xy
dcl_input v[4][0].xy
dcl_input vOutputControlPointID
mov o0.xy, v[vOutputControlPointID + 0][0].xyxx
ret
hs_fork_phase
dcl_temps 1
dcl_output_siv o0.x, finalQuadUeq0EdgeTessFactor
dcl_output_siv o1.x, finalQuadVeq0EdgeTessFactor
dcl_output_siv o2.x, finalQuadUeq1EdgeTessFactor
dcl_output_siv o3.x, finalQuadVeq1EdgeTessFactor
dcl_output_siv o4.x, finalQuadUInsideTessFactor
dcl_output_siv o5.x, finalQuadVInsideTessFactor
dcl_output o6.xyzw
dcl_input vicp[4][1].xyzw
add r0.xyzw, vicp[0][1].xyzw, vicp[1][1].xyzw
add r0.xyzw, r0.xyzw, vicp[2][1].xyzw
add r0.xyzw, r0.xyzw, vicp[3][1].xyzw
mul o6.xyzw, r0.xyzw, l(2.50000000e-01, 2.50000000e-01, 2.50000000e-01, 2.50000000e-01)
mov o0.x, l(3.50000000e+00)
mov o1.x, l(3.50000000e+00)
mov o2.x, l(3.50000000e+00)
mov o3.x, l(3.50000000e+00)
mov o4.x, l(3.50000000e+00)
mov o5.x, l(3.50000000e+00)
ret
