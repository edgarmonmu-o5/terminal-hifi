use std::env;

fn main() {
    println!("cargo::rerun-if-changed=cpp/dsp.h");
    println!("cargo::rerun-if-changed=cpp/dsp.cpp");
    println!("cargo::rustc-check-cfg=cfg(thfi_cpp_dsp)");

    let host = env::var("HOST").unwrap_or_default();
    let target = env::var("TARGET").unwrap_or_default();

    let mut build = cc::Build::new();
    build.cpp(true).file("cpp/dsp.cpp").opt_level(3);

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
