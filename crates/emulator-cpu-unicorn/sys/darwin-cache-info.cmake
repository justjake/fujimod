# Darwin may deny hw.cachelinesize in a sandbox. CTR_EL0 is not a userspace
# fallback there: it raises SIGILL. Darwin cache maintenance already uses
# sys_icache_invalidate, so Unicorn's default alignment remains sufficient.
# Build a corrected copy without modifying the pinned source checkout.
function(fujimod_darwin_cache_info)
    set(original "${CMAKE_CURRENT_SOURCE_DIR}/qemu/util/cacheinfo.c")
    set(replacement "${CMAKE_CURRENT_BINARY_DIR}/fujimod-cacheinfo.c")
    file(READ "${original}" source)
    set(guard "#if defined(__aarch64__)")
    string(FIND "${source}" "${guard}" position)
    if(position EQUAL -1)
        message(FATAL_ERROR "Unicorn cache-info architecture guard changed; review the Darwin fallback")
    endif()
    string(REPLACE "${guard}"
        "#if defined(__aarch64__) && !defined(__APPLE__)" source "${source}")
    file(WRITE "${replacement}" "${source}")
    set_source_files_properties("${original}" PROPERTIES HEADER_FILE_ONLY TRUE)
    target_sources(unicorn-common PRIVATE "${replacement}")
endfunction()

cmake_language(DEFER CALL fujimod_darwin_cache_info)
