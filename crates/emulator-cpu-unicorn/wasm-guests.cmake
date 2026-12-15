# Each guest has its own CPU layout, translation block cache, callback,
# counters and dispatcher. Match Unicorn's per-guest symbol separation for
# the optional Wasm tier. project(unicorn) runs before targets are declared.
function(enable_guest_compilers)
    target_compile_definitions(arm-softmmu PRIVATE CONFIG_TCI_WASM_TIER)
    target_compile_definitions(aarch64-softmmu PRIVATE CONFIG_TCI_WASM_TIER CONFIG_TCI_GUEST64)
    foreach(symbol configure threshold layout dispatch_layout helper_layout count
                   init invalidate opname helper_name helper_target load store call)
        target_compile_definitions(aarch64-softmmu PRIVATE
            "uc_embedder_tci_wasm_${symbol}=uc_embedder_tci_wasm_${symbol}_aarch64")
    endforeach()
endfunction()
cmake_language(DEFER CALL enable_guest_compilers)
