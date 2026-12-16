#include "a64_ffi.h"

#include <algorithm>
#include <array>
#include <memory>
#include <optional>

#include "dynarmic/interface/A64/a64.h"
#include "dynarmic/interface/A64/system_state.h"
#include "dynarmic/interface/exclusive_monitor.h"

using Dynarmic::A64::Exception;
using Dynarmic::A64::Jit;
using Dynarmic::A64::Vector;
using Dynarmic::HaltReason;

static_assert(static_cast<uint32_t>(HaltReason::UserDefined2) == 0x02000000);

struct DynarmicA64 final : Dynarmic::A64::UserCallbacks {
    const DynarmicA64Callbacks callbacks;
    Dynarmic::A64::SystemState system;
    Dynarmic::ExclusiveMonitor monitor{1};
    Dynarmic::A64::GuestProfile profile;
    Jit jit;
    DynarmicA64Run outcome{};
    uint64_t budget = 0;
    uint64_t invocation_start = 0;
    uint64_t invocation_budget = 0;
    bool unretired_callback = false;

    explicit DynarmicA64(DynarmicA64Callbacks callbacks_) : callbacks(callbacks_), jit(config()) {}

    Dynarmic::A64::UserConfig config() {
        Dynarmic::A64::UserConfig config{this};
        config.global_monitor = &monitor;
        config.external_exclusive_monitor = true;
        config.guest_profile = &profile;
        config.external_halt_word = callbacks.halt_word;
        config.hook_system_instructions = true;
        config.check_cycle_budget = true;
        config.coherent_el1_data_cache = true;
        config.hook_hint_instructions = true;
        config.check_halt_on_memory_access = true;
        config.track_memory_access = true;
        config.page_table = callbacks.read_pages;
        config.page_table_address_space_bits = 36;
        config.silently_mirror_page_table = false;
        // Bit 0 tags pages whose stores must use the checked callback.
        config.page_table_pointer_mask_bits = 1;
        config.page_table_write_revision = callbacks.write_revision;
        config.page_table_watch_revision = callbacks.watch_revision;
        config.detect_misaligned_access_via_page_table = 16 | 32 | 64 | 128;
        config.only_detect_misalignment_via_page_table_on_page_boundary = true;
        return config;
    }

    std::optional<uint32_t> MemoryReadCode(uint64_t address) override {
        uint32_t word;
        if (!callbacks.fetch(callbacks.user_data, address, &word)) {
            return std::nullopt;
        }
        return word;
    }

    uint64_t Progress(uint64_t remaining) const {
        return invocation_start + invocation_budget - remaining;
    }

    Vector Access(uint64_t address, uint32_t bytes, std::optional<Vector> store = std::nullopt, bool* exclusive = nullptr) {
        Vector value{};
        const auto at = jit.GetMemoryAccessPosition();
        if (!at || at->ticks_remaining > invocation_budget) {
            Stop(DYNARMIC_A64_UNSUPPORTED, jit.GetPC());
            jit.HaltExecution(HaltReason::MemoryAbort);
            return value;
        }
        const auto retired = Progress(at->ticks_remaining);
        bool ok;
        if (exclusive) {
            if (store) value = *store;
            const auto result = callbacks.exclusive(callbacks.user_data, address, bytes, at->pc, retired, value.data(), store.has_value());
            *exclusive = result == 0;
            ok = result != DYNARMIC_A64_EXCLUSIVE_ABORT;
        } else {
            ok = store ? callbacks.write(callbacks.user_data, address, bytes, at->pc, retired, store->data())
                       : callbacks.read(callbacks.user_data, address, bytes, at->pc, retired, value.data());
        }
        if (!ok) {
            Stop(DYNARMIC_A64_DATA_ABORT, at->pc);
            jit.HaltExecution(HaltReason::MemoryAbort);
        }
        return value;
    }

    uint8_t MemoryRead8(uint64_t address) override { return static_cast<uint8_t>(Access(address, 1)[0]); }
    uint16_t MemoryRead16(uint64_t address) override { return static_cast<uint16_t>(Access(address, 2)[0]); }
    uint32_t MemoryRead32(uint64_t address) override { return static_cast<uint32_t>(Access(address, 4)[0]); }
    uint64_t MemoryRead64(uint64_t address) override { return Access(address, 8)[0]; }
    Vector MemoryRead128(uint64_t address) override { return Access(address, 16); }

    void MemoryWrite8(uint64_t address, uint8_t value) override { Access(address, 1, Vector{value, 0}); }
    void MemoryWrite16(uint64_t address, uint16_t value) override { Access(address, 2, Vector{value, 0}); }
    void MemoryWrite32(uint64_t address, uint32_t value) override { Access(address, 4, Vector{value, 0}); }
    void MemoryWrite64(uint64_t address, uint64_t value) override { Access(address, 8, Vector{value, 0}); }
    void MemoryWrite128(uint64_t address, Vector value) override { Access(address, 16, value); }
    Vector MemoryReadExclusive(uint64_t address, uint32_t bytes) override {
        bool success = false;
        return Access(address, bytes, std::nullopt, &success);
    }
    bool MemoryWriteExclusive(uint64_t address, uint32_t bytes, Vector value) override {
        bool success = false;
        Access(address, bytes, value, &success);
        return success;
    }
    void MemoryWriteObserved(uint64_t address, uint32_t bytes) override {
        callbacks.observe_write(callbacks.user_data, address, bytes);
    }

    void InterpreterFallback(uint64_t pc, size_t) override {
        unretired_callback = true;
        Stop(DYNARMIC_A64_UNSUPPORTED, pc);
    }
    void CallSVC(uint32_t immediate) override {
        // The SVC retires; the owner enters the exception with the PC of the
        // instruction after it, which Dynarmic has already stored.
        Stop(DYNARMIC_A64_SVC, jit.GetPC() - 4, immediate);
    }
    void SystemInstructionRaised(uint64_t pc, uint32_t word) override {
        const auto pstate = system.Pstate(jit);
        if (system.Execute(jit, word)) {
            // A mask change or ERET can admit an interrupt before the next
            // instruction. The owner decides which pin to take.
            if (pstate != system.Pstate(jit) || word == 0xd69f03e0) {
                Stop(DYNARMIC_A64_RECHECK_INTERRUPTS, pc, word);
            }
            return;
        }
        jit.SetPC(pc);
        unretired_callback = true;
        Stop(DYNARMIC_A64_SYSTEM, pc, word);
    }
    void ExceptionRaised(uint64_t pc, Exception exception) override {
        switch (exception) {
        case Exception::WaitForInterrupt: Stop(DYNARMIC_A64_WAIT_IRQ, pc); break;
        case Exception::WaitForEvent: Stop(DYNARMIC_A64_WAIT_EVENT, pc); break;
        case Exception::SendEvent: Stop(DYNARMIC_A64_SEND_EVENT, pc); break;
        case Exception::SendEventLocal: Stop(DYNARMIC_A64_SEND_LOCAL_EVENT, pc); break;
        case Exception::Yield: Stop(DYNARMIC_A64_STOPPED, pc); break;
        case Exception::NoExecuteFault:
            jit.SetPC(pc);
            unretired_callback = true;
            Stop(DYNARMIC_A64_FETCH_ABORT, pc);
            break;
        case Exception::UnallocatedEncoding:
        case Exception::ReservedValue:
            jit.SetPC(pc);
            unretired_callback = true;
            Stop(DYNARMIC_A64_UNDEFINED, pc);
            break;
        default:
            jit.SetPC(pc);
            unretired_callback = true;
            Stop(DYNARMIC_A64_UNSUPPORTED, pc);
            break;
        }
    }

    void AddTicks(uint64_t count) override { outcome.retired += count; }
    uint64_t GetTicksRemaining() override { return budget > outcome.retired ? budget - outcome.retired : 0; }
    uint64_t GetCNTPCT() override { return outcome.retired; }

    void Stop(DynarmicA64Exit reason, uint64_t pc, uint32_t instruction = 0) {
        outcome.reason = reason;
        outcome.pc = pc;
        outcome.instruction = instruction;
        jit.HaltExecution(HaltReason::UserDefined1);
    }

    DynarmicA64Run Run(uint64_t ticks, bool fill_budget) {
        outcome = {};
        unretired_callback = false;
        budget = ticks;
        invocation_start = 0;
        invocation_budget = ticks;
        auto halt = jit.Run();
        // With no halt reason, a short run stopped because the next block
        // would exceed the remaining budget. Step its prefix without looking
        // up a full block at each successive PC.
        while (!halt && outcome.reason == DYNARMIC_A64_STOPPED && GetTicksRemaining() != 0) {
            if (!fill_budget && outcome.retired != 0) {
                // A cohort can hand off unused credit at a block boundary.
                outcome.reason = DYNARMIC_A64_CREDIT_BOUNDARY;
                break;
            }
            invocation_start = outcome.retired;
            invocation_budget = 1;
            halt = jit.Step() & ~HaltReason::Step;
            if (outcome.retired == invocation_start) {
                break;
            }
        }
        if (unretired_callback) {
            // Dynarmic debits the exception callback as one instruction.
            // These exits leave the affected instruction for the owner.
            if (outcome.retired != 0) --outcome.retired;
        }
        if (outcome.reason == DYNARMIC_A64_STOPPED) {
            outcome.pc = jit.GetPC();
            if (!Has(halt, HaltReason::UserDefined1)) {
                if (Has(halt, HaltReason::UserDefined2)) {
                    outcome.reason = DYNARMIC_A64_ASYNC_BOUNDARY;
                } else if (Has(halt, HaltReason::UserDefined3)) {
                    outcome.reason = DYNARMIC_A64_POLL_BOUNDARY;
                }
            }
        } else if (outcome.reason == DYNARMIC_A64_CREDIT_BOUNDARY) {
            outcome.pc = jit.GetPC();
        }
        return outcome;
    }
};

DynarmicA64* dynarmic_a64_create(const DynarmicA64Callbacks* callbacks) {
    try {
        return new DynarmicA64(*callbacks);
    } catch (...) {
        return nullptr;
    }
}
void dynarmic_a64_destroy(DynarmicA64* instance) { delete instance; }
void dynarmic_a64_run(DynarmicA64* instance, uint64_t budget, bool fill_budget, DynarmicA64Run* run) {
    *run = instance->Run(budget, fill_budget);
}
uint64_t dynarmic_a64_local_instructions(DynarmicA64* instance) {
    return instance->jit.LocalBlockInstructions();
}
uint64_t dynarmic_a64_run_local(DynarmicA64* instance, uint64_t maximum) {
    instance->outcome = {};
    // Local blocks cannot invoke memory or other guest callbacks. The normal
    // JIT prelude obtains the bounded budget via GetTicksRemaining.
    if (!instance->jit.RunLocalBlocks(maximum, instance->budget)) return 0;
    return instance->outcome.retired;
}
void dynarmic_a64_stop(DynarmicA64* instance) { instance->jit.HaltExecution(HaltReason::UserDefined1); }
void dynarmic_a64_stop_for_poll(DynarmicA64* instance) { instance->jit.HaltExecution(HaltReason::UserDefined3); }
void dynarmic_a64_clear_cache(DynarmicA64* instance) { instance->jit.ClearCache(); }
bool dynarmic_a64_profile_supported(void) {
#if defined(__x86_64__) || defined(_M_X64)
    return true;
#else
    return false;
#endif
}
void dynarmic_a64_profile_start(DynarmicA64* instance, const uint64_t* watched, size_t count) {
    auto& profile = instance->profile;
    profile.blocks.clear();
    profile.block_by_address.clear();
    profile.watches.clear();
    profile.watch_by_address.clear();
    for (size_t i = 0; i < count; i++) profile.AddWatch(watched[i]);
    profile.phase = 0;
    profile.enabled = true;
    // Translations made before this point carry no counters.
    instance->jit.ClearCache();
}
void dynarmic_a64_profile_phase(DynarmicA64* instance, uint32_t phase) { instance->profile.phase = phase ? 1 : 0; }
void dynarmic_a64_profile_stop(DynarmicA64* instance) {
    instance->profile.enabled = false;
    instance->jit.ClearCache();
}
size_t dynarmic_a64_profile_block_count(const DynarmicA64* instance) { return instance->profile.blocks.size(); }
size_t dynarmic_a64_profile_blocks(const DynarmicA64* instance, DynarmicA64ProfileBlock* out, size_t capacity) {
    size_t written = 0;
    for (const auto& block : instance->profile.blocks) {
        if (written == capacity) break;
        out[written++] = {block.address, block.entries, block.instructions[0], block.instructions[1]};
    }
    return written;
}
size_t dynarmic_a64_profile_watches(const DynarmicA64* instance, DynarmicA64ProfileWatch* out, size_t capacity) {
    size_t written = 0;
    for (const auto& watch : instance->profile.watches) {
        if (written == capacity) break;
        DynarmicA64ProfileWatch& item = out[written++];
        item.address = watch.address;
        item.entries = watch.entries;
        for (size_t i = 0; i < DYNARMIC_A64_PROFILE_SAMPLES; i++)
            for (size_t r = 0; r < 8; r++) item.registers[i][r] = watch.registers[i][r];
    }
    return written;
}
void dynarmic_a64_invalidate(DynarmicA64* instance, uint64_t address, size_t length) {
    if (length) instance->jit.InvalidateCacheRange(address, length);
}

uint64_t dynarmic_a64_get_reg(const DynarmicA64* instance, uint32_t index) {
    if (index < 31) return instance->jit.GetRegister(index);
    switch (index) {
    case 31: return instance->jit.GetSP();
    case 32: return instance->jit.GetPC();
    case 33: return instance->system.Pstate(instance->jit);
    case 34: return instance->jit.GetFpcr();
    case 35: return instance->jit.GetFpsr();
    default: return 0;
    }
}
bool dynarmic_a64_set_reg(DynarmicA64* instance, uint32_t index, uint64_t value) {
    if (index < 31) {
        instance->jit.SetRegister(index, value);
        return true;
    }
    switch (index) {
    case 31: instance->jit.SetSP(value); return true;
    case 32: instance->jit.SetPC(value); return true;
    case 33: return value <= UINT32_MAX && instance->system.SetPstate(instance->jit, static_cast<uint32_t>(value));
    case 34: instance->jit.SetFpcr(static_cast<uint32_t>(value)); return true;
    case 35: instance->jit.SetFpsr(static_cast<uint32_t>(value)); return true;
    default: return false;
    }
}
void dynarmic_a64_get_vector(const DynarmicA64* instance, uint32_t index, uint64_t value[2]) {
    const auto vector = instance->jit.GetVector(index);
    std::copy(vector.begin(), vector.end(), value);
}
void dynarmic_a64_set_vector(DynarmicA64* instance, uint32_t index, const uint64_t value[2]) {
    instance->jit.SetVector(index, {value[0], value[1]});
}
bool dynarmic_a64_get_system(const DynarmicA64* instance, uint16_t encoding, uint64_t* value) {
    const auto result = instance->system.Read(instance->jit, encoding);
    if (!result) return false;
    *value = *result;
    return true;
}
bool dynarmic_a64_set_system(DynarmicA64* instance, uint16_t encoding, uint64_t value) {
    return instance->system.Write(instance->jit, encoding, value);
}
