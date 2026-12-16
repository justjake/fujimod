#include "dynarmic_ffi.h"
#include "dynarmic/interface/A32/a32.h"
#include "dynarmic/interface/A32/config.h"
#include "dynarmic/interface/A32/coprocessor.h"
#include "dynarmic/interface/exclusive_monitor.h"
#include "dynarmic/frontend/A32/a32_ir_emitter.h"
#include "dynarmic/frontend/A32/a32_types.h"
#include "dynarmic/ir/basic_block.h"
#include "dynarmic/ir/cond.h"
#include <memory>
#include <algorithm>
#include <iterator>
#include <vector>
#include <array>
#include <cstring>
#include <cstdlib>
#include <atomic>
#include <optional>
#include <bit>
#include <chrono>
#include <utility>
#include <ctime>
#if defined(_WIN32)
#    ifndef NOMINMAX
#        define NOMINMAX
#    endif
#    include <windows.h>
#else
#    include <sys/mman.h>
#    include <unistd.h>
#    if defined(__APPLE__)
#        include <mach/mach.h>
#        include <mach/mach_vm.h>
#    endif
#endif

using Dynarmic::ExclusiveMonitor;
using namespace Dynarmic::A32;

struct DynarmicInstance;

class CP15Impl final : public Coprocessor {
public:
    static constexpr uint32_t A7ActlrMask = 0x1000fc40u;
    static constexpr uint32_t A7ActlrSmp = 1u << 6;
    static constexpr uint32_t A7NsacrNsSmp = 1u << 18;
    // Cortex-A7 MPCore TRM DDI0464F 4.3.32/4.3.34: NSACR controls the
    // Non-secure CPACR CP10/CP11 fields and can force ASEDIS/D32DIS to one.
    static constexpr uint32_t A7CpacrMask = 0xc0f00000u;
    static constexpr uint32_t A7CpacrAseDis = 1u << 31;
    static constexpr uint32_t A7CpacrD32Dis = 1u << 30;
    static constexpr uint32_t A7CpacrCp11 = 3u << 22;
    static constexpr uint32_t A7CpacrCp10 = 3u << 20;
    static constexpr uint32_t A7NsacrNsAseDis = 1u << 15;
    static constexpr uint32_t A7NsacrNsD32Dis = 1u << 14;
    static constexpr uint32_t A7NsacrCp11 = 1u << 11;
    static constexpr uint32_t A7NsacrCp10 = 1u << 10;

    explicit CP15Impl(DynarmicInstance* inst, bool rprofile) : instance(inst), rprofile(rprofile) {
        regs.fill(0);
        if (rprofile) {
            regs[encode(0, 0, 0, 0)] = 0x411fc153; // MIDR (ARM Cortex-R5 r1p3)
            return;
        }
        regs[encode(0, 0, 0, 0)] = 0x410fc075; // MIDR (ARM Cortex-A7 r0p5)
        regs[encode(0, 0, 0, 1)] = 0x8444c004; // CTR
        regs[encode(0, 0, 0, 5)] = 0x80000000; // MPIDR (Multiprocessor Affinity, Core 0 default)
        regs[encode(0, 1, 0, 0)] = 0x00c50078; // SCTLR
        regs[encode(0, 1, 0, 1)] = 0x00000040; // ACTLR (SMP enabled)
        regs[encode(0, 1, 0, 2)] = 0x00f00000; // CPACR (full access to CP10/CP11 VFP/NEON)
        regs[encode(4, 15, 0, 0)] = 0xffff0000; // CBAR (Configuration Base Address)
        regs[encode(1, 0, 0, 0)] = cache_ids[0]; // CCSIDR default
        regs[encode(1, 0, 0, 1)] = 0x0a200023;   // CLIDR (Cortex-A7: L1 split I/D, L2 unified, LoC=2)
        regs[encode(0, 14, 0, 0)] = GenericTimerHz; // CNTFRQ, as Unicorn resets it
    }

    // The generic timer as Unicorn's Cortex-A7 core models it: CNTFRQ
    // resets to 62.5 MHz, the physical count is the host's monotonic clock
    // in 16 ns steps, and the comparators ignore writes and read as zero.
    // No timer interrupt is wired.
    static constexpr uint32_t GenericTimerHz = 62500000;
    static constexpr uint64_t GenericTimerNs = 16;

    // The 64-bit CP15 registers Unicorn's Cortex-A7 core stores, as
    // (low, high) words: TTBR0, TTBR1 and PAR, whose 32-bit views are their
    // low halves, then HTTBR and CNTVOFF. Unused CRn 15 encodings (opc2 6
    // and 7) hold the other halves, so snapshots keep them.
    std::optional<std::array<uint32_t*, 2>> StoredTwoWords(unsigned opc1, unsigned crm) {
        uint32_t* const high = &regs[encode(opc1, 15, crm, 7)];
        if (crm == 2 && opc1 <= 1) {
            return std::array<uint32_t*, 2>{&regs[encode(0, 2, 0, opc1)], high};
        }
        if (crm == 7 && opc1 == 0) {
            return std::array<uint32_t*, 2>{&regs[encode(0, 7, 4, 0)], high};
        }
        if (opc1 == 4 && (crm == 2 || crm == 14)) {
            return std::array<uint32_t*, 2>{&regs[encode(4, 15, crm, 6)], high};
        }
        return std::nullopt;
    }
    // CNTP_CVAL, CNTV_CVAL, CNTHP_CVAL.
    static bool TimerComparator(unsigned opc1, unsigned crm) {
        return crm == 14 && (opc1 == 2 || opc1 == 3 || opc1 == 6);
    }
    static std::uint64_t Ignore(void*, std::uint32_t, std::uint32_t) {
        return 0;
    }
    static std::uint64_t ReadPhysicalCount(void* user_arg, std::uint32_t, std::uint32_t);
    static std::uint64_t ReadVirtualCount(void* user_arg, std::uint32_t, std::uint32_t);
    // Coprocessor accesses this model has no answer for. The host step
    // refuses them before the JIT translates any; this only makes a missed
    // one end the run as an undefined instruction instead of aborting.
    static std::uint64_t Unsupported(void* user_arg, std::uint32_t, std::uint32_t);

    static constexpr size_t encode(unsigned opc1, unsigned crn, unsigned crm, unsigned opc2) {
        return ((opc1 & 7) << 11) | ((crn & 15) << 7) | ((crm & 15) << 3) | (opc2 & 7);
    }

    static std::uint64_t WriteCSSELR(void* user_arg, std::uint32_t val, std::uint32_t) {
        auto self = static_cast<CP15Impl*>(user_arg);
        self->Write(2, 0, 0, 0, val);
        uint32_t sel = val & 7;
        if (sel < 3) {
            self->Write(1, 0, 0, 0, self->cache_ids[sel]);
        }
        return 0;
    }

    static std::uint64_t WriteACTLR(void* user_arg, std::uint32_t val, std::uint32_t);
    static std::uint64_t ReadCPACR(void* user_arg, std::uint32_t, std::uint32_t);
    static std::uint64_t WriteCPACR(void* user_arg, std::uint32_t val, std::uint32_t);

    bool IsNonSecure() const;
    uint32_t ReadGuestCPACR() const;
    void WriteGuestCPACR(uint32_t value);

    std::optional<Callback> CompileInternalOperation(bool, unsigned, CoprocReg, CoprocReg, CoprocReg, unsigned) override {
        return Callback{ &Unsupported, instance };
    }

    CallbackOrAccessOneWord CompileSendOneWord(bool two, unsigned opc1, CoprocReg CRn, CoprocReg CRm, unsigned opc2) override {
        if (two) {
            return Callback{ &Unsupported, instance }; // MCR2, MRC2
        }
        unsigned crn = static_cast<unsigned>(CRn);
        unsigned crm = static_cast<unsigned>(CRm);
        if (opc1 == 2 && crn == 0 && crm == 0 && opc2 == 0) {
            return Callback{ &WriteCSSELR, this };
        }
        if (!rprofile && opc1 == 0 && crn == 1 && crm == 0 && opc2 == 1) {
            return Callback{ &WriteACTLR, this };
        }
        if (!rprofile && opc1 == 0 && crn == 1 && crm == 0 && opc2 == 2) {
            return Callback{ &WriteCPACR, this };
        }
        size_t key = encode(opc1, crn, crm, opc2);
        return &regs[key];
    }

    CallbackOrAccessTwoWords CompileSendTwoWords(bool two, unsigned opc, CoprocReg CRm) override {
        const auto crm = static_cast<unsigned>(CRm);
        if (!two && !rprofile) {
            if (const auto words = StoredTwoWords(opc, crm)) {
                return *words;
            }
            if (TimerComparator(opc, crm)) {
                return Callback{ &Ignore, this };
            }
        }
        return Callback{ &Unsupported, instance };
    }

    CallbackOrAccessOneWord CompileGetOneWord(bool two, unsigned opc1, CoprocReg CRn, CoprocReg CRm, unsigned opc2) override {
        if (two) {
            return Callback{ &Unsupported, instance }; // MCR2, MRC2
        }
        unsigned crn = static_cast<unsigned>(CRn);
        unsigned crm = static_cast<unsigned>(CRm);
        if (!rprofile && opc1 == 0 && crn == 1 && crm == 0 && opc2 == 2) {
            return Callback{ &ReadCPACR, this };
        }
        size_t key = encode(opc1, crn, crm, opc2);
        return &regs[key];
    }

    CallbackOrAccessTwoWords CompileGetTwoWords(bool two, unsigned opc, CoprocReg CRm) override {
        const auto crm = static_cast<unsigned>(CRm);
        if (!two && !rprofile) {
            if (crm == 14 && opc <= 1) {
                return Callback{ opc == 0 ? &ReadPhysicalCount : &ReadVirtualCount, this }; // CNTPCT, CNTVCT
            }
            if (const auto words = StoredTwoWords(opc, crm)) {
                return *words;
            }
            if (TimerComparator(opc, crm)) {
                return Callback{ &Ignore, this };
            }
        }
        return Callback{ &Unsupported, instance };
    }

    std::optional<Callback> CompileLoadWords(bool, bool, CoprocReg, std::optional<std::uint8_t>) override {
        return Callback{ &Unsupported, instance };
    }

    std::optional<Callback> CompileStoreWords(bool, bool, CoprocReg, std::optional<std::uint8_t>) override {
        return Callback{ &Unsupported, instance };
    }

    uint32_t Read(unsigned opc1, unsigned crn, unsigned crm, unsigned opc2) const {
        return regs[encode(opc1, crn, crm, opc2)];
    }

    void Write(unsigned opc1, unsigned crn, unsigned crm, unsigned opc2, uint32_t val) {
        if (!rprofile && opc1 == 0 && crn == 1 && crm == 0 && opc2 == 1) {
            val &= A7ActlrMask; // Cortex-A7 ACTLR writable bits.
        }
        regs[encode(opc1, crn, crm, opc2)] = val;
    }

    void SetCacheIds(uint32_t l1d, uint32_t l1i, uint32_t l2) {
        cache_ids = {l1d, l1i, l2};
        regs[encode(1, 0, 0, 0)] = l1d;
    }

    DynarmicInstance* instance;
    bool rprofile;
    std::array<uint32_t, 16384> regs;
    std::array<uint32_t, 3> cache_ids{0x7000001a, 0x20000009, 0x7000003a};
};

// Every other coprocessor: no access has an answer (see CP15Impl::Unsupported).
class UndefinedCoprocessor final : public Coprocessor {
public:
    explicit UndefinedCoprocessor(DynarmicInstance* inst) : undefined{ &CP15Impl::Unsupported, inst } {}
    std::optional<Callback> CompileInternalOperation(bool, unsigned, CoprocReg, CoprocReg, CoprocReg, unsigned) override {
        return undefined;
    }
    CallbackOrAccessOneWord CompileSendOneWord(bool, unsigned, CoprocReg, CoprocReg, unsigned) override {
        return undefined;
    }
    CallbackOrAccessTwoWords CompileSendTwoWords(bool, unsigned, CoprocReg) override {
        return undefined;
    }
    CallbackOrAccessOneWord CompileGetOneWord(bool, unsigned, CoprocReg, CoprocReg, unsigned) override {
        return undefined;
    }
    CallbackOrAccessTwoWords CompileGetTwoWords(bool, unsigned, CoprocReg) override {
        return undefined;
    }
    std::optional<Callback> CompileLoadWords(bool, bool, CoprocReg, std::optional<std::uint8_t>) override {
        return undefined;
    }
    std::optional<Callback> CompileStoreWords(bool, bool, CoprocReg, std::optional<std::uint8_t>) override {
        return undefined;
    }

private:
    Callback undefined;
};

class UserCallbacksImpl final : public UserCallbacks {
public:
    explicit UserCallbacksImpl(DynarmicCallbacks cb, DynarmicInstance* inst)
        : callbacks(cb), instance(inst) {}

    static void WritePrimask(std::uint64_t, std::uint64_t, std::uint64_t);
    static void GuardTransfer(std::uint64_t ctx, std::uint64_t word, std::uint64_t base);
    static void ExecuteExclusive(std::uint64_t ctx, std::uint64_t word_and_orig_rd, std::uint64_t rt_and_addr);

    static void GuardThumbTransfer(std::uint64_t ctx, std::uint64_t instruction, std::uint64_t base) {
        const auto* self = reinterpret_cast<UserCallbacksImpl*>(ctx);
        self->callbacks.guard_thumb_transfer(self->callbacks.user_data, instruction, base);
    }

    bool PreCodeReadHook(bool thumb, VAddr pc, IREmitter& ir) override;

    std::uint8_t* ram_read_ptr(VAddr vaddr, size_t size) const;
    std::uint8_t* ram_write_ptr(VAddr vaddr, size_t size) const;

    std::optional<std::uint32_t> MemoryReadCode(VAddr vaddr) override;

    std::uint8_t MemoryRead8(VAddr address) override {
        if (auto* p = ram_read_ptr(address, 1)) {
            std::uint8_t v; std::memcpy(&v, p, sizeof(v)); return v;
        }
        return static_cast<std::uint8_t>(callbacks.read(callbacks.user_data, address, 1));
    }

    void MemoryWrite8(VAddr address, std::uint8_t value) override {
        if (auto* p = ram_write_ptr(address, 1)) {
            std::memcpy(p, &value, sizeof(value)); return;
        }
        callbacks.write(callbacks.user_data, address, 1, value);
    }

    std::uint16_t MemoryRead16(VAddr address) override {
        if (auto* p = ram_read_ptr(address, 2)) {
            std::uint16_t v; std::memcpy(&v, p, sizeof(v)); return v;
        }
        return static_cast<std::uint16_t>(callbacks.read(callbacks.user_data, address, 2));
    }

    void MemoryWrite16(VAddr address, std::uint16_t value) override {
        if (auto* p = ram_write_ptr(address, 2)) {
            std::memcpy(p, &value, sizeof(value)); return;
        }
        callbacks.write(callbacks.user_data, address, 2, value);
    }

    std::uint32_t MemoryRead32(VAddr address) override {
        if (auto* p = ram_read_ptr(address, 4)) {
            std::uint32_t v; std::memcpy(&v, p, sizeof(v)); return v;
        }
        return static_cast<std::uint32_t>(callbacks.read(callbacks.user_data, address, 4));
    }

    std::uint32_t MemoryRead32Timed(VAddr address, std::uint64_t ticks_remaining) override {
        if (auto* p = ram_read_ptr(address, 4)) {
            std::uint32_t v; std::memcpy(&v, p, sizeof(v)); return v;
        }
        if (ticks_remaining > remaining_ticks)
            return MemoryRead32(address);
        return callbacks.timed_read32(callbacks.user_data, address, remaining_ticks - ticks_remaining);
    }

    void MemoryWrite32(VAddr address, std::uint32_t value) override {
        if (auto* p = ram_write_ptr(address, 4)) {
            std::memcpy(p, &value, sizeof(value)); return;
        }
        callbacks.write(callbacks.user_data, address, 4, value);
    }

    std::uint64_t MemoryRead64(VAddr address) override {
        if (auto* p = ram_read_ptr(address, 8)) {
            std::uint64_t v; std::memcpy(&v, p, sizeof(v)); return v;
        }
        return static_cast<std::uint64_t>(callbacks.read(callbacks.user_data, address, 8));
    }

    void MemoryWriteObserved(VAddr address, std::uint32_t bytes) override {
        callbacks.observe_write(callbacks.user_data, address, bytes);
    }
    void MemoryWrite64(VAddr address, std::uint64_t value) override {
        if (auto* p = ram_write_ptr(address, 8)) {
            std::memcpy(p, &value, sizeof(value)); return;
        }
        callbacks.write(callbacks.user_data, address, 8, value);
    }

    template <typename T>
    bool write_exclusive_impl(VAddr address, T value, T expected) {
        if (auto* p = ram_write_ptr(address, sizeof(T))) {
            if ((reinterpret_cast<uintptr_t>(p) & (sizeof(T) - 1)) == 0) {
                return std::atomic_ref<T>(*reinterpret_cast<T*>(p))
                    .compare_exchange_strong(expected, value, std::memory_order_acq_rel);
            }
        }
        const auto cur = static_cast<T>(callbacks.read(callbacks.user_data, address, sizeof(T)));
        if (cur != expected) {
            return false;
        }
        callbacks.write(callbacks.user_data, address, sizeof(T), static_cast<uint64_t>(value));
        return true;
    }

    bool MemoryWriteExclusive8(VAddr address, std::uint8_t value, std::uint8_t expected) override {
        return write_exclusive_impl<std::uint8_t>(address, value, expected);
    }

    bool MemoryWriteExclusive16(VAddr address, std::uint16_t value, std::uint16_t expected) override {
        return write_exclusive_impl<std::uint16_t>(address, value, expected);
    }

    bool MemoryWriteExclusive32(VAddr address, std::uint32_t value, std::uint32_t expected) override {
        return write_exclusive_impl<std::uint32_t>(address, value, expected);
    }

    bool MemoryWriteExclusive64(VAddr address, std::uint64_t value, std::uint64_t expected) override {
        return write_exclusive_impl<std::uint64_t>(address, value, expected);
    }

    void InterpreterFallback(VAddr, size_t) override;

    void CallSVC(std::uint32_t swi) override;
    void ExceptionRaised(VAddr pc, Exception exception) override;

    void AddTicks(std::uint64_t ticks) override {
        executed_ticks += ticks;
        if (remaining_ticks >= ticks) {
            remaining_ticks -= ticks;
        } else {
            remaining_ticks = 0;
        }
    }

    std::uint64_t GetTicksRemaining() override {
        return remaining_ticks;
    }

    void ResetTicks(std::uint64_t ticks) {
        remaining_ticks = ticks;
        executed_ticks = 0;
    }

    std::uint64_t ExecutedTicks() const {
        return executed_ticks;
    }

private:
    struct PrefetchedCode {
        VAddr address;
        std::uint32_t word;
        std::optional<std::uint32_t> next_word;
    };

    std::optional<std::uint32_t> ReadCheckedCode(VAddr address);
    std::optional<Dynarmic::IR::A32RestoringDivision> MatchRestoringDivision(VAddr pc, uint32_t first);
    std::optional<Dynarmic::IR::A32CountedShift> MatchCountedShift(VAddr pc, uint32_t first);
    std::optional<PrefetchedCode> prefetched_code;
    bool compiled_multiple_transfer = false;
    bool compiled_thumb_access = false;
    DynarmicCallbacks callbacks;
    DynarmicInstance* instance;
    std::uint64_t remaining_ticks = 0;
    std::uint64_t executed_ticks = 0;
};

struct DynarmicInstance {
    DynarmicCallbacks callbacks;
    bool thumb_only;
    bool fuse_thumb_scalar_prefix = false;
    std::unique_ptr<UserCallbacksImpl> callbacks_impl;
    std::shared_ptr<CP15Impl> cp15_impl;
    ExclusiveMonitor monitor{1};
    using PageTable = std::array<std::uint8_t*, UserConfig::NUM_PAGE_TABLE_ENTRIES>;
    std::unique_ptr<PageTable[]> tables;
    std::unique_ptr<const std::uint64_t*[]> code_watch_pages;
    std::unique_ptr<Jit> jit;
    DynarmicExitReason exit_reason = DYNARMIC_EXIT_REASON_TIMEOUT;
    std::atomic<bool> stop_requested{false};
    bool loop_acceleration = true;
    // Sorted A32 addresses whose entry the host observes: native blocks end
    // before them and exit there, so the host steps each one with its hooks.
    std::vector<std::uint32_t> watched_pcs;
    void* fastmem_base = nullptr;
    size_t fastmem_size = 0;

    UserConfig conf;
    const volatile uint8_t* store_guard = nullptr;
    bool observe_stores = false;
    bool guard_transfer_pending = false;
    uint32_t translation_context = 0;
    uint32_t exclusive_result = 0;
    bool exclusive_replay = false;

    ~DynarmicInstance() {
        jit.reset();
        if (fastmem_base != nullptr) {
#if defined(_WIN32)
            VirtualFree(fastmem_base, 0, MEM_RELEASE);
#else
            munmap(fastmem_base, fastmem_size);
#endif
            fastmem_base = nullptr;
            fastmem_size = 0;
        }
    }
};

std::uint64_t CP15Impl::WriteACTLR(void* user_arg, std::uint32_t val, std::uint32_t) {
    auto self = static_cast<CP15Impl*>(user_arg);
    const uint32_t cpsr = self->instance->jit->Cpsr();
    const bool monitor = (cpsr & 0x1f) == 0x16;
    const bool nonsecure = !monitor && (self->Read(0, 1, 1, 0) & 1) != 0;
    uint32_t mask = A7ActlrMask;
    if (nonsecure) {
        // DDI0464F 4.3.34: NSACR.NS_SMP grants the Non-secure SMP bit;
        // without it, Non-secure ACTLR writes are ignored.
        mask = (self->Read(0, 1, 1, 2) & A7NsacrNsSmp) ? A7ActlrSmp : 0;
    }
    const uint32_t current = self->Read(0, 1, 0, 1);
    self->Write(0, 1, 0, 1, (current & ~mask) | (val & mask));
    return 0;
}

std::uint64_t CP15Impl::ReadPhysicalCount(void*, std::uint32_t, std::uint32_t) {
    const auto ns = static_cast<std::uint64_t>(
        std::chrono::duration_cast<std::chrono::nanoseconds>(
            std::chrono::steady_clock::now().time_since_epoch())
            .count());
    return ns / GenericTimerNs;
}

std::uint64_t CP15Impl::ReadVirtualCount(void* user_arg, std::uint32_t, std::uint32_t) {
    const auto self = static_cast<CP15Impl*>(user_arg);
    // CNTVOFF applies in every state, as in Unicorn's core.
    const std::uint64_t offset =
        (static_cast<std::uint64_t>(self->regs[encode(4, 15, 14, 7)]) << 32) | self->regs[encode(4, 15, 14, 6)];
    return ReadPhysicalCount(user_arg, 0, 0) - offset;
}

std::uint64_t CP15Impl::Unsupported(void* user_arg, std::uint32_t, std::uint32_t) {
    const auto instance = static_cast<DynarmicInstance*>(user_arg);
    instance->exit_reason = DYNARMIC_EXIT_REASON_UNDEFINED;
    instance->jit->HaltExecution();
    return 0;
}

bool CP15Impl::IsNonSecure() const {
    const uint32_t mode = instance->jit->Cpsr() & 0x1f;
    // Monitor mode is Secure regardless of SCR.NS.
    return mode != 0x16 && (Read(0, 1, 1, 0) & 1) != 0;
}

uint32_t CP15Impl::ReadGuestCPACR() const {
    uint32_t value = Read(0, 1, 0, 2) & A7CpacrMask;
    if (!IsNonSecure()) {
        return value;
    }
    const uint32_t nsacr = Read(0, 1, 1, 2);
    if ((nsacr & A7NsacrCp10) == 0) value &= ~A7CpacrCp10;
    if ((nsacr & A7NsacrCp11) == 0) value &= ~A7CpacrCp11;
    if ((nsacr & A7NsacrNsAseDis) != 0) value |= A7CpacrAseDis;
    if ((nsacr & A7NsacrNsD32Dis) != 0) value |= A7CpacrD32Dis;
    return value;
}

void CP15Impl::WriteGuestCPACR(uint32_t value) {
    uint32_t writable = A7CpacrMask;
    if (IsNonSecure()) {
        const uint32_t nsacr = Read(0, 1, 1, 2);
        if ((nsacr & A7NsacrCp10) == 0) writable &= ~A7CpacrCp10;
        if ((nsacr & A7NsacrCp11) == 0) writable &= ~A7CpacrCp11;
        if ((nsacr & A7NsacrNsAseDis) != 0) writable &= ~A7CpacrAseDis;
        if ((nsacr & A7NsacrNsD32Dis) != 0) writable &= ~A7CpacrD32Dis;
    }
    const uint32_t current = Read(0, 1, 0, 2);
    Write(0, 1, 0, 2, (current & ~writable) | (value & writable));
}

std::uint64_t CP15Impl::ReadCPACR(void* user_arg, std::uint32_t, std::uint32_t) {
    return static_cast<CP15Impl*>(user_arg)->ReadGuestCPACR();
}

std::uint64_t CP15Impl::WriteCPACR(void* user_arg, std::uint32_t val, std::uint32_t) {
    static_cast<CP15Impl*>(user_arg)->WriteGuestCPACR(val);
    return 0;
}

void UserCallbacksImpl::GuardTransfer(std::uint64_t ctx, std::uint64_t word, std::uint64_t base) {
    const auto* self = reinterpret_cast<UserCallbacksImpl*>(ctx);
    self->instance->guard_transfer_pending =
        self->callbacks.guard_transfer(self->callbacks.user_data, word, base);
}

void UserCallbacksImpl::ExecuteExclusive(std::uint64_t ctx, std::uint64_t word_and_orig_rd, std::uint64_t rt_and_addr) {
    const auto* self = reinterpret_cast<UserCallbacksImpl*>(ctx);
    const uint32_t word = static_cast<uint32_t>(word_and_orig_rd);
    const uint32_t orig_rd = static_cast<uint32_t>(word_and_orig_rd >> 32);
    const uint32_t addr = static_cast<uint32_t>(rt_and_addr);
    const uint32_t rt_val = static_cast<uint32_t>(rt_and_addr >> 32);
    uint32_t result = orig_rd;
    if ((self->instance->jit->Cpsr() & 0x200u) != 0
        || !self->callbacks.exclusive_fast(self->callbacks.user_data, word, addr, rt_val, &result)) {
        self->instance->exclusive_result = orig_rd;
        self->instance->exclusive_replay = true;
        self->instance->exit_reason = DYNARMIC_EXIT_REASON_REPLAY;
        self->instance->jit->HaltExecution(Dynarmic::HaltReason::UserDefined2);
        return;
    }
    self->instance->exclusive_result = result;
}

inline std::uint8_t* UserCallbacksImpl::ram_read_ptr(VAddr vaddr, size_t size) const {
    if (instance->thumb_only || instance->guard_transfer_pending) return nullptr;
    const size_t off = vaddr & ((size_t{1} << UserConfig::PAGE_BITS) - 1);
    if (off + size > (size_t{1} << UserConfig::PAGE_BITS)) return nullptr;
    const uintptr_t entry = reinterpret_cast<uintptr_t>(instance->tables[0][vaddr >> UserConfig::PAGE_BITS]);
    if (!entry) return nullptr;
    return reinterpret_cast<std::uint8_t*>(entry & ~uintptr_t(1)) + vaddr;
}

inline std::uint8_t* UserCallbacksImpl::ram_write_ptr(VAddr vaddr, size_t size) const {
    if (instance->thumb_only || instance->guard_transfer_pending || instance->observe_stores) return nullptr;
    if (instance->store_guard && *instance->store_guard != 0) return nullptr;
    const size_t off = vaddr & ((size_t{1} << UserConfig::PAGE_BITS) - 1);
    if (off + size > (size_t{1} << UserConfig::PAGE_BITS)) return nullptr;
    const uintptr_t entry = reinterpret_cast<uintptr_t>(instance->tables[0][vaddr >> UserConfig::PAGE_BITS]);
    if (!entry || (entry & 1)) return nullptr;
    return reinterpret_cast<std::uint8_t*>(entry) + vaddr;
}

extern "C" void fujimod_dynarmic_exclusive(std::uint64_t ctx, std::uint64_t word_and_orig_rd, std::uint64_t rt_and_addr) {
    UserCallbacksImpl::ExecuteExclusive(ctx, word_and_orig_rd, rt_and_addr);
}

// Outside the 24-bit guest SVC immediate range.
constexpr uint32_t exit_before_instruction = 0x01000000;
constexpr uint32_t exit_recheck_irq = 0x01000001;
constexpr uint32_t max_thumb_block_instructions = 24;
constexpr uint32_t max_arm_block_instructions = 512;
std::optional<Dynarmic::IR::A32CountedShift> UserCallbacksImpl::MatchCountedShift(VAddr pc, uint32_t first) {
    using Dynarmic::IR::A32CountedShift;
    constexpr uint32_t bytes = A32CountedShift::instruction_count * 4;
    const uint32_t shifted = (first >> 12) & 15;
    // MOV Rv, Rv, LSR #1. A proof must exclude the program counter.
    if (shifted == 15 || first != (0xe1a000a0 | (shifted << 12) | shifted)
        || pc > UINT32_MAX - bytes) {
        return std::nullopt;
    }
    const auto add = ReadCheckedCode(pc + 4);
    if (!add) {
        return std::nullopt;
    }
    const uint32_t counter = (*add >> 12) & 15;
    // ADD Rc, Rc, #1; CMP Rv, #1; BHI to the first instruction.
    if (counter == 15 || counter == shifted
        || *add != (0xe2800001 | (counter << 16) | (counter << 12))
        || ReadCheckedCode(pc + 8) != (0xe3500001 | (shifted << 16))
        || ReadCheckedCode(pc + 12) != 0x8afffffb) {
        return std::nullopt;
    }
    return A32CountedShift{static_cast<uint8_t>(shifted), static_cast<uint8_t>(counter)};
}

std::optional<Dynarmic::IR::A32RestoringDivision> UserCallbacksImpl::MatchRestoringDivision(VAddr pc, uint32_t first) {
    using Dynarmic::IR::A32RestoringDivision;
    constexpr uint32_t bytes = A32RestoringDivision::instruction_count * 4;
    if ((first & 0xfff0fff0) != 0xe1500000 || pc > UINT32_MAX - bytes) {
        return std::nullopt;
    }
    const uint32_t remainder = (first >> 16) & 15;
    const uint32_t divisor = first & 15;
    const uint32_t remainder_operand = remainder << 16;
    const uint32_t compare = 0xe1500000 | remainder_operand | divisor;
    const uint32_t subtract = 0x20400000 | remainder_operand | (remainder << 12) | divisor;
    if (ReadCheckedCode(pc + 4) != subtract) {
        return std::nullopt;
    }
    const auto accumulate = ReadCheckedCode(pc + 8);
    if (!accumulate) {
        return std::nullopt;
    }
    const uint32_t quotient = (*accumulate >> 12) & 15;
    const uint32_t place = *accumulate & 15;
    const uint32_t registers = (1u << remainder) | (1u << divisor) | (1u << quotient) | (1u << place);
    const uint32_t or_result = 0x21800000 | (quotient << 16) | (quotient << 12) | place;
    if (std::popcount(registers) != 4 || (registers & (1u << 15)) != 0 || *accumulate != or_result) {
        return std::nullopt;
    }
    for (uint32_t shift = 1; shift < 4; ++shift) {
        const uint32_t lsr = (shift << 7) | (1 << 5);
        const uint32_t group = pc + shift * 12;
        if (ReadCheckedCode(group) != (compare | lsr)
            || ReadCheckedCode(group + 4) != (subtract | lsr)
            || ReadCheckedCode(group + 8) != (or_result | lsr)) {
            return std::nullopt;
        }
    }
    const auto branch = ReadCheckedCode(pc + bytes - 4);
    // BNE back to the first comparison, relative to the architectural PC.
    constexpr uint32_t branch_offset = (0u - (bytes + 4) / 4) & 0x00ffffff;
    if (ReadCheckedCode(pc + 48) != (0xe3500000 | remainder_operand)
        || ReadCheckedCode(pc + 52) != (0x11b00220 | (place << 12) | place)
        || ReadCheckedCode(pc + 56) != (0x11a00220 | (divisor << 12) | divisor)
        || branch != (0x1a000000 | branch_offset)) {
        return std::nullopt;
    }
    return A32RestoringDivision{static_cast<uint8_t>(remainder), static_cast<uint8_t>(divisor),
                                static_cast<uint8_t>(place), static_cast<uint8_t>(quotient)};
}

bool UserCallbacksImpl::PreCodeReadHook(bool thumb, VAddr pc, IREmitter& ir) {
    prefetched_code.reset();
    const LocationDescriptor start{ir.block.Location()};
    if (start.SingleStepping()) return true;
    const bool entry = start.PC() == pc;
    if (instance->thumb_only) {
        const auto end_block = [&] {
            if (entry) {
                if (thumb) ir.BranchWritePC(ir.Imm32(pc));
                else ir.BXWritePC(ir.Imm32(pc));
                ir.CallSupervisor(ir.Imm32(exit_before_instruction));
                ir.SetTerm(Dynarmic::IR::Term::CheckHalt{Dynarmic::IR::Term::ReturnToDispatch{}});
            } else if (compiled_thumb_access) {
                // An access served in place may ask to stop after it; the
                // halt returns at this instruction.
                if (thumb) ir.BranchWritePC(ir.Imm32(pc));
                else ir.BXWritePC(ir.Imm32(pc));
                ir.SetTerm(Dynarmic::IR::Term::CheckHalt{Dynarmic::IR::Term::LinkBlock{ir.current_location}});
            } else {
                ir.SetTerm(Dynarmic::IR::Term::LinkBlock{ir.current_location});
            }
            return false;
        };
        // EXC_RETURN targets and failed Thumb exchanges never fetch code.
        if (!thumb || pc >= 0xffffffe0) return end_block();
        if (entry) compiled_thumb_access = false;
        if (compiled_thumb_access || pc - start.PC() >= max_thumb_block_instructions * 2)
            return end_block();
        const VAddr aligned = pc & ~3u;
        if (const auto word = ReadCheckedCode(aligned)) {
            const auto first = static_cast<uint16_t>(*word >> ((pc & 2) * 8));
            const bool wide = first >= 0xe800;
            const auto next_word = wide && (pc & 2) ? ReadCheckedCode(aligned + 4) : std::nullopt;
            uint32_t instruction = first;
            if (wide) {
                const auto second_word = (pc & 2) ? next_word : word;
                if (!second_word) return end_block();
                const auto second = static_cast<uint16_t>(*second_word >> (((pc + 2) & 2) * 8));
                instruction |= static_cast<uint32_t>(second) << 16;
            }
            const auto kind = callbacks.thumb_batch_instruction(callbacks.user_data, instruction);
            if (kind == THUMB_BATCH_SYSTEM_READ) {
                if (!entry || ir.current_location.IT().IsInITBlock()) return end_block();
                const auto ipsr = ir.LoadHostU32(callbacks.mprofile_registers.ipsr);
                const auto system = static_cast<uint8_t>(instruction >> 16);
                auto value = ipsr;
                if (system == 16) {
                    const auto control = ir.LoadHostU32(callbacks.mprofile_registers.control);
                    const auto primask = ir.LoadHostU32(callbacks.mprofile_registers.primask);
                    const auto unprivileged = ir.And(control, ir.Imm32(1));
                    // The sign bit of x | -x is set exactly when x is nonzero.
                    const auto handler = ir.LogicalShiftRight(
                        Dynarmic::IR::U32{ir.Or(ipsr, ir.Sub(ir.Imm32(0), ipsr))}, ir.Imm8(31), ir.Imm1(0)).result;
                    const auto visible = ir.Or(ir.Eor(unprivileged, ir.Imm32(1)), handler);
                    value = ir.And(primask, visible);
                }
                ir.SetRegister(static_cast<Reg>((instruction >> 24) & 15), value);
                ir.current_location = ir.current_location.AdvancePC(4);
                ir.block.CycleCount()++;
                ir.SetTerm(Dynarmic::IR::Term::LinkBlock{ir.current_location});
                return false;
            }
            if (kind == THUMB_BATCH_PRIMASK_WRITE) {
                if (!entry || ir.current_location.IT().IsInITBlock()) return end_block();
                const auto value = wide ? ir.GetRegister(static_cast<Reg>(first & 15))
                                        : ir.Imm32((first >> 4) & 1);
                const auto next = ir.current_location.AdvancePC(wide ? 4 : 2);
                // A cleared mask returns to the observer at the next instruction.
                ir.BranchWritePC(ir.Imm32(next.PC()));
                ir.CallHostFunction(&UserCallbacksImpl::WritePrimask,
                    ir.Imm64(reinterpret_cast<uintptr_t>(this)), ir.ZeroExtendWordToLong(value),
                    ir.Imm64(0));
                ir.current_location = next;
                ir.block.CycleCount()++;
                ir.SetTerm(Dynarmic::IR::Term::CheckHalt{Dynarmic::IR::Term::LinkBlock{next}});
                return false;
            }
            const bool multiple = kind == THUMB_BATCH_MULTI_ACCESS;
            const bool scalar = kind == THUMB_BATCH_SINGLE_ACCESS;
            const bool access = multiple || scalar;
            const bool fuse = instance->fuse_thumb_scalar_prefix && scalar
                           && !start.IT().IsInITBlock() && !ir.current_location.IT().IsInITBlock()
                           && (!wide || instruction >> 28 != 15);
            if (kind == THUMB_BATCH_OBSERVE || (access && !entry && !fuse)
                || (multiple && ir.current_location.IT().IsInITBlock()))
                return end_block();
            // A scalar tail can retire its prefix when it has to replay.
            // Multiple transfers still preflight the whole span at entry.
            if (access && !entry) {
                ir.block.SetThumbAccessPrefix(ir.block.CycleCount());
            }
            compiled_thumb_access = access;
            if (multiple) {
                const auto base = wide ? static_cast<Reg>(first & 15) : Reg::SP;
                ir.CallHostFunction(&UserCallbacksImpl::GuardThumbTransfer,
                    ir.Imm64(reinterpret_cast<uintptr_t>(this)), ir.Imm64(instruction),
                    ir.ZeroExtendWordToLong(ir.GetRegister(base)));
            }
            // Translation and the transfer guard must see the same bytes.
            prefetched_code = PrefetchedCode{aligned, *word, next_word};
        } else {
            return end_block();
        }
        return true;
    }
    if (entry) compiled_multiple_transfer = false;
    const auto word = thumb ? std::nullopt : ReadCheckedCode(pc);
    if (word && instance->loop_acceleration) {
        if (auto counted_shift = MatchCountedShift(pc, *word)) {
            if (!entry) {
                // Give the loop its own entry even when ordinary execution
                // reaches it by falling through an instruction prefix.
                ir.SetTerm(Dynarmic::IR::Term::LinkBlock{ir.current_location});
                return false;
            }
            ir.block.SetCountedShift(*counted_shift);
        } else if (entry) {
            if (auto division = MatchRestoringDivision(pc, *word)) {
                ir.block.SetRestoringDivision(*division);
            }
        }
    }
    const auto consume_word = [&] {
        if (word) {
            prefetched_code = PrefetchedCode{pc, *word, std::nullopt};
        }
        return true;
    };
    uint32_t kind = word ? callbacks.batch_instruction(*word) : 0;
    if (kind >= 4 && kind <= 6 && (instance->jit->Cpsr() & 31) == 0x10) kind = 0;
    if (!instance->watched_pcs.empty()
        && std::binary_search(instance->watched_pcs.begin(), instance->watched_pcs.end(),
            static_cast<std::uint32_t>(pc))) {
        kind = 0;
    }
    if (kind == 9 || kind == 10 || kind == 11) {
        // This affects dispatch only. The runtime proof checks the current
        // instruction bytes again before advancing the loop.
        const uint32_t span = kind == 10 ? 8 : 12;
        kind = 1;
        if (pc >= span) {
            const auto first = ReadCheckedCode(pc - span);
            const auto second = ReadCheckedCode(pc - span + 4);
            const auto third = span == 12 ? ReadCheckedCode(pc - 4) : std::optional<std::uint32_t>{0};
            if (first && second && third && callbacks.is_counted_loop(*word, *first, *second, *third)) {
                kind = 7;
            }
        }
    }
    if (!entry) {
        if (pc - start.PC() < max_arm_block_instructions * 4) {
            if (kind == 1) return consume_word();
            if (kind == 2 && !compiled_multiple_transfer
                && (*word & (1 << 21)) == 0
                && ((*word >> 12) & 15) != 15) {
                const auto condition = static_cast<Dynarmic::IR::Cond>(*word >> 28);
                // An unconditional post-indexed transfer can recover its
                // base from the faulting address. A predicated transfer
                // extends only a contiguous region with the same predicate
                // and no base update.
                const bool continues_predicate = (*word & (1 << 24)) != 0
                    && ir.block.GetCondition() == condition
                    && ir.block.HasConditionFailedLocation()
                    && ir.block.ConditionFailedLocation() == static_cast<Dynarmic::IR::LocationDescriptor>(ir.current_location);
                if (condition == Dynarmic::IR::Cond::AL || continues_predicate) {
                    return consume_word();
                }
            }
        }
        ir.SetTerm(Dynarmic::IR::Term::LinkBlock{ir.current_location});
        return false;
    }
    if (kind == 12) {
        const auto next = ir.current_location.AdvancePC(4);
        if (*word == 0xf57ff01fu) {
            ir.BranchWritePC(ir.Imm32(next.PC()));
            ir.CallHostFunction(&fujimod_dynarmic_exclusive,
                ir.Imm64(reinterpret_cast<uintptr_t>(this)),
                ir.Imm64(*word),
                ir.Imm64(0));
            ir.current_location = next;
            ir.block.CycleCount()++;
            ir.SetTerm(Dynarmic::IR::Term::CheckHalt{Dynarmic::IR::Term::LinkBlock{next}});
            return false;
        }
        const auto cond = static_cast<Dynarmic::IR::Cond>(*word >> 28);
        if (cond != Dynarmic::IR::Cond::AL) {
            ir.block.SetCondition(cond);
            ir.block.SetConditionFailedLocation(next);
            ir.block.ConditionFailedCycleCount() = 1;
        }
        const bool is_load = (*word & (1u << 20)) != 0;
        const auto rn = static_cast<Reg>((*word >> 16) & 15);
        const auto rd = static_cast<Reg>((*word >> 12) & 15);
        const auto addr32 = ir.GetRegister(rn);
        const auto arg2 = ir.Pack2x32To1x64(ir.Imm32(*word), ir.GetRegister(rd));
        const auto arg3 = is_load
            ? ir.ZeroExtendWordToLong(addr32)
            : ir.Pack2x32To1x64(addr32, ir.GetRegister(static_cast<Reg>(*word & 15)));
        ir.BranchWritePC(ir.Imm32(next.PC()));
        ir.CallHostFunction(&fujimod_dynarmic_exclusive,
            ir.Imm64(reinterpret_cast<uintptr_t>(this)), arg2, arg3);
        ir.SetRegister(rd, ir.LoadHostU32(&instance->exclusive_result));
        ir.current_location = next;
        ir.block.CycleCount()++;
        ir.SetTerm(Dynarmic::IR::Term::CheckHalt{Dynarmic::IR::Term::LinkBlock{next}});
        return false;
    }
    if (kind == 4 || kind == 5) {
        const bool enable = kind == 5 && (*word & (1u << 18)) == 0;
        if (kind == 5) {
            const auto flags = *word & 0x1c0u;
            const auto status = ir.GetCpsr();
            ir.SetCpsr(enable ? ir.And(status, ir.Imm32(~flags)) : ir.Or(status, ir.Imm32(flags)));
        }
        ir.current_location = ir.current_location.AdvancePC(4);
        ir.block.CycleCount()++;
        if (enable && (*word & 0x80)) {
            ir.BranchWritePC(ir.Imm32(ir.current_location.PC()));
            ir.CallSupervisor(ir.Imm32(exit_recheck_irq));
            ir.SetTerm(Dynarmic::IR::Term::CheckHalt{Dynarmic::IR::Term::ReturnToDispatch{}});
            return false;
        }
        ir.SetTerm(Dynarmic::IR::Term::LinkBlock{ir.current_location});
        return false;
    }
    if (kind == 3) {
        const auto reg = static_cast<Reg>((*word >> 16) & 15);
        ir.CallHostFunction(&UserCallbacksImpl::GuardTransfer,
            ir.Imm64(reinterpret_cast<uintptr_t>(this)), ir.Imm64(*word),
            ir.ZeroExtendWordToLong(ir.GetRegister(reg)));
    }
    if (kind == 7) {
        // Fall-through retires the branch in the JIT. A taken back edge
        // exits with no ticks so the caller can try to accelerate the loop.
        ir.current_location = ir.current_location.AdvancePC(4);
        ir.block.SetCondition(static_cast<Dynarmic::IR::Cond>(*word >> 28));
        ir.block.SetConditionFailedLocation(ir.current_location);
        ir.block.ConditionFailedCycleCount() = 1;
    } else if (kind != 0) {
        compiled_multiple_transfer = kind == 3;
        return consume_word();
    }
    ir.BranchWritePC(ir.Imm32(pc));
    ir.CallSupervisor(ir.Imm32(exit_before_instruction));
    ir.SetTerm(Dynarmic::IR::Term::CheckHalt{Dynarmic::IR::Term::ReturnToDispatch{}});
    return false;
}

std::optional<std::uint32_t> UserCallbacksImpl::MemoryReadCode(VAddr address) {
    if (prefetched_code) {
        if (prefetched_code->address == address) return prefetched_code->word;
        if (prefetched_code->address + 4 == address && prefetched_code->next_word)
            return prefetched_code->next_word;
    }
    return ReadCheckedCode(address);
}

std::optional<std::uint32_t> UserCallbacksImpl::ReadCheckedCode(VAddr address) {
    std::uint32_t word;
    if (callbacks.read_code(callbacks.user_data, address, &word)) {
        return word;
    }
    return std::nullopt;
}

void UserCallbacksImpl::WritePrimask(std::uint64_t self, std::uint64_t value, std::uint64_t) {
    auto& callbacks = *reinterpret_cast<UserCallbacksImpl*>(self);
    const auto& registers = callbacks.callbacks.mprofile_registers;
    if (*registers.ipsr == 0 && (*registers.control & 1) != 0) return;
    const auto mask = static_cast<std::uint32_t>(value) & 1;
    if (*registers.primask == mask) return;
    *registers.primask = mask;
    // Raising the mask cannot make an exception deliverable, so only a
    // cleared mask returns to the observer.
    if (mask) return;
    callbacks.instance->exit_reason = DYNARMIC_EXIT_REASON_INTERRUPT_RECHECK;
    callbacks.instance->jit->HaltExecution(Dynarmic::HaltReason::UserDefined2);
}

void UserCallbacksImpl::InterpreterFallback(VAddr, size_t) {
    instance->exit_reason = DYNARMIC_EXIT_REASON_UNDEFINED;
    instance->jit->HaltExecution();
}

void UserCallbacksImpl::CallSVC(std::uint32_t immediate) {
    instance->exit_reason = immediate == exit_before_instruction
        ? DYNARMIC_EXIT_REASON_REPLAY
        : immediate == exit_recheck_irq ? DYNARMIC_EXIT_REASON_INTERRUPT_RECHECK : DYNARMIC_EXIT_REASON_SVC;
    instance->jit->HaltExecution();
}

void UserCallbacksImpl::ExceptionRaised(VAddr pc, Exception exception) {
    switch (exception) {
        case Exception::WaitForInterrupt:
            instance->exit_reason = DYNARMIC_EXIT_REASON_WFI;
            instance->jit->HaltExecution();
            break;
        case Exception::WaitForEvent:
            instance->exit_reason = DYNARMIC_EXIT_REASON_WFE;
            instance->jit->HaltExecution();
            break;
        case Exception::SendEvent:
        case Exception::SendEventLocal:
            instance->exit_reason = DYNARMIC_EXIT_REASON_SEV;
            instance->jit->HaltExecution();
            break;
        case Exception::UndefinedInstruction: {
            uint32_t op = 0;
            auto c = MemoryReadCode(pc);
            if (c) op = *c;
            std::fprintf(stderr, "Dynarmic UndefinedInstruction at PC=0x%08x, opcode=0x%08x\n", pc, op);
            instance->exit_reason = DYNARMIC_EXIT_REASON_UNDEFINED;
            instance->jit->HaltExecution();
            break;
        }
        case Exception::NoExecuteFault:
            std::fprintf(stderr, "Dynarmic NoExecuteFault at PC=0x%08x\n", pc);
            instance->exit_reason = DYNARMIC_EXIT_REASON_NO_EXECUTE;
            instance->jit->HaltExecution();
            break;
        case Exception::Breakpoint:
            instance->exit_reason = DYNARMIC_EXIT_REASON_BREAKPOINT;
            instance->jit->HaltExecution();
            break;
        default:
            break;
    }
}

extern "C" {

DynarmicInstance* dynarmic_create(const DynarmicCallbacks* callbacks, bool thumb_only, bool rprofile) {
    auto inst = std::make_unique<DynarmicInstance>();
    inst->callbacks = *callbacks;
    inst->thumb_only = thumb_only;

    inst->callbacks_impl = std::make_unique<UserCallbacksImpl>(inst->callbacks, inst.get());
    inst->cp15_impl = std::make_shared<CP15Impl>(inst.get(), rprofile);

    UserConfig conf;
    conf.callbacks = inst->callbacks_impl.get();
    conf.global_monitor = &inst->monitor;
    conf.arch_version = ArchVersion::v7;
    conf.thumb_only = thumb_only;
    conf.transfer_guard = &UserCallbacksImpl::GuardTransfer;
    conf.always_little_endian = thumb_only;
    // x64 can address an adjacent store table with a displacement. Arm64
    // can test the tag directly. Thumb code watches need per-word checks.
#if defined(__x86_64__) || defined(_M_X64)
    conf.split_store_table = !thumb_only;
#endif
    inst->tables = std::make_unique<DynarmicInstance::PageTable[]>(conf.split_store_table ? 2 : 1);
    conf.page_table = &inst->tables[0];
    conf.absolute_offset_page_table = !thumb_only;
    conf.timed_read32_cache = static_cast<Dynarmic::A32::TimedRead32Cache*>(callbacks->inline_read32);
    conf.page_table_pointer_mask_bits = 1;
#if defined(__aarch64__) || defined(__x86_64__)
    if (thumb_only) {
        inst->code_watch_pages = std::make_unique<const std::uint64_t*[]>(UserConfig::NUM_PAGE_TABLE_ENTRIES);
        conf.code_watch_pages = inst->code_watch_pages.get();
        conf.page_table_pointer_mask_bits = 2;
    }
#endif
#if defined(__x86_64__)
    // Peers raise the store guard before they reread bytes for a new code
    // watch; a direct store that raced one is reported (MemoryWriteObserved).
    conf.recheck_store_guard = thumb_only;
#endif
    conf.detect_misaligned_access_via_page_table = 16 | 32 | 64;
    conf.only_detect_misalignment_via_page_table_on_page_boundary = true;
    conf.check_halt_on_memory_access = true;
    conf.optimizations = conf.optimizations & ~Dynarmic::OptimizationFlag::ReturnStackBuffer;
    conf.enable_cycle_counting = true;
    conf.check_cycle_budget = true;
    conf.guard_native_writes = true;
    if (!thumb_only) {
        // Fastmem stays off: turning it on needs an explicit creation option,
        // not an environment variable (AGENTS.md, "Configuration").
        constexpr bool fastmem_enabled = false;
        constexpr size_t fastmem_bytes = size_t{1} << 32;
        if (fastmem_enabled) {
#if defined(_WIN32)
            inst->fastmem_base = VirtualAlloc(nullptr, fastmem_bytes, MEM_RESERVE, PAGE_NOACCESS);
#else
            void* reserved = mmap(nullptr, fastmem_bytes, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
            if (reserved != MAP_FAILED) {
                inst->fastmem_base = reserved;
            }
#endif
        }
        if (inst->fastmem_base != nullptr) {
            inst->fastmem_size = fastmem_bytes;
            conf.fastmem_pointer = reinterpret_cast<uintptr_t>(inst->fastmem_base);
            conf.fastmem_exclusive_access = false;
            conf.recompile_on_fastmem_failure = true;
        }
    }
#if defined(__aarch64__) || defined(__x86_64__) || defined(_M_X64)
    // The worker serves Thumb callbacks at the recorded instruction position.
    conf.record_access_position = thumb_only;
#endif
    conf.hook_hint_instructions = true;
    conf.hook_isb = false;

    if (!thumb_only) {
        // CP10/CP11 decode as VFP and Advanced SIMD before any coprocessor.
        const auto undefined = std::make_shared<UndefinedCoprocessor>(inst.get());
        for (size_t cp = 0; cp < conf.coprocessors.size(); cp++) {
            if (cp != 10 && cp != 11) {
                conf.coprocessors[cp] = undefined;
            }
        }
        conf.coprocessors[15] = inst->cp15_impl;
    }

    inst->conf = conf;
    inst->jit = std::make_unique<Jit>(inst->conf);
    return inst.release();
}

void dynarmic_set_check_cycle_budget(DynarmicInstance* inst, bool enabled) {
    if (!inst || !inst->jit || inst->conf.check_cycle_budget == enabled) {
        return;
    }
    const auto regs = inst->jit->Regs();
    const auto ext_regs = inst->jit->ExtRegs();
    const auto cpsr = inst->jit->Cpsr();
    const auto fpscr = inst->jit->Fpscr();
    inst->conf.check_cycle_budget = enabled;
    inst->jit = std::make_unique<Jit>(inst->conf);
    inst->jit->Regs() = regs;
    inst->jit->ExtRegs() = ext_regs;
    inst->jit->SetCpsr(cpsr);
    inst->jit->SetFpscr(fpscr);
#if defined(__aarch64__) || defined(__x86_64__) || defined(_M_X64)
    inst->jit->SetTranslationContext(inst->translation_context);
    inst->jit->ObserveStores(inst->observe_stores);
    inst->jit->SetStoreGuard(inst->store_guard);
#endif
}

void dynarmic_destroy(DynarmicInstance* inst) {
    if (inst) {
        delete inst;
    }
}

void dynarmic_set_translation_context(DynarmicInstance* inst, uint32_t value) {
    inst->translation_context = value;
    inst->jit->SetTranslationContext(value);
}

void dynarmic_set_native_loop_acceleration(DynarmicInstance* inst, bool enabled) {
    if (inst->loop_acceleration != enabled) {
        inst->loop_acceleration = enabled;
        inst->jit->ClearCache();
    }
}

void dynarmic_enable_thumb_access_fusion(DynarmicInstance* inst) {
#if defined(__aarch64__) || defined(__x86_64__) || defined(_M_X64)
    if (inst->thumb_only && !inst->fuse_thumb_scalar_prefix) {
        inst->fuse_thumb_scalar_prefix = true;
        inst->jit->ClearCache();
    }
#else
    (void)inst;
#endif
}

void dynarmic_observe_stores(DynarmicInstance* inst, bool enabled) {
    inst->observe_stores = enabled;
    inst->jit->ObserveStores(enabled);
}

uint64_t dynarmic_access_ticks_remaining(DynarmicInstance* inst) {
#if defined(__aarch64__) || defined(__x86_64__) || defined(_M_X64)
    return inst->jit->AccessTicksRemaining();
#else
    (void)inst;
    return ~uint64_t(0);
#endif
}

void dynarmic_set_store_guard(DynarmicInstance* inst, const volatile uint8_t* guard) {
    inst->store_guard = guard;
    inst->jit->SetStoreGuard(guard);
}

void dynarmic_read_gprs(DynarmicInstance* inst, uint32_t* values) {
    const auto& registers = inst->jit->Regs();
    std::memcpy(values, registers.data(), 15 * sizeof(uint32_t));
}

void dynarmic_write_loop_state(DynarmicInstance* inst, const uint32_t* values, uint32_t cpsr, bool flags_changed) {
    auto& registers = inst->jit->Regs();
    std::memcpy(registers.data(), values, 15 * sizeof(uint32_t));
    if (flags_changed) {
        inst->jit->SetCpsr(cpsr);
    }
}

void dynarmic_read_snapshot(DynarmicInstance* inst, uint32_t* ext_regs, uint32_t* cp15, uint32_t* cache_ids) {
    const auto& vectors = inst->jit->ExtRegs();
    const auto& system = *inst->cp15_impl;
    std::memcpy(ext_regs, vectors.data(), vectors.size() * sizeof(uint32_t));
    std::memcpy(cp15, system.regs.data(), system.regs.size() * sizeof(uint32_t));
    std::memcpy(cache_ids, system.cache_ids.data(), system.cache_ids.size() * sizeof(uint32_t));
}

void dynarmic_write_snapshot(DynarmicInstance* inst, const uint32_t* ext_regs, const uint32_t* cp15, const uint32_t* cache_ids) {
    auto& vectors = inst->jit->ExtRegs();
    auto& system = *inst->cp15_impl;
    std::memcpy(vectors.data(), ext_regs, vectors.size() * sizeof(uint32_t));
    std::memcpy(system.regs.data(), cp15, system.regs.size() * sizeof(uint32_t));
    std::memcpy(system.cache_ids.data(), cache_ids, system.cache_ids.size() * sizeof(uint32_t));
    inst->jit->ClearExclusiveState();
}

uint8_t** dynarmic_data_pages(DynarmicInstance* inst) {
    return inst->tables[0].data();
}

uint8_t** dynarmic_store_pages(DynarmicInstance* inst) {
    return inst->conf.split_store_table ? inst->tables[1].data() : nullptr;
}

const uint64_t** dynarmic_code_watch_pages(DynarmicInstance* inst) {
    return inst->code_watch_pages.get();
}

size_t dynarmic_fastmem_page_size(void) {
#if defined(_WIN32)
    SYSTEM_INFO info{};
    GetSystemInfo(&info);
    return info.dwPageSize ? static_cast<size_t>(info.dwPageSize) : 4096;
#else
    long page_size = sysconf(_SC_PAGESIZE);
    return page_size > 0 ? static_cast<size_t>(page_size) : 4096;
#endif
}

static bool fastmem_range_valid(DynarmicInstance* inst, uint32_t guest_vaddr, size_t len) {
    if (!inst || !inst->fastmem_base || len == 0) {
        return false;
    }
    const size_t page_size = dynarmic_fastmem_page_size();
    if ((guest_vaddr & (page_size - 1)) != 0 || (len & (page_size - 1)) != 0) {
        return false;
    }
    return static_cast<uint64_t>(guest_vaddr) + len <= inst->fastmem_size;
}

bool dynarmic_fastmem_map(DynarmicInstance* inst, uint32_t guest_vaddr, void* host_ptr, size_t len, bool writable) {
    if (!fastmem_range_valid(inst, guest_vaddr, len) || !host_ptr) {
        return false;
    }
    const size_t page_size = dynarmic_fastmem_page_size();
    if ((reinterpret_cast<uintptr_t>(host_ptr) & (page_size - 1)) != 0) {
        return false;
    }
#if defined(__APPLE__)
    mach_vm_address_t target = reinterpret_cast<mach_vm_address_t>(
        static_cast<uint8_t*>(inst->fastmem_base) + guest_vaddr);
    const mach_vm_address_t src = reinterpret_cast<mach_vm_address_t>(host_ptr);
    vm_prot_t cur_prot = VM_PROT_NONE;
    vm_prot_t max_prot = VM_PROT_NONE;
    const kern_return_t kr = mach_vm_remap(
        mach_task_self(),
        &target,
        len,
        0,
        VM_FLAGS_FIXED | VM_FLAGS_OVERWRITE,
        mach_task_self(),
        src,
        FALSE,
        &cur_prot,
        &max_prot,
        VM_INHERIT_NONE);
    if (kr != KERN_SUCCESS) {
        return false;
    }
    if (writable && (max_prot & VM_PROT_WRITE) == 0) {
        dynarmic_fastmem_unmap(inst, guest_vaddr, len);
        return false;
    }
    if (mprotect(reinterpret_cast<void*>(target), len, PROT_READ | (writable ? PROT_WRITE : 0)) != 0) {
        dynarmic_fastmem_unmap(inst, guest_vaddr, len);
        return false;
    }
    return true;
#else
    (void)writable;
    return false;
#endif
}

void dynarmic_fastmem_protect(DynarmicInstance* inst, uint32_t guest_vaddr, size_t len, bool writable) {
    if (!fastmem_range_valid(inst, guest_vaddr, len)) {
        return;
    }
#if defined(__APPLE__)
    void* target = static_cast<uint8_t*>(inst->fastmem_base) + guest_vaddr;
    if (mprotect(target, len, PROT_READ | (writable ? PROT_WRITE : 0)) != 0) {
        dynarmic_fastmem_unmap(inst, guest_vaddr, len);
    }
#else
    (void)writable;
#endif
}

void dynarmic_fastmem_unmap(DynarmicInstance* inst, uint32_t guest_vaddr, size_t len) {
    if (!fastmem_range_valid(inst, guest_vaddr, len)) {
        return;
    }
#if !defined(_WIN32)
    void* target = static_cast<uint8_t*>(inst->fastmem_base) + guest_vaddr;
    mmap(target, len, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
#endif
}

DynarmicExitReason dynarmic_run(DynarmicInstance* inst, uint64_t budget, uint64_t* executed) {
    inst->exit_reason = DYNARMIC_EXIT_REASON_TIMEOUT;
    inst->guard_transfer_pending = false;
    inst->exclusive_replay = false;
    inst->callbacks_impl->ResetTicks(budget);
    inst->stop_requested.store(false, std::memory_order_relaxed);
    inst->jit->ClearHalt(Dynarmic::HaltReason::UserDefined1 | Dynarmic::HaltReason::UserDefined2 | Dynarmic::HaltReason::MemoryAbort);
    inst->jit->Run();
    *executed = inst->callbacks_impl->ExecutedTicks();
    if (inst->exclusive_replay) {
        inst->exclusive_replay = false;
        if (*executed > 0) {
            *executed -= 1;
        }
        inst->jit->Regs()[15] -= 4;
        return DYNARMIC_EXIT_REASON_REPLAY;
    }
    if (inst->stop_requested.load(std::memory_order_relaxed)) {
        return DYNARMIC_EXIT_REASON_STOPPED;
    }
    return inst->exit_reason;
}

DynarmicExitReason dynarmic_step(DynarmicInstance* inst, uint64_t* executed) {
    if (!inst) return DYNARMIC_EXIT_REASON_ERROR;
    inst->exit_reason = DYNARMIC_EXIT_REASON_TIMEOUT;
    inst->guard_transfer_pending = false;
    inst->callbacks_impl->ResetTicks(1);
    inst->stop_requested.store(false, std::memory_order_relaxed);
    inst->jit->ClearHalt(Dynarmic::HaltReason::UserDefined1 | Dynarmic::HaltReason::UserDefined2 | Dynarmic::HaltReason::MemoryAbort);
    inst->jit->Step();
    *executed = inst->callbacks_impl->ExecutedTicks();
    if (inst->stop_requested.load(std::memory_order_relaxed)) {
        return DYNARMIC_EXIT_REASON_STOPPED;
    }
    return inst->exit_reason;
}

void dynarmic_halt_after_access(DynarmicInstance* inst) {
    inst->jit->HaltExecution(Dynarmic::HaltReason::UserDefined2);
}

void dynarmic_abort_access(DynarmicInstance* inst) {
    inst->jit->HaltExecution(Dynarmic::HaltReason::MemoryAbort);
}

void dynarmic_memory_control(DynarmicInstance* inst, DynarmicMemoryControl* control) {
    const auto& cp = *inst->cp15_impl;
    control->sctlr = cp.Read(0, 1, 0, 0); // SCTLR
    control->ttbr0 = cp.Read(0, 2, 0, 0); // TTBR0
    control->ttbr1 = cp.Read(0, 2, 0, 1); // TTBR1
    control->ttbcr = cp.Read(0, 2, 0, 2); // TTBCR
    control->dacr = cp.Read(0, 3, 0, 0); // DACR
    control->fcseidr = cp.Read(0, 13, 0, 0); // FCSEIDR
    control->cpsr = inst->jit->Cpsr();
    control->cpacr = cp.Read(0, 1, 0, 2); // CPACR
}

void dynarmic_stop(DynarmicInstance* inst) {
    if (inst) {
        inst->stop_requested.store(true, std::memory_order_relaxed);
        inst->jit->HaltExecution();
    }
}

void dynarmic_set_watched_pcs(DynarmicInstance* inst, const uint32_t* pcs, size_t count) {
    std::vector<std::uint32_t> next(pcs, pcs + count);
    if (next == inst->watched_pcs) return;
    std::vector<std::uint32_t> changed;
    std::set_symmetric_difference(
        inst->watched_pcs.begin(), inst->watched_pcs.end(),
        next.begin(), next.end(),
        std::back_inserter(changed));
    inst->watched_pcs = std::move(next);
    if (inst->jit) {
        for (const std::uint32_t pc : changed) {
            inst->jit->InvalidateCacheRange(pc, 4);
        }
    }
}

void dynarmic_clear_cache(DynarmicInstance* inst) {
    if (inst) {
        inst->jit->ClearCache();
    }
}

void dynarmic_invalidate_cache(DynarmicInstance* inst, uint32_t vaddr, size_t length) {
    if (inst) {
        inst->jit->InvalidateCacheRange(vaddr, length);
    }
}

uint32_t dynarmic_get_reg(DynarmicInstance* inst, uint32_t reg) {
    if (!inst || reg > 15) return 0;
    return inst->jit->Regs()[reg];
}

void dynarmic_set_reg(DynarmicInstance* inst, uint32_t reg, uint32_t val) {
    if (inst && reg <= 15) {
        inst->jit->Regs()[reg] = val;
    }
}

uint32_t dynarmic_get_s(DynarmicInstance* inst, uint32_t reg) {
    return inst->jit->ExtRegs()[reg];
}

void dynarmic_set_s(DynarmicInstance* inst, uint32_t reg, uint32_t val) {
    inst->jit->ExtRegs()[reg] = val;
}

uint32_t dynarmic_get_cpsr(DynarmicInstance* inst) {
    return inst ? inst->jit->Cpsr() : 0;
}

void dynarmic_set_cpsr(DynarmicInstance* inst, uint32_t val) {
    if (inst) {
        inst->jit->SetCpsr(val);
    }
}

uint32_t dynarmic_get_fpscr(DynarmicInstance* inst) {
    return inst ? inst->jit->Fpscr() : 0;
}

void dynarmic_set_fpscr(DynarmicInstance* inst, uint32_t val) {
    if (inst) {
        inst->jit->SetFpscr(val);
    }
}

void dynarmic_set_cp15(DynarmicInstance* inst, uint32_t opc1, uint32_t crn, uint32_t crm, uint32_t opc2, uint32_t val) {
    if (inst && inst->cp15_impl) {
        inst->cp15_impl->Write(opc1, crn, crm, opc2, val);
    }
}

uint32_t dynarmic_get_cp15(DynarmicInstance* inst, uint32_t opc1, uint32_t crn, uint32_t crm, uint32_t opc2) {
    if (inst && inst->cp15_impl) {
        return inst->cp15_impl->Read(opc1, crn, crm, opc2);
    }
    return 0;
}

uint32_t dynarmic_get_cpacr_guest_view(DynarmicInstance* inst) {
    if (inst && inst->cp15_impl) {
        return inst->cp15_impl->ReadGuestCPACR();
    }
    return 0;
}

void dynarmic_set_cache_ids(DynarmicInstance* inst, uint32_t l1d, uint32_t l1i, uint32_t l2) {
    if (inst && inst->cp15_impl) {
        inst->cp15_impl->SetCacheIds(l1d, l1i, l2);
    }
}

}
