cmake_minimum_required(VERSION 3.22.1)
project(render_rust_jni C)

set(JNI_LIBS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../jniLibs/${ANDROID_ABI}")

add_library(render_rust_jni SHARED
    render_rust_jni.c
)

target_include_directories(render_rust_jni PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/../../../../include"
)

# Link by soname (-L<dir> -lrender_rust) rather than an IMPORTED full path so
# DT_NEEDED is always strictly "librender_rust.so" and never an absolute build path.
target_link_directories(render_rust_jni PRIVATE
    "${JNI_LIBS_DIR}"
)

set_target_properties(render_rust_jni PROPERTIES
    LINK_DEPENDS "${JNI_LIBS_DIR}/librender_rust.so"
)

target_link_libraries(render_rust_jni
    render_rust
    mediandk
    android
    log
)
