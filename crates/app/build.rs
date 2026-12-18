fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../packaging/ForgeTerm.ico");
        println!("cargo:rerun-if-changed=windows.rc");
        embed_resource::compile("windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Failed to embed ForgeTerm window icon");
    }
}
