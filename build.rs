// Icono y manifiesto de liquid-shell incrustados en el ejecutable.
fn main() {
    println!("cargo:rerun-if-changed=assets/icono.ico");
    println!("cargo:rerun-if-changed=assets/liquid-shell.rc");
    println!("cargo:rerun-if-changed=assets/liquid-shell.manifest");
    let _ = embed_resource::compile("assets/liquid-shell.rc", embed_resource::NONE);
}
