//! Compresses the built-in catalog. The program has a size limit, and the file stays readable in Git.
use std::{env, fs, io::Write, path::Path};

const CATALOG: &str = "assets/catalog.json";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={CATALOG}");
    let json = fs::read(CATALOG).expect("read the built-in catalog");
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&json).expect("compress the catalog");
    let packed = encoder.finish().expect("compress the catalog");
    let out = env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo");
    fs::write(Path::new(&out).join("catalog.json.z"), packed).expect("write the catalog");
}
