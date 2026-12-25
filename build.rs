fn main() {
    println!("cargo:rerun-if-env-changed=MIXED_LUA54_LIB");
    if let Ok(path) = std::env::var("MIXED_LUA54_LIB") {
        println!("cargo:rustc-link-search=native={path}");
        println!("cargo:rustc-link-lib=static=lua54");
    }
    let os = std::env::var("CARGO_CFG_TARGET_OS");
    // Only the stub's install name is recorded; Squirrel's own librime-lua.dylib serves it.
    if os.as_deref() == Ok("macos") && std::env::var_os("CARGO_FEATURE_SQUIRREL").is_some() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("macos/link");
        println!(
            "cargo:rerun-if-changed={}",
            dir.join("librime-lua.tbd").display()
        );
        println!("cargo:rustc-link-search=native={}", dir.display());
        // Otherwise the library names itself by its absolute build path.
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/librime_mixed_input.dylib");
    }
    if os.as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
    }
}
