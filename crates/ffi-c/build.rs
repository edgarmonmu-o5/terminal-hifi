fn main() {
    println!("cargo:rerun-if-changed=src/lib.rs");
    csbindgen::Builder::default()
        .input_extern_file("src/lib.rs")
        .csharp_dll_name("terminal_hifi_core")
        .csharp_namespace("TerminalHiFi")
        .csharp_class_name("Native")
        .generate_csharp_file(
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("Native.g.cs"),
        )
        .unwrap();
}
