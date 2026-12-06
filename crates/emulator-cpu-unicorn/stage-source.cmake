# Build the pinned Unicorn revision with the same patch on every platform.
cmake_minimum_required(VERSION 3.22)
if(NOT IS_DIRECTORY "${SOURCE_DIR}" OR NOT OUTPUT_DIR OR SOURCE_DIR STREQUAL OUTPUT_DIR)
    message(FATAL_ERROR "Expected pinned Unicorn and separate staging directories")
endif()
find_package(Git REQUIRED)
file(REMOVE_RECURSE "${OUTPUT_DIR}")
file(COPY "${SOURCE_DIR}/" DESTINATION "${OUTPUT_DIR}" PATTERN ".git" EXCLUDE)
execute_process(
    COMMAND "${CMAKE_COMMAND}" -E env --unset=GIT_DIR --unset=GIT_WORK_TREE
        "GIT_CEILING_DIRECTORIES=${OUTPUT_DIR}"
        "${GIT_EXECUTABLE}" apply --no-index
        "${CMAKE_CURRENT_LIST_DIR}/patches/translated-code-backing.patch"
    WORKING_DIRECTORY "${OUTPUT_DIR}"
    COMMAND_ERROR_IS_FATAL ANY)
