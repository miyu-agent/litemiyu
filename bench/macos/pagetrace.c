// 探针（只在量的时候用 DYLD_INSERT_LIBRARIES 插进被测程序）：进 main 以前把主程序的 __TEXT 段整个设成不可访问，之后每
// 碰到一页就记下「第几页、是谁碰的（pc）、碰的地址、什么时刻」，放开这一页接着跑。收到 SIGUSR1 时、进程正常退出时把记下的
// 写进 LM_PAGES_OUT（以 `/` 结尾的是目录：写成里面的 `<进程号>.bin`，程序自己起的子进程各写各的）。
// 2026-11-27 帮手四十八加 LM_PAGES_REARM_MS（见 rearm_loop）和更大的记录（最多 MAX_HITS 次）。
// 2026-12-01 帮手一百三十一加：每一次的时刻（CLOCK_REALTIME 的纳秒，读的一方照驱动记下的段落标记分段）、按目录写、退出时也写、
// 去重（同一个地址执行时只记第一次，读只读数据的同一页只记第一次：设了 LM_PAGES_REARM_MS 跑几百轮时记录不会满）。
// 写出来的：头 3 个 u64（代码段的虚拟地址、页大小、记了几次），之后每次 4 个 u64（页、pc、地址、时刻）。
// 被测程序自己装 SIGBUS/SIGSEGV 处理函数的那一下被拦掉（不然 Rust 的运行时会把这里的顶掉）。
#include <crt_externs.h>
#include <fcntl.h>
#include <mach-o/loader.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/ucontext.h>
#include <unistd.h>
#include <pthread.h>
#include <time.h>
static char out_path[1024];
static uintptr_t text_at; static uint64_t text_vm, text_len; static size_t page;
struct hit { uint64_t page, pc, addr, ns; };
#define MAX_HITS (1 << 19)
static struct hit hits[MAX_HITS]; static volatile int count;
// 去重用的两张位图：执行过的地址（4 字节一位，代码段最多 64 MB），读过的页。
#define MAX_TEXT (64u << 20)
static volatile uint32_t ran[MAX_TEXT / 4 / 32];
static volatile uint32_t read_pages[MAX_TEXT / 4096 / 32];
static int first_time(volatile uint32_t *bits, uint64_t index) {
    uint32_t bit = 1u << (index % 32);
    return (__sync_fetch_and_or(&bits[index / 32], bit) & bit) == 0;
}
static void fault(int sig, siginfo_t *info, void *raw) {
    uintptr_t addr = (uintptr_t)info->si_addr;
    if (addr < text_at || addr >= text_at + text_len) { signal(sig, SIG_DFL); return; }
    ucontext_t *uc = (ucontext_t *)raw;
    uintptr_t pc = (uintptr_t)uc->uc_mcontext->__ss.__pc;
    uintptr_t base = addr & ~(page - 1);
    mprotect((void *)base, page, PROT_READ | PROT_EXEC);
    uint64_t off = addr - text_at;
    int executing = (pc & ~(page - 1)) == base;
    if (off < MAX_TEXT && !(executing ? first_time(ran, off / 4) : first_time(read_pages, off / 4096))) return;
    struct timespec now; clock_gettime(CLOCK_REALTIME, &now);
    int i = __sync_fetch_and_add(&count, 1);
    if (i < MAX_HITS) {
        hits[i].page = (base - text_at) / page; hits[i].pc = pc - text_at + text_vm; hits[i].addr = addr - text_at + text_vm;
        hits[i].ns = (uint64_t)now.tv_sec * 1000000000ull + (uint64_t)now.tv_nsec;
    }
}
static void dump(int sig) {
    (void)sig;
    char path[1100];
    size_t n_path = strlen(out_path);
    if (n_path && out_path[n_path - 1] == '/') snprintf(path, sizeof path, "%s%d.bin", out_path, (int)getpid());
    else strlcpy(path, out_path, sizeof path);
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    int n = count < MAX_HITS ? count : MAX_HITS;
    uint64_t head[3] = {text_vm, page, (uint64_t)n};
    write(fd, head, sizeof head); write(fd, hits, sizeof(struct hit) * (size_t)n); close(fd);
}
static void at_exit(void) { dump(0); }
// LM_PAGES_REARM_MS=N：另起一条线程每 N 毫秒把代码段整个重新设成不可访问，同一页以后被别的函数碰到时再记一次（只记第一个
// 碰的，一页里先后跑过的几个函数要好几轮才补得齐；这样一轮就能记下大半）。记下的照 (页, 函数) 去重是读的一方的事。
// 重新设防只去掉执行（留着读，2026-12-01 帮手一百三十一改）：设成不可访问的话，系统调用从代码段里读常量（比如起子进程时交的
// 路径、写终端的一截静态的字）碰上了不报信号、直接回 EFAULT，程序那一步就失败了（Mac Studio 上量到：外部编辑器起不来）。
// 读只读数据的那几类只在头一次设防（进 main 以前）时记得到。
static int rearm_ms;
static void *rearm_loop(void *arg) {
    (void)arg;
    struct timespec ts = {0, 0};
    for (;;) {
        ts.tv_nsec = (long)rearm_ms * 1000000L;
        nanosleep(&ts, 0);
        if (count >= MAX_HITS) return 0;
        mprotect((void *)text_at, text_len, PROT_READ);
    }
}
static int my_sigaction(int sig, const struct sigaction *act, struct sigaction *old) {
    if ((sig == SIGBUS || sig == SIGSEGV) && act && text_at) { if (old) memset(old, 0, sizeof *old); return 0; }
    return sigaction(sig, act, old);
}
__attribute__((used, section("__DATA,__interpose"))) static struct { void *new_fn, *old_fn; } interpose = {(void *)my_sigaction, (void *)sigaction};
__attribute__((constructor)) static void setup(void) {
    const char *path = getenv("LM_PAGES_OUT");
    if (!path) return;
    strlcpy(out_path, path, sizeof out_path);
    page = (size_t)getpagesize();
    const struct mach_header_64 *mh = (const struct mach_header_64 *)_NSGetMachExecuteHeader();
    const struct load_command *lc = (const struct load_command *)(mh + 1);
    for (uint32_t i = 0; i < mh->ncmds; i++, lc = (const struct load_command *)((const char *)lc + lc->cmdsize)) {
        if (lc->cmd != LC_SEGMENT_64) continue;
        const struct segment_command_64 *seg = (const struct segment_command_64 *)lc;
        if (strcmp(seg->segname, "__TEXT") == 0) { text_vm = seg->vmaddr; text_len = seg->vmsize; }
    }
    struct sigaction sa; memset(&sa, 0, sizeof sa); sa.sa_sigaction = fault; sa.sa_flags = SA_SIGINFO | SA_NODEFER; sigfillset(&sa.sa_mask);
    sigaction(SIGBUS, &sa, 0); sigaction(SIGSEGV, &sa, 0);
    signal(SIGUSR1, dump);
    atexit(at_exit);
    text_at = (uintptr_t)mh;
    mprotect((void *)text_at, text_len, PROT_NONE);
    const char *rearm = getenv("LM_PAGES_REARM_MS");
    if (rearm && atoi(rearm) > 0) { rearm_ms = atoi(rearm); pthread_t t; pthread_create(&t, 0, rearm_loop, 0); pthread_detach(t); }
}
