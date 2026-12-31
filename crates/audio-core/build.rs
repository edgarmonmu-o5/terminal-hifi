use std::env;

fn main() {
    println!("cargo::rerun-if-changed=cpp/dsp.h");
    println!("cargo::rerun-if-changed=cpp/dsp.cpp");
    println!("cargo::rustc-check-cfg=cfg(thfi_cpp_dsp)");

    let host = env::var("HOST").unwrap_or_default();
    let target = env::var("TARGET").unwrap_or_default();

    let mut build = cc::Build::new();
    build.cpp(true).file("cpp/dsp.cpp").opt_level(3);

    if target.contains("windows") && env::var_os("CARGO_FEATURE_ASIO").is_some() {
        assert!(target.starts_with("x86_64"), "ASIO requires Windows x64");
        println!("cargo::rerun-if-changed=cpp/asio_host.cpp");
        println!("cargo::rustc-link-lib=ole32");
        println!("cargo::rustc-link-lib=advapi32");
        println!("cargo::rustc-link-lib=user32");
        build.file("cpp/asio_host.cpp");
    }
    let compiler = build.get_compiler();
    if compiler.is_like_msvc() {
        build.flag("/std:c++17").flag("/O2").flag("/EHsc");
    } else {
        build.flag("-std=c++17").flag("-O3");
    }

    if host == target {
        // Compilación nativa: exigimos que el núcleo DSP en C++17 compile y enlace.
        build.compile("thfi_dsp");
        println!("cargo::rustc-cfg=thfi_cpp_dsp");
    } else {
        // Compilación cruzada (ej. `cargo check --target x86_64-unknown-linux-gnu` en Windows):
        // si existe compilador C++ cruzado se usa; de lo contrario se activa el respaldo en Rust.
        match build.try_compile("thfi_dsp") {
            Ok(()) => {
                println!("cargo::rustc-cfg=thfi_cpp_dsp");
            }
            Err(err) => {
                println!(
                    "cargo::warning=Compilación cruzada sin toolchain C++ para {target} ({err}); usando respaldo Rust para DSP"
                );
            }
        }
    }
}
