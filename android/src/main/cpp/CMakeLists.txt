cmake_minimum_required(VERSION 3.22.1)
project(render_rust_jni C)

set(JNI_LIBS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../jniLibs/${ANDROID_ABI}")

add_library(render_rust SHARED IMPORTED)
set_target_properties(render_rust PROPERTIES
    IMPORTED_LOCATION "${JNI_LIBS_DIR}/librender_rust.so"
)

add_library(render_rust_jni SHARED
    render_rust_jni.c
)

target_include_directories(render_rust_jni PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/../../../../include"
)

target_link_libraries(render_rust_jni
    render_rust
    mediandk
    android
    log
)
