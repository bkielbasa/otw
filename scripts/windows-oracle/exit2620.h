/* What exit2620.c gives its DLLs (exit2620dll.c) to try as the process
 * ends: things a thread that is gone by then held. */
struct Share {
    HANDLE thread, mutex, never, heap, timer;
    HWND window;
    CRITICAL_SECTION section;
    SRWLOCK lock;
    CONDITION_VARIABLE condition;
    LONG word;
    volatile LONG counter;
    /* Of the second round: a pool's item, timer and wait, a queue's timer
     * and a multimedia timer whose callbacks are under way for good, a
     * window of the thread that is gone, a one-time initialisation it had
     * begun. */
    PTP_WORK item;
    PTP_TIMER pool_timer;
    HANDLE wait, busy_timer, queue;
    UINT media_timer;
    HWND others_window;
    INIT_ONCE once;
};
