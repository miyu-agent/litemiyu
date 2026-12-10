/* 排函数第 3e 步（`tools/layout.py`，2026-12-06 帮手一百四十一）用的 qemu 用户态插件，逐字节记两样：
 *   1. 代码段里执行过的指令字节（每个翻译块第一次执行时，把块里每条指令的 [地址, 地址+长度) 记上）；
 *   2. 只读数据段里被读过的字节（每一次读内存，地址落在只读段里的，把 [地址, 地址+宽度) 记上）。
 * 参数：text=<起点十六进制>:<长度十六进制>,ro=<起点>:<长度>,out=<文件前缀>（实际写 <前缀>.<进程号>）
 * 每隔约 0.5 秒（以及程序退出时）把两张位图写到那个文件（先写 .tmp 再改名）。文件格式：
 *   "COV1" u64 text_lo u64 text_len u64 ro_lo u64 ro_len  然后 text 位图 (text_len+7)/8 字节、ro 位图 (ro_len+7)/8 字节（低位在前）。
 * 不读写程序的任何状态，只看指令和访存。`layout.py` 排函数时现编：
 *   cc -O2 -shared -fPIC $(pkg-config --cflags glib-2.0) -o covplug.so covplug.c
 */
#include <glib.h>
#include <qemu-plugin.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <pthread.h>
#include <signal.h>

QEMU_PLUGIN_EXPORT int qemu_plugin_version = QEMU_PLUGIN_VERSION;

static uint64_t tlo, tlen, rlo, rlen;
static uint8_t *tmap, *rmap; /* 一字节一格，写 1 不怕多线程 */
static char *outp;
static volatile int dumping;
static double last;

struct blk {
    int done;
    unsigned n;
    uint64_t *va;
    uint8_t *sz;
};

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static void dump(void) {
    if (__atomic_exchange_n(&dumping, 1, __ATOMIC_ACQ_REL))
        return;
    char tmp[4096];
    snprintf(tmp, sizeof tmp, "%s.tmp", outp);
    FILE *f = fopen(tmp, "wb");
    if (f) {
        fwrite("COV1", 1, 4, f);
        fwrite(&tlo, 8, 1, f); fwrite(&tlen, 8, 1, f); fwrite(&rlo, 8, 1, f); fwrite(&rlen, 8, 1, f);
        uint64_t lens[2] = {tlen, rlen};
        uint8_t *maps[2] = {tmap, rmap};
        for (int k = 0; k < 2; k++) {
            uint64_t nb = (lens[k] + 7) / 8;
            uint8_t *b = calloc(nb, 1);
            for (uint64_t i = 0; i < lens[k]; i++)
                if (maps[k][i]) b[i >> 3] |= 1u << (i & 7);
            fwrite(b, 1, nb, f);
            free(b);
        }
        fclose(f);
        rename(tmp, outp);
    }
    __atomic_store_n(&dumping, 0, __ATOMIC_RELEASE);
}

static void tb_exec(unsigned int vcpu, void *ud) {
    struct blk *b = ud;
    if (!b->done) {
        for (unsigned i = 0; i < b->n; i++) {
            uint64_t a = b->va[i];
            if (a >= tlo && a + b->sz[i] <= tlo + tlen)
                memset(tmap + (a - tlo), 1, b->sz[i]);
        }
        b->done = 1;
    }
}

static void mem_cb(unsigned int vcpu, qemu_plugin_meminfo_t info, uint64_t va, void *ud) {
    if (va - rlo < rlen) {
        unsigned w = 1u << qemu_plugin_mem_size_shift(info);
        uint64_t off = va - rlo;
        if (off + w > rlen) w = rlen - off;
        memset(rmap + off, 1, w);
    }
}

static void tb_trans(struct qemu_plugin_tb *tb, void *unused) {
    size_t n = qemu_plugin_tb_n_insns(tb);
    struct blk *b = calloc(1, sizeof *b);
    b->n = n;
    b->va = calloc(n, 8);
    b->sz = calloc(n, 1);
    for (size_t i = 0; i < n; i++) {
        struct qemu_plugin_insn *in = qemu_plugin_tb_get_insn(tb, i);
        b->va[i] = qemu_plugin_insn_vaddr(in);
        b->sz[i] = qemu_plugin_insn_size(in);
        qemu_plugin_register_vcpu_mem_cb(in, mem_cb, QEMU_PLUGIN_CB_NO_REGS, QEMU_PLUGIN_MEM_R, NULL);
    }
    qemu_plugin_register_vcpu_tb_exec_cb(tb, tb_exec, QEMU_PLUGIN_CB_NO_REGS, b);
}

static void *ticker(void *p) {
    for (;;) {
        struct timespec t = {0, 500000000};
        nanosleep(&t, NULL);
        dump();
    }
    return NULL;
}

static void at_exit(void *p) {
    dumping = 0;
    dump();
}

QEMU_PLUGIN_EXPORT int qemu_plugin_install(qemu_plugin_id_t id, const qemu_info_t *info, int argc, char **argv) {
    for (int i = 0; i < argc; i++) {
        char *a = argv[i];
        if (!strncmp(a, "text=", 5)) { tlo = strtoull(a + 5, &a, 16); tlen = strtoull(a + 1, NULL, 16); }
        else if (!strncmp(a, "ro=", 3)) { rlo = strtoull(a + 3, &a, 16); rlen = strtoull(a + 1, NULL, 16); }
        else if (!strncmp(a, "out=", 4)) { outp = malloc(strlen(a) + 32); sprintf(outp, "%s.%d", a + 4, (int)getpid()); }
    }
    if (!tlen || !rlen || !outp) {
        fprintf(stderr, "covplug: 要 text=、ro=、out=\n");
        return -1;
    }
    tmap = calloc(tlen, 1);
    rmap = calloc(rlen, 1);
    last = now();
    qemu_plugin_register_vcpu_tb_trans_cb(id, tb_trans, NULL);
    qemu_plugin_register_atexit_cb(id, at_exit, NULL);
    /* 写盘的线程挡住所有信号（起它之前挡、起完换回来，新线程照起它时的样子挡着）：发给整个进程的信号（子进程退出的 SIGCHLD
     * 这一类）内核可能交给这条线程，qemu 的信号处理只认它自己模拟 CPU 的线程，落在这条线程上 qemu 自己就崩（SIGSEGV，退出码
     * 139，标准错误上什么也没有）。2026-12-06 本机录拟真剧本时 80 轮里随机一轮工具跑完时崩过多次，核心转储的崩溃线程就是这条；
     * 研究阶段拟真剧本 80 轮在 798d21d 上停在第 35 轮多半也是它（同一个插件）。挡住以后两份同时各录 3 遍，6 遍都走完。 */
    sigset_t all, old;
    sigfillset(&all);
    pthread_sigmask(SIG_SETMASK, &all, &old);
    pthread_t th;
    pthread_create(&th, NULL, ticker, NULL);
    pthread_detach(th);
    pthread_sigmask(SIG_SETMASK, &old, NULL);
    return 0;
}
