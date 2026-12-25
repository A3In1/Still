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
            println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
        }
    }
    // tauri_build would copy the 240 MB of models next to every unbundled binary; ml::model_dir reads
    // them from resources/models instead. This changes the config for this process only: the
    // bundler reads its own and still puts the models in the app.
    let mut config = std::env::var("TAURI_CONFIG").ok().and_then(|c| serde_json::from_str(&c).ok()).unwrap_or(serde_json::json!({}));
    config["bundle"]["resources"] = serde_json::Value::Null;
    std::env::set_var("TAURI_CONFIG", config.to_string());
    tauri_build::build()
}
