// Release packaging may embed a *previously built* Linux agent. Desktop
// builds without a cross toolchain keep the old remote protocol paths.
fn embed_agent() {
    use std::{env, fs, path::PathBuf};
    println!("cargo:rerun-if-env-changed=FORGETERM_LINUX_AGENT");
    let target = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("forge-remote-agent");
    let Some(path) = env::var_os("FORGETERM_LINUX_AGENT").map(PathBuf::from) else {
        fs::write(target, []).unwrap();
        return;
    };
    assert!(path.is_absolute() && fs::symlink_metadata(&path).unwrap().is_file());
    println!("cargo:rerun-if-changed={}", path.display());
    let bytes = fs::read(path).unwrap();
    assert!(
        (64..=32 * 1024 * 1024).contains(&bytes.len())
            && bytes.starts_with(b"\x7fELF\x02\x01\x01")
            && matches!(bytes[7], 0 | 3)
            && matches!(bytes[16..18], [2 | 3, 0])
            && bytes[18..20] == [62, 0],
        "FORGETERM_LINUX_AGENT must be a Linux x86_64 ELF executable"
    );
    fs::write(target, bytes).unwrap();
}

fn main() {
    embed_agent();
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../packaging/ForgeTerm.ico");
        println!("cargo:rerun-if-changed=windows.rc");
        embed_resource::compile("windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Failed to embed ForgeTerm window icon");
    }
}
