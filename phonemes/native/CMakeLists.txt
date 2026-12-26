# SPDX-License-Identifier: GPL-3.0-or-later
cmake_minimum_required(VERSION 3.21)
project(koaxia_phonemes VERSION 1.52.0.1 LANGUAGES C)

# piper-tts 1.9.0, CMakeLists.txt. Keep the archive for an offline rebuild.
set(commit 724808c5a83f9ef95fdd0db886ba7ba537ff224a)
set(hash 7d8ebd78201923a443245362a928999977d1721c3eeba596eafc6ea8db7e243c)
set(ESPEAK_ARCHIVE "${CMAKE_BINARY_DIR}/espeak-ng-${commit}.tar.gz" CACHE FILEPATH "Pinned espeak-ng source")
if(NOT EXISTS "${ESPEAK_ARCHIVE}")
    file(DOWNLOAD "https://codeload.github.com/espeak-ng/espeak-ng/tar.gz/${commit}"
        "${ESPEAK_ARCHIVE}" TLS_VERIFY ON EXPECTED_HASH "SHA256=${hash}" TIMEOUT 180)
endif()
file(SHA256 "${ESPEAK_ARCHIVE}" actual)
if(NOT actual STREQUAL hash)
    message(FATAL_ERROR "Wrong espeak-ng archive for piper-tts 1.9.0")
endif()
# Extract only build inputs. In particular, Windows builders need no permission
# to create the legacy symlink at src/include/espeak/speak_lib.h.
set(tree "espeak-ng-${commit}")
set(source "${CMAKE_BINARY_DIR}/${tree}")
set(dictionaries en bn el gu he hi hy ka kn ko ml pa si ta te)
set(inputs)
foreach(lang IN LISTS dictionaries)
    list(APPEND inputs "${tree}/dictsource/${lang}_*")
endforeach()
file(ARCHIVE_EXTRACT INPUT "${ESPEAK_ARCHIVE}" DESTINATION "${CMAKE_BINARY_DIR}" PATTERNS
    "${tree}/cmake/config.cmake" "${tree}/espeak-ng-data/lang/*" "${tree}/phsource/*"
    "${tree}/src/espeak-ng.c" "${tree}/src/compat/*" "${tree}/src/include/compat/*"
    "${tree}/src/include/espeak-ng/*" "${tree}/src/ucd-tools/*" "${tree}/src/libespeak-ng/*"
    ${inputs})

# Select the same two build fixes as Piper. MSVC cannot ask GCC to find
# another copy of these headers. Select the existing upstream fallback.
if(MSVC)
    foreach(header unistd endian getopt)
        set(path "${source}/src/include/compat/${header}.h")
        file(READ "${path}" contents)
        string(REPLACE "__has_include_next(<${header}.h>)" "0" selected "${contents}")
        if(selected STREQUAL contents OR selected MATCHES "__has_include_next")
            message(FATAL_ERROR "Unexpected header in pinned espeak-ng: ${header}")
        endif()
        file(WRITE "${path}" "${selected}")
    endforeach()
endif()
# In the phoneme table, let the Kyrgyz consonants take their IPA from the mnemonic.
set(path "${source}/phsource/ph_kyrgyz")
file(READ "${path}" contents)
foreach(symbol tS dZ S N X)
    string(REPLACE "\n  ipa ${symbol}\n" "\n" contents "${contents}")
endforeach()
file(WRITE "${path}" "${contents}")

# Use the pinned project's two static libraries. Its top-level build fetches
# an audio dependency even with sound disabled. We only translate text.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded")
set(CMAKE_ARCHIVE_OUTPUT_DIRECTORY "$<1:${CMAKE_BINARY_DIR}/lib>")
set(BUILD_SHARED_LIBS OFF)
include("${source}/cmake/config.cmake")
foreach(feature ASYNC MBROLA LIBSONIC LIBPCAUDIO KLATT SPEECHPLAYER)
    set(USE_${feature} OFF)
endforeach()
add_compile_definitions(_FILE_OFFSET_BITS=64 N_PATH_HOME=4096)
add_library(espeak-include INTERFACE)
target_include_directories(espeak-include INTERFACE "${source}/src/include" "${source}/src/include/compat")
add_subdirectory("${source}/src/ucd-tools" ucd)
add_subdirectory("${source}/src/libespeak-ng" espeak)

# Piper's Windows wheel builds TranslateClause with MSVC stack checks.
# Keep that stack layout in just this file. All other sources keep the
# release optimizations. Do not edit the upstream C or its dictionaries.
option(KOAXIA_MSVC_CLAUSES "Compare MSVC clause handling with Windows Piper" OFF)
if(KOAXIA_MSVC_CLAUSES)
    if(NOT MSVC)
        message(FATAL_ERROR "The Windows Piper comparison needs MSVC")
    endif()
    set_source_files_properties("${source}/src/libespeak-ng/translate.c"
        DIRECTORY "${source}/src/libespeak-ng"
        PROPERTIES COMPILE_OPTIONS "/Od;/Ob0;/RTC1")
endif()

# Build data with the same code. A cross build uses a native generator supplied by the caller.
if(CMAKE_CROSSCOMPILING)
    if(NOT EXISTS "${HOST_ESPEAK}")
        message(FATAL_ERROR "Set HOST_ESPEAK to the generator from the native build")
    endif()
    set(generator "${HOST_ESPEAK}")
else()
    add_executable(generator "${source}/src/espeak-ng.c")
    if(MSVC)
        target_sources(generator PRIVATE "${source}/src/compat/getopt.c")
    endif()
    target_link_libraries(generator PRIVATE espeak-ng espeak-ng-config)
    set(generator "$<TARGET_FILE:generator>")
endif()

# One English voice. en-us consults the dictionaries named by the alphabet
# table in tr_languages.c for other scripts, even with no other voices installed.
set(data "${source}/espeak-ng-data")
set(output "${CMAKE_BINARY_DIR}/share/espeak-ng-data")
set(run "${CMAKE_COMMAND}" -E env ESPEAK_DATA_PATH=.. "${generator}")
set(files "${data}/intonations" "${data}/phondata" "${data}/phonindex" "${data}/phontab")
set(compile)
foreach(lang IN LISTS dictionaries)
    list(APPEND compile COMMAND ${run} --compile=${lang})
    list(APPEND files "${data}/${lang}_dict")
endforeach()
add_custom_target(english ALL
    COMMAND ${run} --compile-intonations
    COMMAND ${run} --compile-phonemes
    ${compile}
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${output}"
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different ${files} "${output}"
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different "${data}/lang/gmw/en-US" "${output}/en-us"
    WORKING_DIRECTORY "${source}/dictsource"
    VERBATIM
)
