use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

fn skip_pnpm_entry(rel: &str) -> bool {
    rel == "artifacts"
        || rel.starts_with("artifacts/")
        || matches!(rel, "CHANGELOG.md" | "README.md")
        || (rel.contains("@reflink/reflink-") && !rel.contains("win32-x64-msvc"))
}

fn append_filtered<W: Write>(
    archive: &mut tar::Builder<W>,
    src_root: &Path,
    dst_prefix: &str,
    rel: &str,
    filter: fn(&str) -> bool,
) -> std::io::Result<()> {
    let dir = if rel.is_empty() {
        src_root.to_path_buf()
    } else {
        src_root.join(rel)
    };
    let mut entries: Vec<_> = fs::read_dir(&dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let child_rel = if rel.is_empty() {
            name_str.into_owned()
        } else {
            format!("{rel}/{name_str}")
        };
        if filter(&child_rel) {
            continue;
        }
        let path = entry.path();
        let archive_path = format!("{dst_prefix}/{child_rel}");
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            archive.append_dir(&archive_path, &path)?;
            append_filtered(archive, src_root, dst_prefix, &child_rel, filter)?;
        } else if meta.is_file() {
            archive.append_path_with_name(&path, &archive_path)?;
        }
    }
    Ok(())
}

pub fn build() -> std::io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("runtime.tar.zst");
    let encoder = zstd::Encoder::new(fs::File::create(&out)?, 19)?;
    let mut archive = tar::Builder::new(encoder);
    archive.follow_symlinks(false);
    for (source, name) in [
        ("../../resources/dsh-runner", "dsh-runner"),
        ("../../resources/plugin-tools", "plugin-tools"),
    ] {
        println!("cargo:rerun-if-changed={source}");
        archive.append_dir_all(name, source)?;
    }
    println!("cargo:rerun-if-changed=../../node_modules/pnpm");
    let pnpm_src = Path::new("../../node_modules/pnpm");
    archive.append_dir("pnpm", pnpm_src)?;
    append_filtered(&mut archive, pnpm_src, "pnpm", "", skip_pnpm_entry)?;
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
