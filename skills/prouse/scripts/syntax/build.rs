fn main() {
    // Python symbols are resolved by the interpreter loading the extension.
    #[cfg(target_os = "macos")]
    println!("cargo:rustc-cdylib-link-arg=-Wl,-undefined,dynamic_lookup");
}
