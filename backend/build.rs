fn main() {
    let root = "vendor/rcheevos";
    let sources = [
        "src/rc_compat.c",
        "src/rhash/aes.c",
        "src/rhash/cdreader.c",
        "src/rhash/hash.c",
        "src/rhash/hash_disc.c",
        "src/rhash/hash_encrypted.c",
        "src/rhash/hash_rom.c",
        "src/rhash/hash_zip.c",
        "src/rhash/md5.c",
    ];
    let mut build = cc::Build::new();
    build
        .warnings(false)
        .include(format!("{root}/include"))
        .include(format!("{root}/src"));
    for source in sources {
        build.file(format!("{root}/{source}"));
    }
    build.file("native/raesir_rc.c");
    build.compile("raesir_rc");
    println!("cargo:rerun-if-changed={root}");
    println!("cargo:rerun-if-changed=native");
}
