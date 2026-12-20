#ifndef GEN_ICOUNT_H
#define GEN_ICOUNT_H

#include "qemu/timer.h"

/* Helpers for instruction counting code generation.  */

static inline void gen_io_start(TCGContext *tcg_ctx)
{
    TCGv_i32 tmp = tcg_const_i32(tcg_ctx, 1);
    tcg_gen_st_i32(tcg_ctx, tmp, tcg_ctx->cpu_env,
                   offsetof(ArchCPU, parent_obj.can_do_io) -
                   offsetof(ArchCPU, env));
    tcg_temp_free_i32(tcg_ctx, tmp);
}

/*
 * cpu->can_do_io is cleared automatically at the beginning of
 * each translation block.  The cost is minimal and only paid
 * for -icount, plus it would be very easy to forget doing it
 * in the translator.  Therefore, backends only need to call
 * gen_io_start.
 */
static inline void gen_io_end(TCGContext *tcg_ctx)
{
    TCGv_i32 tmp = tcg_const_i32(tcg_ctx, 0);
    tcg_gen_st_i32(tcg_ctx, tmp, tcg_ctx->cpu_env,
                   offsetof(ArchCPU, parent_obj.can_do_io) -
                   offsetof(ArchCPU, env));
    tcg_temp_free_i32(tcg_ctx, tmp);
}

/*
 * OTW (#163): on x86 and AArch64 (no delay slots) the check for an exit
 * request at the start of every block is inline, as in QEMU: a load of
 * icount_decr and a branch to the exit at the end of the block, taken only
 * when it is negative (cpu_exit: uc_emu_stop from a hook or another thread,
 * the timeout). Unicorn called helper_check_exit_request here instead, a
 * sixth of the time of guest-bound work: the call, and the spills of the
 * host registers TCG keeps guest state in. What the helper did besides
 * exiting (setting the PC to the block's start unless a hook set it,
 * clearing tcg_exit_req) cpu_tb_exec does for TB_EXIT_REQUESTED.
 */
#if defined(TARGET_I386) || defined(TARGET_AARCH64)
#define UC_INLINE_EXIT_REQUEST 1
#endif

static inline void gen_tb_start(TCGContext *tcg_ctx, TranslationBlock *tb)
{
#ifdef UC_INLINE_EXIT_REQUEST
    TCGv_i32 count = tcg_temp_new_i32(tcg_ctx);
    TCGv_i32 insns = tcg_temp_new_i32(tcg_ctx);

    tcg_ctx->exitreq_label = gen_new_label(tcg_ctx);
    tcg_gen_ld_i32(tcg_ctx, count, tcg_ctx->cpu_env,
                   offsetof(ArchCPU, neg.icount_decr.u32) -
                   offsetof(ArchCPU, env));
    /*
     * OTW (#1107): the block's instructions come off a budget, much as
     * with QEMU's -icount: a block that takes it below zero leaves by the
     * same branch as an exit request, before any of it ran
     * (cpu_loop_exec_tb ends the embedder's time slice there). The budget
     * is a word of its own (CPUNegativeOffsetState's otw_budget), stored
     * whole and before the branch (a temporary does not live across one);
     * cpu_tb_exec puts the instructions back for a block that left here.
     * The number of instructions is known only at the block's end: a
     * placeholder, set by gen_tb_end. Only on an engine whose embedder
     * has asked for time slices (otw_slice_set): the others' blocks are
     * as they were.
     */
    tcg_ctx->icount_start_insn = NULL;
    if (tcg_ctx->uc->otw_budget) {
        TCGv_i32 budget = tcg_temp_new_i32(tcg_ctx);

        tcg_gen_ld_i32(tcg_ctx, budget, tcg_ctx->cpu_env,
                       offsetof(ArchCPU, neg.otw_budget) -
                       offsetof(ArchCPU, env));
        tcg_gen_movi_i32(tcg_ctx, insns, 0xdeadbeef);
        tcg_ctx->icount_start_insn = tcg_last_op(tcg_ctx);
        tcg_gen_sub_i32(tcg_ctx, budget, budget, insns);
        tcg_gen_st_i32(tcg_ctx, budget, tcg_ctx->cpu_env,
                       offsetof(ArchCPU, neg.otw_budget) -
                       offsetof(ArchCPU, env));
        /* Negative if either is. */
        tcg_gen_or_i32(tcg_ctx, count, count, budget);
        tcg_temp_free_i32(tcg_ctx, budget);
    }
    tcg_temp_free_i32(tcg_ctx, insns);
    tcg_gen_brcondi_i32(tcg_ctx, TCG_COND_LT, count, 0,
                        tcg_ctx->exitreq_label);
    tcg_temp_free_i32(tcg_ctx, count);
#else
    TCGv_ptr puc = tcg_const_ptr(tcg_ctx, tcg_ctx->uc);
    TCGv_i32 tmp = tcg_const_i32(tcg_ctx, 0);
    // Unicorn:
    //    We CANT'T use brcondi_i32 here or we will fail liveness analysis
    //    because it marks the end of BB
    if (tcg_ctx->delay_slot_flag != NULL) {
        tcg_gen_mov_i32(tcg_ctx, tmp, tcg_ctx->delay_slot_flag);
    }
    gen_helper_check_exit_request(tcg_ctx, puc, tmp);
    tcg_temp_free_i32(tcg_ctx, tmp);
    tcg_temp_free_ptr(tcg_ctx, puc);
#endif
}

static inline void gen_tb_end(TCGContext *tcg_ctx, TranslationBlock *tb, int num_insns)
{
    if (tcg_ctx->delay_slot_flag != NULL){
        tcg_temp_free_i32(tcg_ctx, tcg_ctx->delay_slot_flag);
    }
    tcg_ctx->delay_slot_flag = NULL;
#ifdef UC_INLINE_EXIT_REQUEST
    /* OTW (#1107): the instruction count gen_tb_start left open. */
    if (tcg_ctx->icount_start_insn) {
        tcg_set_insn_param(tcg_ctx->icount_start_insn, 1, num_insns);
    }
#else
    if (tb_cflags(tb) & CF_USE_ICOUNT) {
        /* Update the num_insn immediate parameter now that we know
         * the actual insn count.  */
        tcg_set_insn_param(tcg_ctx->icount_start_insn, 1, num_insns);
    }
#endif

#ifdef UC_INLINE_EXIT_REQUEST
    gen_set_label(tcg_ctx, tcg_ctx->exitreq_label);
#endif
    tcg_gen_exit_tb(tcg_ctx, tb, TB_EXIT_REQUESTED);
}

#endif
