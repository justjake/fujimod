#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct DynarmicA64 DynarmicA64;

typedef struct {
    void* user_data;
    uint32_t* halt_word;
    void** read_pages;
    const uint64_t* write_revision;
    const void* watch_revision;
    bool (*fetch)(void*, uint64_t address, uint32_t* word);
    bool (*read)(void*, uint64_t address, uint32_t bytes, uint64_t pc, uint64_t retired, uint64_t value[2]);
    bool (*write)(void*, uint64_t address, uint32_t bytes, uint64_t pc, uint64_t retired, const uint64_t value[2]);
    uint32_t (*exclusive)(void*, uint64_t address, uint32_t bytes, uint64_t pc, uint64_t retired, uint64_t value[2], bool write);
    void (*observe_write)(void*, uint64_t address, uint32_t bytes);
} DynarmicA64Callbacks;

enum {
    DYNARMIC_A64_EXCLUSIVE_FAILED = 1,
    DYNARMIC_A64_EXCLUSIVE_ABORT = 2,
};

typedef enum {
    DYNARMIC_A64_STOPPED,
    DYNARMIC_A64_SYSTEM,
    DYNARMIC_A64_WAIT_IRQ,
    DYNARMIC_A64_WAIT_EVENT,
    DYNARMIC_A64_SEND_EVENT,
    DYNARMIC_A64_SEND_LOCAL_EVENT,
    DYNARMIC_A64_FETCH_ABORT,
    DYNARMIC_A64_DATA_ABORT,
    DYNARMIC_A64_RECHECK_INTERRUPTS,
    DYNARMIC_A64_ASYNC_BOUNDARY,
    DYNARMIC_A64_CREDIT_BOUNDARY,
    DYNARMIC_A64_UNSUPPORTED,
    DYNARMIC_A64_POLL_BOUNDARY,
} DynarmicA64Exit;

typedef struct {
    uint64_t retired;
    uint64_t pc;
    uint32_t instruction;
    DynarmicA64Exit reason;
} DynarmicA64Run;

DynarmicA64* dynarmic_a64_create(const DynarmicA64Callbacks* callbacks);
void dynarmic_a64_destroy(DynarmicA64* instance);
void dynarmic_a64_run(DynarmicA64* instance, uint64_t budget, bool fill_budget, DynarmicA64Run* run);
uint64_t dynarmic_a64_local_instructions(DynarmicA64* instance);
uint64_t dynarmic_a64_run_local(DynarmicA64* instance, uint64_t maximum);
void dynarmic_a64_stop(DynarmicA64* instance);
void dynarmic_a64_stop_for_poll(DynarmicA64* instance);
void dynarmic_a64_clear_cache(DynarmicA64* instance);
void dynarmic_a64_invalidate(DynarmicA64* instance, uint64_t address, size_t length);

// General registers 0-30, then SP, PC, PSTATE, FPCR and FPSR.
uint64_t dynarmic_a64_get_reg(const DynarmicA64* instance, uint32_t register_index);
bool dynarmic_a64_set_reg(DynarmicA64* instance, uint32_t register_index, uint64_t value);
void dynarmic_a64_get_vector(const DynarmicA64* instance, uint32_t register_index, uint64_t value[2]);
void dynarmic_a64_set_vector(DynarmicA64* instance, uint32_t register_index, const uint64_t value[2]);
bool dynarmic_a64_get_system(const DynarmicA64* instance, uint16_t encoding, uint64_t* value);
bool dynarmic_a64_set_system(DynarmicA64* instance, uint16_t encoding, uint64_t value);

#ifdef __cplusplus
}
#endif
