use flate2::{write::ZlibEncoder, Compression};
use std::{env, fs, io, path::Path};

fn main() {
    let out = env::var_os("OUT_DIR").unwrap();
    for source in [
        "resources/terrain_masks.bin",
        "resources/d4guides_luma.bin",
        "../src/data/sanctuaryHellworms.json",
    ] {
        println!("cargo:rerun-if-changed={source}");
        let name = Path::new(source).file_name().unwrap().to_str().unwrap();
        let file = fs::File::create(Path::new(&out).join(format!("{name}.z"))).unwrap();
        let mut encoder = ZlibEncoder::new(file, Compression::best());
        io::copy(&mut fs::File::open(source).unwrap(), &mut encoder).unwrap();
        encoder.finish().unwrap();
    }
    let dataset: serde_json::Value =
        serde_json::from_slice(&fs::read("../src/data/sanctuaryHellworms.json").unwrap()).unwrap();
    let ids = dataset["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap());
    let mut previews = String::from("match id {\n");
    for id in ids.chain(std::iter::once("sanctuary")) {
        let file = format!("resources/previews/{id}.webp");
        println!("cargo:rerun-if-changed={file}");
        previews.push_str(&format!(
            "{id:?} => Some(include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{file}\"))),\n"
        ));
    }
    previews.push_str("_ => None }");
    fs::write(Path::new(&out).join("previews.rs"), previews).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        println!("cargo:rerun-if-changed=app.manifest");
        tauri_winres::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set_manifest_file("app.manifest")
            .set("ProductName", "Dia4 Hellworm Overlay")
            .set("FileDescription", "Diablo IV Hellworm Overlay")
            .compile()
            .expect("Windows application resources");
    }
}
