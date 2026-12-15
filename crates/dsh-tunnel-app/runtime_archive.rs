use sha2::{Digest, Sha256};
use std::{env, fs, io::Write, path::PathBuf};
pub fn build() -> std::io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("runtime.tar.zst");
    let encoder = zstd::Encoder::new(fs::File::create(&out)?, 12)?;
    let mut archive = tar::Builder::new(encoder);
    archive.follow_symlinks(false);
    for (source, name) in [
        ("../../resources/dsh-runner", "dsh-runner"),
        ("../../resources/plugin-tools", "plugin-tools"),
        ("../../node_modules/pnpm", "pnpm"),
    ] {
        println!("cargo:rerun-if-changed={source}");
        archive.append_dir_all(name, source)?;
    }
    archive.into_inner()?.finish()?.flush()?;
    let hash = Sha256::digest(fs::read(out)?);
    let id = hash[..6].iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write;
        write!(s, "{b:02x}").unwrap();
        s
    });
    println!("cargo:rustc-env=RUNTIME_ID={id}");
    Ok(())
}
