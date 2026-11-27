use std::path::Path;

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
    build_readers();
}

/// Compiles the vendored Document Liberation Project readers (librevenge,
/// libwpd, libwps), zlib and our bridge (`native/bridge.cpp`) into static
/// libraries. Everything they need is under `vendor/`, so a plain
/// `cargo build` works on a clean machine with only the MSVC toolchain.
fn build_readers() {
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=vendor");

    // zlib, for the zip container librevenge's stream code understands.
    let zlib = [
        "adler32.c", "compress.c", "crc32.c", "deflate.c", "inffast.c", "inflate.c",
        "inftrees.c", "trees.c", "uncompr.c", "zutil.c",
    ];
    cc::Build::new()
        .files(zlib.iter().map(|f| Path::new("vendor/zlib").join(f)))
        .include("vendor/zlib")
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .cargo_warnings(false)
        .flag_if_supported("/w")
        .compile("ldc_zlib");

    let librevenge = [
        "RVNGBinaryData.cpp", "RVNGMemoryStream.cpp", "RVNGProperty.cpp", "RVNGPropertyList.cpp",
        "RVNGPropertyListVector.cpp", "RVNGString.cpp", "RVNGStringVector.cpp",
        "RVNGStreamImplementation.cpp", "RVNGOLEStream.cpp", "RVNGZipStream.cpp",
    ];
    let mut files: Vec<std::path::PathBuf> = librevenge
        .iter()
        .map(|f| Path::new("vendor/librevenge/src/lib").join(f))
        .collect();
    for dir in ["vendor/libwpd/src/lib", "vendor/libwps/src/lib"] {
        let mut sources: Vec<_> = std::fs::read_dir(dir)
            .expect("vendored sources")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "cpp"))
            .collect();
        sources.sort();
        files.extend(sources);
    }
    files.push("native/bridge.cpp".into());

    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .files(&files)
        .include("vendor/boost")
        .include("vendor/zlib")
        .include("vendor/librevenge/inc")
        .include("vendor/librevenge/src/lib")
        .include("vendor/libwpd/inc")
        .include("vendor/libwps/inc")
        .define("NDEBUG", None)
        .define("BOOST_ERROR_CODE_HEADER_ONLY", None)
        .define("BOOST_ALL_NO_LIB", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("_SCL_SECURE_NO_WARNINGS", None)
        .define("NOMINMAX", None)
        .warnings(false)
        .cargo_warnings(false)
        .flag_if_supported("/EHsc")
        .flag_if_supported("/w")
        .flag_if_supported("/bigobj")
        .flag_if_supported("/utf-8")
        .compile("ldc_readers");
}
