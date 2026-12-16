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
set(DYNARMIC_PATCHES
    "${CMAKE_CURRENT_SOURCE_DIR}/patches/native-a32-optimizations.patch"
    "${CMAKE_CURRENT_SOURCE_DIR}/patches/x64-a64-system.patch"
    "${CMAKE_CURRENT_SOURCE_DIR}/patches/a64-coherent-cache-cleans.patch"
    "${CMAKE_CURRENT_SOURCE_DIR}/patches/x64-a32-watched-word-stores.patch"
    "${CMAKE_CURRENT_SOURCE_DIR}/patches/x64-perf-jitdump.patch"
    "${CMAKE_CURRENT_SOURCE_DIR}/patches/x64-a64-guest-profile.patch"
    "${CMAKE_CURRENT_SOURCE_DIR}/patches/a32-memory-callbacks.patch")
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
# The copy keeps the pinned sources' modification times, and the patch gives
# the files it changes new ones. A file the previous patch changed and this
# one does not would go back to its older time, and the build would keep the
# objects compiled from the patched text. Mark such files as changed.
set(DYNARMIC_PATCHED_LIST "${CMAKE_CURRENT_BINARY_DIR}/dynarmic-patched-files.txt")
set(DYNARMIC_PREVIOUSLY_PATCHED "")
if(EXISTS "${DYNARMIC_PATCHED_LIST}")
    file(STRINGS "${DYNARMIC_PATCHED_LIST}" DYNARMIC_PREVIOUSLY_PATCHED)
endif()
set(DYNARMIC_PATCHED "")
foreach(patch IN LISTS DYNARMIC_PATCHES)
    file(STRINGS "${patch}" patched REGEX "^diff --git a/")
    list(APPEND DYNARMIC_PATCHED ${patched})
endforeach()
list(TRANSFORM DYNARMIC_PATCHED REPLACE "^diff --git a/([^ ]+) .*$" "\\1")
list(REMOVE_DUPLICATES DYNARMIC_PATCHED)
foreach(path IN LISTS DYNARMIC_PREVIOUSLY_PATCHED)
    if(NOT path IN_LIST DYNARMIC_PATCHED)
        file(TOUCH_NOCREATE "${DYNARMIC_SOURCE}/${path}")
    endif()
endforeach()
list(JOIN DYNARMIC_PATCHED "\n" DYNARMIC_PATCHED_TEXT)
file(WRITE "${DYNARMIC_PATCHED_LIST}" "${DYNARMIC_PATCHED_TEXT}\n")
add_subdirectory("${DYNARMIC_SOURCE}" "${CMAKE_CURRENT_BINARY_DIR}/dynarmic")

add_library(dynarmic_ffi STATIC csrc/dynarmic_ffi.cpp)
if (FUJIMOD_DYNARMIC_A64)
    target_sources(dynarmic_ffi PRIVATE csrc/a64_ffi.cpp)
endif()
target_compile_features(dynarmic_ffi PRIVATE cxx_std_20)
if (MSVC)
    target_compile_options(dynarmic PRIVATE /Zc:preprocessor /arch:AVX2)
    target_compile_options(dynarmic_ffi PRIVATE /bigobj /Zc:preprocessor /arch:AVX2)
endif()
# The adapter includes Dynarmic IR headers, which include Boost. Dynarmic
# keeps its Boost dependency private, so the adapter names it itself; on
# Linux the headers sit on the default include path, on macOS under Homebrew.
find_package(Boost 1.57 QUIET CONFIG)
if (NOT Boost_FOUND)
    find_package(Boost 1.57 REQUIRED)
endif()
target_link_libraries(dynarmic_ffi PRIVATE dynarmic merry::mcl Boost::headers)
