#[path = "src/win_icon_res.rs"]
mod win_icon_res;

use std::{env, error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return Ok(());
    }

    let crate_dir = env::var("CARGO_MANIFEST_DIR")?;
    let root = Path::new(&crate_dir)
        .ancestors()
        .nth(2)
        .ok_or("cannot locate workspace root")?;
    let manifest = root.join("packaging").join("windows").join("app.manifest");
    let manifest_display = manifest.display();
    if !manifest.is_file() {
        return Err(format!("missing application manifest: {manifest_display}").into());
    }

    let icon = manifest.with_file_name("viewrs.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let res_path = Path::new(&env::var("OUT_DIR")?).join("viewrs_icon.res");
    fs::write(&res_path, win_icon_res::encode(&fs::read(icon)?)?)?;
    println!("cargo:rustc-link-arg-bin=viewrs={}", res_path.display());

    println!("cargo:rerun-if-changed={manifest_display}");
    println!("cargo:rustc-link-arg-bin=viewrs=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bin=viewrs=/MANIFESTINPUT:{manifest_display}");
    println!("cargo:rustc-link-arg-bin=viewrs=/MANIFESTUAC:NO");
    Ok(())
}
