use std::{env, error::Error, fs, path::Path};

use nsh_updater::{Asset, MANIFEST, Manifest, SIGNATURE, sha256, sign};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [archive, signing_key] = args.as_slice() else {
        return Err("Usage: macos-update-manifest APP_ZIP UPDATE_SECRET_KEY_FILE".into());
    };
    let archive = Path::new(archive);
    let version = env!("CARGO_PKG_VERSION");
    let name = format!("herdrlet-v{version}-macos-arm64.zip");
    if archive.file_name().and_then(|name| name.to_str()) != Some(&name) {
        return Err(format!("Expected {name} for the version in Cargo.toml").into());
    }

    let bytes = fs::read(archive)?;
    let mut asset = Asset::default();
    asset.url =
        format!("https://github.com/minifish-org/herdrlet/releases/download/v{version}/{name}");
    asset.sha256 = Some(sha256(&bytes));
    asset.size = Some(bytes.len() as u64);

    let mut manifest = Manifest::default();
    manifest.id = "org.minifish.herdrlet".into();
    manifest.version = version.into();
    manifest.platforms.insert("macos-aarch64".into(), asset);

    let manifest = serde_json::to_vec_pretty(&manifest)?;
    let signature = sign(&fs::read_to_string(signing_key)?, &manifest)?;
    let output = archive
        .parent()
        .ok_or("App ZIP must have a parent directory")?;
    fs::write(output.join(MANIFEST), manifest)?;
    fs::write(output.join(SIGNATURE), signature)?;
    Ok(())
}
