cmake_minimum_required(VERSION 3.22)
project(fujimod_dynarmic LANGUAGES C CXX)

set(BUILD_SHARED_LIBS OFF)
set(CMAKE_ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/lib")
set(DYNARMIC_TESTS OFF CACHE BOOL "")
set(DYNARMIC_USE_BUNDLED_EXTERNALS ON CACHE BOOL "")
set(DYNARMIC_WARNINGS_AS_ERRORS OFF CACHE BOOL "")
set(DYNARMIC_FRONTENDS A32 CACHE STRING "")
option(FUJIMOD_DYNARMIC_A64 "Build the experimental A64 adapter" OFF)
if (FUJIMOD_DYNARMIC_A64 AND NOT "A64" IN_LIST DYNARMIC_FRONTENDS)
    list(APPEND DYNARMIC_FRONTENDS A64)
endif()
# Apply the embedder changes to an out-of-tree copy of the pinned sources.
# This keeps recursive submodule checkouts unchanged on developer and CI hosts.
find_package(Git REQUIRED)
set(DYNARMIC_SOURCE "${CMAKE_CURRENT_BINARY_DIR}/dynarmic-source")
set(DYNARMIC_PATCHES "${CMAKE_CURRENT_SOURCE_DIR}/patches/native-a32-optimizations.patch")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${DYNARMIC_PATCHES})
file(REMOVE_RECURSE "${DYNARMIC_SOURCE}")
file(COPY "${CMAKE_CURRENT_SOURCE_DIR}/vendor/dynarmic/"
    DESTINATION "${DYNARMIC_SOURCE}"
    PATTERN ".git" EXCLUDE)
execute_process(
    COMMAND "${CMAKE_COMMAND}" -E env --unset=GIT_DIR --unset=GIT_WORK_TREE
        "GIT_CEILING_DIRECTORIES=${CMAKE_CURRENT_BINARY_DIR}"
        "${GIT_EXECUTABLE}" apply --no-index ${DYNARMIC_PATCHES}
    WORKING_DIRECTORY "${DYNARMIC_SOURCE}"
    COMMAND_ERROR_IS_FATAL ANY)
add_subdirectory("${DYNARMIC_SOURCE}" "${CMAKE_CURRENT_BINARY_DIR}/dynarmic")

add_library(dynarmic_ffi STATIC csrc/dynarmic_ffi.cpp)
if (FUJIMOD_DYNARMIC_A64)
    target_sources(dynarmic_ffi PRIVATE csrc/a64_ffi.cpp)
endif()
target_compile_features(dynarmic_ffi PRIVATE cxx_std_20)
# The adapter includes Dynarmic IR headers, which include Boost. Dynarmic
# keeps its Boost dependency private, so the adapter names it itself; on
# Linux the headers sit on the default include path, on macOS under Homebrew.
find_package(Boost 1.57 REQUIRED CONFIG)
target_link_libraries(dynarmic_ffi PRIVATE dynarmic merry::mcl Boost::headers)

# Let the GNU linker optimize the native translation passes together on Linux
# ARM64. Keep native object code in the archive for other Rust linkers.
if (FUJIMOD_DYNARMIC_A64
    AND CMAKE_SYSTEM_NAME STREQUAL "Linux"
    AND CMAKE_SYSTEM_PROCESSOR MATCHES "^(aarch64|arm64)$"
    AND CMAKE_CXX_COMPILER_ID STREQUAL "GNU")
    include(CheckIPOSupported)
    check_ipo_supported(RESULT dynarmic_ipo_supported LANGUAGES CXX)
    if (dynarmic_ipo_supported)
        foreach(target IN ITEMS dynarmic dynarmic_ffi)
            set_property(TARGET ${target} PROPERTY INTERPROCEDURAL_OPTIMIZATION_RELEASE TRUE)
            target_compile_options(${target} PRIVATE "$<$<CONFIG:Release>:-ffat-lto-objects>")
        endforeach()
    endif()
endif()
