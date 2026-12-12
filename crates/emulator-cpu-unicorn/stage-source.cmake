# Stage the pinned Unicorn revision with shared and target-specific patches.
cmake_minimum_required(VERSION 3.22)
if(NOT IS_DIRECTORY "${SOURCE_DIR}" OR NOT OUTPUT_DIR OR SOURCE_DIR STREQUAL OUTPUT_DIR)
    message(FATAL_ERROR "Expected pinned Unicorn and separate staging directories")
endif()
find_package(Git REQUIRED)
file(REMOVE_RECURSE "${OUTPUT_DIR}")
file(COPY "${SOURCE_DIR}/" DESTINATION "${OUTPUT_DIR}" PATTERN ".git" EXCLUDE)
# Cargo's build directory usually lies inside a Git checkout. Inside one,
# git apply takes the patch paths as relative to that checkout and skips them
# without an error, so stop discovery at the staging directory: the ceiling is
# its parent (a ceiling stops Git from entering it, not from leaving the
# directory it starts in).
get_filename_component(STAGING_PARENT "${OUTPUT_DIR}" DIRECTORY)
# atomic64-probe: the pinned configure probes 64-bit atomics with the
# libatomic-only __atomic_*_8 calls, which Clang rejects as undeclared. Without
# CONFIG_ATOMIC64 every 64-bit store-exclusive in a parallel translation exits
# to EXCP_ATOMIC, which Unicorn never steps, so the instruction runs forever.
set(patches translated-code-backing atomic64-probe)
if(WASM_GUESTS)
    list(APPEND patches wasm-guest-address wasm-block-budget)
endif()
foreach(patch IN LISTS patches)
    execute_process(
        COMMAND "${CMAKE_COMMAND}" -E env --unset=GIT_DIR --unset=GIT_WORK_TREE
            "GIT_CEILING_DIRECTORIES=${STAGING_PARENT}"
            "${GIT_EXECUTABLE}" apply --no-index
            "${CMAKE_CURRENT_LIST_DIR}/patches/${patch}.patch"
        WORKING_DIRECTORY "${OUTPUT_DIR}"
        COMMAND_ERROR_IS_FATAL ANY)
endforeach()
