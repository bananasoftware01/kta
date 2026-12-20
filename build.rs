fn main() {
    println!("cargo:rerun-if-changed=assets/kta.rc");
    println!("cargo:rerun-if-changed=assets/kta.ico");
    // The exe icon: Explorer, the taskbar and the installer pick it up from
    // the Windows resource, so it has to be linked in on Windows builds only.
    #[cfg(windows)]
    embed_resource::compile("assets/kta.rc", embed_resource::NONE);
}
