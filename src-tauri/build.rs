use flate2::{write::ZlibEncoder, Compression};
use std::{env, fs, io, path::Path};

#[path = "src/grid_samples.rs"]
mod grid_samples;

// Compute the exact search planes once per build. The fine plane is byte
// addressed so Windows can page in only the neighborhoods being verified.
fn hud_planes(out: &Path, id: &str, path: &str) {
    let img = image::open(path)
        .expect("valid D4Guides preview")
        .into_rgba8();
    for width in [300, 600] {
        let height = (width as f32 * img.height() as f32 / img.width() as f32).round() as usize;
        let (values, _) = grid_samples::sample::<false>(&img, width, height);
        let bytes: Vec<u8> = if width == 300 {
            values.into_iter().flat_map(f32::to_le_bytes).collect()
        } else {
            values.into_iter().map(|x| x.round() as u8).collect()
        };
        fs::write(out.join(format!("{id}-{width}.bin")), bytes).unwrap();
    }
}

fn main() {
    println!("cargo:rerun-if-changed=src/grid_samples.rs");
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        println!("cargo:rerun-if-changed=src/correlation.cpp");
        let mut kernel = cc::Build::new();
        kernel.cpp(true).file("src/correlation.cpp").opt_level(3);
        if kernel.get_compiler().is_like_msvc() {
            kernel.flag("/arch:AVX2").flag("/EHsc");
        } else {
            kernel.flag("-mavx2").flag("-mfma");
        }
        kernel.compile("correlation");
    }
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
    let mut atlas = String::from("match id {\n");
    let mut previews = String::from("match id {\n");
    for id in ids.chain(std::iter::once("sanctuary")) {
        let file = format!("resources/previews/{id}.webp");
        println!("cargo:rerun-if-changed={file}");
        if id != "sanctuary" {
            hud_planes(Path::new(&out), id, &file);
            atlas.push_str(&format!(
                r#"{id:?} => Some((
                include_bytes!(concat!(env!("OUT_DIR"), "/{id}-300.bin")).as_slice(),
                include_bytes!(concat!(env!("OUT_DIR"), "/{id}-600.bin")).as_slice(),
            )),
"#
            ));
        }
        previews.push_str(&format!(
            "{id:?} => Some(include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{file}\"))),\n"
        ));
    }
    atlas.push_str("_ => None }");
    fs::write(Path::new(&out).join("hud_planes.rs"), atlas).unwrap();
    previews.push_str("_ => None }");
    fs::write(Path::new(&out).join("previews.rs"), previews).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=src/terrain_gpu.cpp");
        cc::Build::new()
            .cpp(true)
            .file("src/terrain_gpu.cpp")
            .flag_if_supported("/EHsc")
            .compile("terrain_gpu");
        println!("cargo:rustc-link-lib=d3d11");
        println!("cargo:rustc-link-lib=d3dcompiler");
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
