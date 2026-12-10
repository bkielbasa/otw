/*
 * OTW: the host atomics behind the guest's locked xchg and the
 * compare-and-swap loops of atomic_template.h, one of each per size.
 * GCC and Clang use their __atomic builtins; MSVC has none of those
 * (__ATOMIC_SEQ_CST is undeclared there), so it uses its Interlocked
 * intrinsics, which are full barriers like __ATOMIC_SEQ_CST.
 *
 * Every value goes through uint64_t so one name per size serves both the
 * signed and the unsigned element types. otw_casN returns the value it
 * found: the swap happened when that equals `old`.
 */
#ifndef OTW_ATOMIC_H
#define OTW_ATOMIC_H

#include <stdint.h>

#ifdef _MSC_VER
#include <intrin.h>

static inline uint64_t otw_load1(void *p) { return *(volatile uint8_t *)p; }
static inline uint64_t otw_load2(void *p) { return *(volatile uint16_t *)p; }
static inline uint64_t otw_load4(void *p) { return *(volatile uint32_t *)p; }
static inline uint64_t otw_load8(void *p) { return (uint64_t)*(volatile int64_t *)p; }

static inline uint64_t otw_xchg1(void *p, uint64_t v)
{ return (uint8_t)_InterlockedExchange8((volatile char *)p, (char)v); }
static inline uint64_t otw_xchg2(void *p, uint64_t v)
{ return (uint16_t)_InterlockedExchange16((volatile short *)p, (short)v); }
static inline uint64_t otw_xchg4(void *p, uint64_t v)
{ return (uint32_t)_InterlockedExchange((volatile long *)p, (long)v); }
static inline uint64_t otw_xchg8(void *p, uint64_t v)
{ return (uint64_t)_InterlockedExchange64((volatile __int64 *)p, (__int64)v); }

static inline uint64_t otw_cas1(void *p, uint64_t old, uint64_t new_)
{ return (uint8_t)_InterlockedCompareExchange8((volatile char *)p, (char)new_, (char)old); }
static inline uint64_t otw_cas2(void *p, uint64_t old, uint64_t new_)
{ return (uint16_t)_InterlockedCompareExchange16((volatile short *)p, (short)new_, (short)old); }
static inline uint64_t otw_cas4(void *p, uint64_t old, uint64_t new_)
{ return (uint32_t)_InterlockedCompareExchange((volatile long *)p, (long)new_, (long)old); }
static inline uint64_t otw_cas8(void *p, uint64_t old, uint64_t new_)
{ return (uint64_t)_InterlockedCompareExchange64((volatile __int64 *)p, (__int64)new_, (__int64)old); }

#else

#define OTW_ATOMIC_SIZE(N, T)                                               \
static inline uint64_t otw_load##N(void *p)                                 \
{ return __atomic_load_n((T *)p, __ATOMIC_RELAXED); }                       \
static inline uint64_t otw_xchg##N(void *p, uint64_t v)                     \
{ return __atomic_exchange_n((T *)p, (T)v, __ATOMIC_SEQ_CST); }             \
static inline uint64_t otw_cas##N(void *p, uint64_t old, uint64_t new_)     \
{                                                                           \
    T seen = (T)old;                                                        \
    __atomic_compare_exchange_n((T *)p, &seen, (T)new_, 0,                  \
                                __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);        \
    return seen;                                                            \
}
OTW_ATOMIC_SIZE(1, uint8_t)
OTW_ATOMIC_SIZE(2, uint16_t)
OTW_ATOMIC_SIZE(4, uint32_t)
OTW_ATOMIC_SIZE(8, uint64_t)
#undef OTW_ATOMIC_SIZE

#endif

/* The operation and result of each read-modify-write helper, for the
   compare-and-swap loops atomic_template.h builds them from on MSVC. */
#define OTW_OP_fetch_add(a, b) ((a) + (b))
#define OTW_OP_fetch_and(a, b) ((a) & (b))
#define OTW_OP_fetch_or(a, b)  ((a) | (b))
#define OTW_OP_fetch_xor(a, b) ((a) ^ (b))
#define OTW_OP_add_fetch(a, b) ((a) + (b))
#define OTW_OP_and_fetch(a, b) ((a) & (b))
#define OTW_OP_or_fetch(a, b)  ((a) | (b))
#define OTW_OP_xor_fetch(a, b) ((a) ^ (b))
#define OTW_RET_fetch_add(old, new) (old)
#define OTW_RET_fetch_and(old, new) (old)
#define OTW_RET_fetch_or(old, new)  (old)
#define OTW_RET_fetch_xor(old, new) (old)
#define OTW_RET_add_fetch(old, new) (new)
#define OTW_RET_and_fetch(old, new) (new)
#define OTW_RET_or_fetch(old, new)  (new)
#define OTW_RET_xor_fetch(old, new) (new)

#endif /* OTW_ATOMIC_H */
