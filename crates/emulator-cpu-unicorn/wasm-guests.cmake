# The optional compiler currently handles 32-bit guest addresses. AArch64
# uses TCI's split registers on wasm32 and must not emit compiler callbacks.
# project(unicorn) runs before the per-architecture targets are declared.
cmake_language(DEFER CALL target_compile_definitions arm-softmmu PRIVATE CONFIG_TCI_WASM_TIER)
