/// The speech library stays in separate files, because it and llama.cpp each contain
/// their own version of ggml and would clash inside one binary.
fn main() {
    let libraries = std::env::var("DEP_TRANSCRIBE_CPP_LIB_DIR").expect("transcribe-cpp was not built");
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{libraries}");
}
