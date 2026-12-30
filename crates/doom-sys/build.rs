use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor_dir = manifest_dir.join("../../vendor");
    let header_path = vendor_dir.join("PureDOOM.h");
    let wrapper_path = manifest_dir.join("c/puredoom_wrapper.c");

    println!("cargo:rerun-if-changed={}", wrapper_path.display());
    println!("cargo:rerun-if-changed={}", header_path.display());

    let mut build = cc::Build::new();
    build
        .file(&wrapper_path)
        .include(&vendor_dir)
        .warnings(false);

    if build.get_compiler().is_like_gnu() || build.get_compiler().is_like_clang() {
        build.flag("-std=c99");
        build.flag("-O2");
    }

    build.compile("puredoom_wrapper");
}
