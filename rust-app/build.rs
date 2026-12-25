fn main() {
    println!("cargo:rustc-check-cfg=cfg(rapidocr_bundle)");
    println!("cargo:rerun-if-env-changed=CODEPOINT_RAPIDOCR_BUNDLE");
    if let Some(folder) =
        std::env::var_os("CODEPOINT_RAPIDOCR_BUNDLE").map(std::path::PathBuf::from)
    {
        let folder = folder.canonicalize().expect("RapidOCR bundle directory");
        for file in [
            "rapidocrlite.dll",
            "det.onnx",
            "rec.onnx",
            "dict.txt",
            "LICENSE",
        ] {
            println!("cargo:rerun-if-changed={}", folder.join(file).display());
        }
        println!(
            "cargo:rustc-env=CODEPOINT_RAPIDOCR_BUNDLE={}",
            folder.display()
        );
        println!("cargo:rustc-cfg=rapidocr_bundle");
    }
    println!("cargo:rerun-if-changed=../build/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("../build/icon.ico")
        .set("ProductName", "码点助手")
        .set("FileDescription", "CodePoint")
        .set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency><application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware></windowsSettings></application></assembly>"#)
        .compile()
        .expect("compile Windows resources");
}
