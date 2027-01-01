fn main() {
    // Ensure librender_rust.so always carries an explicit ELF DT_SONAME on Android.
    // Without DT_SONAME, NDK/CMake records the absolute build-machine path in
    // librender_rust_jni.so's DT_NEEDED table, breaking dlopen() on devices.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "android" {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,librender_rust.so");
    }
}
