fn main() {
    // ort's CoreML objects use __isPlatformVersionAtLeast. With release LTO,
    // rustc can discard its std definition even though native ONNX Runtime
    // code still references it. Link Clang's runtime explicitly on macOS.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let cc = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
        let output = std::process::Command::new(&cc)
            .arg("--print-search-dirs")
            .output()
            .unwrap_or_else(|error| panic!("failed to run {cc} --print-search-dirs: {error}"));
        if !output.status.success() {
            panic!("{cc} --print-search-dirs failed with {}", output.status);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let library_dir = stdout
            .lines()
            .find_map(|line| line.strip_prefix("libraries: ="))
            .unwrap_or_else(|| panic!("{cc} did not report a Clang library search path"));
        println!("cargo:rustc-link-search={library_dir}/lib/darwin");
        println!("cargo:rustc-link-lib=clang_rt.osx");
    }

    tauri_build::build()
}
