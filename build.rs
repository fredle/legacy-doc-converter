fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("FileDescription", "Legacy Document Converter - WPD, WPS, 123");
        res.set("ProductName", "Legacy Document Converter - WPD, WPS, 123");
        res.set("OriginalFilename", "legacy_doc_converter.exe");
        if let Err(e) = res.compile() {
            // An icon is cosmetic - never fail the build over it.
            println!("cargo:warning=icon not embedded: {e}");
        }
    }
}
