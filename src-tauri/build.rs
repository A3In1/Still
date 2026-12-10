fn main() {
    println!("cargo:rerun-if-changed=src/media/native.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/media/native.m")
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("gphotos_media");
        for framework in [
            "Foundation",
            "ImageIO",
            "CoreGraphics",
            "AVFoundation",
            "CoreMedia",
            "CoreVideo",
            "Vision",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        // ONNX Runtime's CoreML code calls `__isPlatformVersionAtLeast` (`@available`), which lives
        // in clang's builtins library; release links fail without it.
        if let Ok(out) = std::process::Command::new("clang").arg("--print-resource-dir").output() {
            let dir = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            println!("cargo:rustc-link-search=native={dir}/lib/darwin");
            println!("cargo:rustc-link-lib=static=clang_rt.osx");
        }
    }
    tauri_build::build()
}
